//! Per-document collaboration channels and gates. The registry lock is never
//! held while applying an operation or waiting for a document's mutex.
use super::session::{CollabSession, Connection, Subscription, UserCursor};
use std::collections::HashMap;
use std::sync::{Arc, Weak};
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;

type Session = Arc<Mutex<CollabSession>>;
type DocumentGates = Arc<Mutex<HashMap<Uuid, Weak<Mutex<()>>>>>;

/// Retry retirement deferred by an in-flight session owner, without new traffic.
pub const SESSION_REAPER_INTERVAL_SECONDS: u64 = 60;

#[derive(Clone, Default)]
pub struct CollabManager {
    sessions: Arc<RwLock<HashMap<Uuid, Session>>>,
    gates: DocumentGates,
}
impl CollabManager {
    pub fn new() -> Self {
        Self::default()
    }

    async fn session(&self, document_id: Uuid) -> Session {
        if let Some(session) = self.sessions.read().await.get(&document_id).cloned() {
            return session;
        }
        self.sessions
            .write()
            .await
            .entry(document_id)
            .or_insert_with(|| Arc::new(Mutex::new(CollabSession::new())))
            .clone()
    }

    /// Serialize read/apply/commit for one document without blocking other documents.
    /// Weak entries do not retain gates after callers finish.
    pub async fn document_gate(&self, document_id: Uuid) -> Arc<Mutex<()>> {
        let mut gates = self.gates.lock().await;
        if let Some(gate) = gates.get(&document_id).and_then(Weak::upgrade) {
            return gate;
        }
        if gates.len() >= 1024 {
            gates.retain(|_, gate| gate.strong_count() != 0);
        }
        let gate = Arc::new(Mutex::new(()));
        gates.insert(document_id, Arc::downgrade(&gate));
        gate
    }

    pub async fn join_session(
        &self,
        document_id: Uuid,
        user_id: Uuid,
        username: String,
    ) -> Subscription {
        self.session(document_id)
            .await
            .lock()
            .await
            .join(user_id, username)
    }

    pub async fn resubscribe(
        &self,
        document_id: Uuid,
        connection: Connection,
    ) -> Option<Subscription> {
        let session = self.sessions.read().await.get(&document_id).cloned()?;
        Some(session.lock().await.subscribe(connection))
    }

    pub async fn leave_session(&self, document_id: Uuid, connection: Connection) {
        let session = self.sessions.read().await.get(&document_id).cloned();
        if let Some(session) = session {
            session.lock().await.leave(connection);
        }
        self.cleanup_empty_sessions().await;
    }
    pub async fn update_cursor(
        &self,
        document_id: Uuid,
        connection: Connection,
        cursor: UserCursor,
    ) {
        let session = self.sessions.read().await.get(&document_id).cloned();
        if let Some(session) = session {
            session.lock().await.update_cursor(connection, cursor);
        }
    }
    /// Publish only committed content and its database version. An older commit's
    /// delayed cleanup/publish cannot roll another client's version backwards.
    pub async fn publish_snapshot(
        &self,
        document_id: Uuid,
        content: serde_json::Value,
        version: u64,
    ) {
        let session = self.sessions.read().await.get(&document_id).cloned();
        if let Some(session) = session {
            session.lock().await.publish(content, version);
        }
    }

    /// Each connection checks its own authorization. Only one per document needs
    /// to check for external commits during an interval. Returning the shared
    /// published version (not the poller's observed version) prevents missed updates.
    pub async fn claim_refresh(
        &self,
        document_id: Uuid,
        period: std::time::Duration,
    ) -> Option<u64> {
        let session = self.sessions.read().await.get(&document_id).cloned()?;
        let mut session = session.lock().await;
        let now = tokio::time::Instant::now();
        if now < session.next_refresh {
            return None;
        }
        session.next_refresh = now + period;
        Some(session.version())
    }

    /// Explicitly spawned by the server, independent of SQL/storage cleanup.
    /// The first retry is after 60 seconds; delayed ticks do not cause a burst.
    pub async fn run_session_reaper(self) {
        let period = std::time::Duration::from_secs(SESSION_REAPER_INTERVAL_SECONDS);
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            self.cleanup_empty_sessions().await;
        }
    }

    pub async fn cleanup_empty_sessions(&self) {
        let candidates: Vec<_> = self
            .sessions
            .read()
            .await
            .iter()
            .map(|(id, s)| (*id, s.clone()))
            .collect();
        for (id, candidate) in candidates {
            // Keep the emptiness check atomic with the registry decision: a
            // rejoin must not finish in between and then lose its active entry.
            // No registry lock is held while awaiting this per-session lock.
            let session_guard = candidate.lock().await;
            if !session_guard.is_empty() {
                continue;
            }
            let mut sessions = self.sessions.write().await;
            // Any concurrent caller holding this session prevents removal.
            if Arc::strong_count(&candidate) == 2
                && sessions
                    .get(&id)
                    .is_some_and(|current| Arc::ptr_eq(current, &candidate))
            {
                sessions.remove(&id);
            }
        }
    }
    pub async fn active_session_count(&self) -> usize {
        self.sessions.read().await.len()
    }
    pub async fn session_version(&self, document_id: Uuid) -> Option<u64> {
        let session = self.sessions.read().await.get(&document_id).cloned()?;
        Some(session.lock().await.version())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CollabMessage;

    async fn poll_once<F: std::future::Future>(
        mut future: std::pin::Pin<&mut F>,
    ) -> std::task::Poll<F::Output> {
        std::future::poll_fn(|context| {
            std::task::Poll::Ready(std::future::Future::poll(future.as_mut(), context))
        })
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn periodic_reaper_retries_after_last_external_session_owner_drops() {
        let manager = CollabManager::new();
        let document = Uuid::new_v4();
        let user = Uuid::new_v4();
        let _receiver = manager.join_session(document, user, "before".into()).await;
        manager
            .publish_snapshot(document, serde_json::json!({"x":1}), 1)
            .await;
        let held = manager.session(document).await;
        let weak = Arc::downgrade(&held);
        manager.leave_session(document, _receiver.connection).await;
        assert_eq!(manager.active_session_count().await, 1);
        assert_eq!(held.lock().await.version(), 1);

        // This empty entry has no extra session owner, so it detects an
        // accidentally immediate first tick independently of the held entry.
        let empty_document = Uuid::new_v4();
        drop(manager.session(empty_document).await);
        let empty_weak = {
            let sessions = manager.sessions.read().await;
            Arc::downgrade(sessions.get(&empty_document).unwrap())
        };
        let mut reaper = Box::pin(manager.clone().run_session_reaper());
        assert!(poll_once(reaper.as_mut()).await.is_pending());
        assert_eq!(manager.active_session_count().await, 2);
        tokio::time::advance(std::time::Duration::from_secs(59)).await;
        assert!(poll_once(reaper.as_mut()).await.is_pending());
        assert_eq!(manager.active_session_count().await, 2);
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        assert!(poll_once(reaper.as_mut()).await.is_pending());
        assert_eq!(manager.active_session_count().await, 1);
        assert!(empty_weak.upgrade().is_none());
        for _ in 0..2 {
            tokio::time::advance(std::time::Duration::from_secs(
                SESSION_REAPER_INTERVAL_SECONDS,
            ))
            .await;
            assert!(poll_once(reaper.as_mut()).await.is_pending());
            assert_eq!(manager.active_session_count().await, 1);
            assert!(weak.upgrade().is_some());
        }
        drop(held);
        // No request or leave triggers this final cleanup; only the next tick.
        tokio::time::advance(std::time::Duration::from_secs(
            SESSION_REAPER_INTERVAL_SECONDS,
        ))
        .await;
        assert!(poll_once(reaper.as_mut()).await.is_pending());
        assert_eq!(manager.active_session_count().await, 0);
        assert!(weak.upgrade().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn periodic_reaper_keeps_a_rejoined_session_active() {
        let manager = CollabManager::new();
        let document = Uuid::new_v4();
        let before = Uuid::new_v4();
        let after = Uuid::new_v4();
        let _old_receiver = manager
            .join_session(document, before, "before".into())
            .await;
        let held = manager.session(document).await;
        let weak = Arc::downgrade(&held);
        manager
            .leave_session(document, _old_receiver.connection)
            .await;

        let mut reaper = Box::pin(manager.clone().run_session_reaper());
        assert!(poll_once(reaper.as_mut()).await.is_pending());
        tokio::time::advance(std::time::Duration::from_secs(
            SESSION_REAPER_INTERVAL_SECONDS,
        ))
        .await;
        assert!(poll_once(reaper.as_mut()).await.is_pending());
        let _new_receiver = manager.join_session(document, after, "after".into()).await;
        {
            let registered = manager.session(document).await;
            assert!(Arc::ptr_eq(&held, &registered));
        }
        drop(held);
        for _ in 0..2 {
            tokio::time::advance(std::time::Duration::from_secs(
                SESSION_REAPER_INTERVAL_SECONDS,
            ))
            .await;
            assert!(poll_once(reaper.as_mut()).await.is_pending());
            assert_eq!(manager.active_session_count().await, 1);
            let live = weak.upgrade().expect("the rejoined session remains owned");
            assert_eq!(live.lock().await.roster(before)[0].user_id, after);
        }
        manager
            .leave_session(document, _new_receiver.connection)
            .await;
        assert_eq!(manager.active_session_count().await, 0);
        assert!(weak.upgrade().is_none());
    }

    #[tokio::test]
    async fn cleanup_does_not_detach_a_session_that_rejoins_before_registry_write() {
        let manager = CollabManager::new();
        let document = Uuid::new_v4();
        let user = Uuid::new_v4();
        let _old_receiver = manager.join_session(document, user, "before".into()).await;
        let held = manager.session(document).await;
        let weak = Arc::downgrade(&held);
        manager
            .leave_session(document, _old_receiver.connection)
            .await;
        assert_eq!(manager.active_session_count().await, 1);

        // Arrange the lock queue without sleeps or production hooks. Cleanup
        // waits first for this session mutex; rejoin clones the same Arc and
        // waits second. The registry reader later blocks cleanup's write.
        let session_guard = held.lock().await;
        let registry_guard = manager.sessions.read().await;
        let mut cleanup = Box::pin(manager.cleanup_empty_sessions());
        assert!(poll_once(cleanup.as_mut()).await.is_pending());
        let mut joining = Box::pin(manager.join_session(document, user, "after".into()));
        assert!(poll_once(joining.as_mut()).await.is_pending());
        drop(session_guard);
        assert!(poll_once(cleanup.as_mut()).await.is_pending());

        // A correct cleanup retains the session guard until its registry
        // decision. The old implementation lets this join finish, drops its
        // temporary Arc, then removes the now-active session at strong_count2.
        let joined = match poll_once(joining.as_mut()).await {
            std::task::Poll::Ready(result) => Some(result),
            std::task::Poll::Pending => None,
        };
        drop(held);
        drop(registry_guard);
        cleanup.await;
        let _new_receiver = match joined {
            Some(receiver) => receiver,
            None => joining.await,
        };
        assert_eq!(
            manager.active_session_count().await,
            1,
            "cleanup detached a rejoined active session"
        );
        let live = weak
            .upgrade()
            .expect("the rejoined session's original owner must survive");
        let registered = manager.session(document).await;
        assert!(Arc::ptr_eq(&live, &registered));
        assert_eq!(live.lock().await.roster(Uuid::nil())[0].user_id, user);
    }

    #[tokio::test]
    async fn one_document_gate_does_not_block_another_and_empty_sessions_retire() {
        let manager = CollabManager::new();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let gate = manager.document_gate(a).await;
        let _held = gate.lock().await;
        let user = Uuid::new_v4();
        let _rx = manager.join_session(b, user, "B".into()).await;
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            manager.document_gate(b),
        )
        .await
        .unwrap();
        manager.leave_session(b, _rx.connection).await;
        assert_eq!(manager.active_session_count().await, 0);
    }

    #[tokio::test]
    async fn last_connection_releases_the_session() {
        let manager = CollabManager::new();
        let document = Uuid::new_v4();
        let user = Uuid::new_v4();
        // Keep both receivers alive through retirement: neither may retain the
        // CollabSession itself after its last connection leaves.
        let receiver_a = manager.join_session(document, user, "A".into()).await;
        let receiver_b = manager.join_session(document, user, "A again".into()).await;
        let weak = {
            let sessions = manager.sessions.read().await;
            Arc::downgrade(sessions.get(&document).unwrap())
        };
        manager
            .publish_snapshot(document, serde_json::json!({"committed":true}), 3)
            .await;
        manager.leave_session(document, receiver_a.connection).await;
        assert_eq!(manager.active_session_count().await, 1);
        {
            let live = weak
                .upgrade()
                .expect("the second connection still owns the session");
            let session = live.lock().await;
            assert_eq!(session.roster(Uuid::nil())[0].user_id, user);
            assert_eq!(session.version(), 3);
        }
        manager.leave_session(document, receiver_b.connection).await;
        assert_eq!(manager.active_session_count().await, 0);
        assert_eq!(manager.session_version(document).await, None);
        assert!(weak.upgrade().is_none());
        // Receivers can temporarily retain the shared snapshot; dropping
        // those is separate from the session ownership assertion above.
        drop((receiver_a, receiver_b));
    }

    #[tokio::test]
    async fn document_gate_registry_does_not_retain_the_last_callers_lock() {
        let manager = CollabManager::new();
        let document = Uuid::new_v4();
        let gate = manager.document_gate(document).await;
        let another_caller = manager.document_gate(document).await;
        assert!(Arc::ptr_eq(&gate, &another_caller));
        let weak = Arc::downgrade(&gate);
        drop(gate);
        assert!(weak.upgrade().is_some());
        drop(another_caller);
        assert!(weak.upgrade().is_none());
        // The map may retain a Weak entry; it must not own the lock's payload.
        assert_eq!(manager.gates.lock().await[&document].strong_count(), 0);
    }

    #[tokio::test]
    async fn delayed_old_commit_cannot_publish_over_newer_state() {
        let manager = CollabManager::new();
        let doc = Uuid::new_v4();
        let mut subscription = manager
            .join_session(doc, Uuid::new_v4(), "Observer".into())
            .await;
        for revision in 1..=1100 {
            manager
                .publish_snapshot(doc, serde_json::json!({"revision":revision}), revision)
                .await;
        }
        manager
            .publish_snapshot(doc, serde_json::json!({"old":true}), 2)
            .await;
        manager
            .publish_snapshot(doc, serde_json::json!({"duplicate":true}), 1100)
            .await;
        subscription.snapshots.changed().await.unwrap();
        assert!(matches!(
            subscription.snapshots.borrow_and_update().as_deref(),
            Some(CollabMessage::DocumentState { version: 1100, content }) if content["revision"] == 1100
        ));
        assert!(!subscription.snapshots.has_changed().unwrap());
        assert!(subscription.presence.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn only_one_socket_checks_for_external_commits_per_document_and_period() {
        let manager = CollabManager::new();
        let doc = Uuid::new_v4();
        let period = std::time::Duration::from_secs(2);
        manager
            .join_session(doc, Uuid::new_v4(), "Observer".into())
            .await;
        manager
            .publish_snapshot(doc, serde_json::Value::Null, 7)
            .await;
        assert_eq!(manager.claim_refresh(doc, period).await, Some(7));
        for _ in 0..100 {
            assert_eq!(manager.claim_refresh(doc, period).await, None);
        }
        tokio::time::advance(period).await;
        assert_eq!(manager.claim_refresh(doc, period).await, Some(7));
    }
}
