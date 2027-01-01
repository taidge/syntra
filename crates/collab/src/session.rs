//! Per-document presence and the latest durable snapshot.
use std::{collections::BTreeMap, sync::Arc};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::{broadcast, watch},
    time::Instant,
};
use uuid::Uuid;

use super::operation::{OpId, Operation};

// ---------------------------------------------------------------------------
// Cursor types
// ---------------------------------------------------------------------------

/// Where a user's cursor sits inside the document tree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CursorPosition {
    /// JSON-path-like segments addressing a node (e.g. `["body", "3", "runs", "0"]`).
    pub path: Vec<String>,
    /// Character offset within the addressed node.
    pub offset: usize,
}

/// A contiguous selection (anchor → focus).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectionRange {
    pub start: CursorPosition,
    pub end: CursorPosition,
}

/// A user's cursor/selection state plus display metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserCursor {
    pub user_id: Uuid,
    pub username: String,
    /// CSS-style colour string used to render this user's cursor.
    pub color: String,
    pub position: CursorPosition,
    pub selection: Option<SelectionRange>,
    pub last_active: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Collaboration message
// ---------------------------------------------------------------------------

/// WebSocket messages. Operations are accepted only by the durable server path.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CollabMessage {
    /// A document operation produced by a user.
    Operation(Operation),
    /// Cursor position update.
    CursorUpdate(UserCursor),
    /// Complete list of peers, excluding the recipient's own tabs.
    Participants { users: Vec<UserCursor> },
    /// A new user joined the session.
    UserJoined {
        user_id: Uuid,
        username: String,
        color: String,
    },
    /// A user left the session.
    UserLeft { user_id: Uuid },
    /// Full document state snapshot (sent when a user first joins).
    DocumentState {
        content: serde_json::Value,
        version: u64,
    },
    /// Acknowledgment that an operation has been accepted.
    Ack { op_id: OpId },
    /// Request to synchronise from a given version.
    SyncRequest { from_version: u64 },
    /// An error message for a single client.
    Error { message: String },
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

/// Pre-defined colours assigned to users in round-robin order.
const USER_COLORS: &[&str] = &[
    "#E57373", "#81C784", "#64B5F6", "#FFD54F", "#BA68C8", "#4FC3F7", "#FF8A65", "#AED581",
    "#F06292", "#4DD0E1",
];

/// Both receivers and the initial roster are captured under one session lock.
/// A slow consumer sees only the latest document, independently of cursor traffic.
pub struct Subscription {
    pub connection: Connection,
    pub snapshots: watch::Receiver<Option<Arc<CollabMessage>>>,
    pub presence: broadcast::Receiver<CollabMessage>,
    pub roster: Vec<UserCursor>,
}

/// Server-issued handle. Never reconstructed from an incoming cursor.
#[derive(Clone, Copy)]
pub struct Connection {
    user: Uuid,
    tab: Uuid,
}

// Most recently moved live tab is last, independent of clock precision.
#[derive(Default)]
struct Participant {
    tabs: Vec<(Uuid, UserCursor)>,
}

pub(crate) struct CollabSession {
    participants: BTreeMap<Uuid, Participant>,
    color_index: usize,
    presence: broadcast::Sender<CollabMessage>,
    snapshots: watch::Sender<Option<Arc<CollabMessage>>>,
    pub(crate) next_refresh: Instant,
}

impl CollabSession {
    pub fn new() -> Self {
        Self {
            participants: BTreeMap::new(),
            color_index: 0,
            presence: broadcast::channel(128).0,
            snapshots: watch::channel(None).0,
            next_refresh: Instant::now(),
        }
    }

    pub fn version(&self) -> u64 {
        match self.snapshots.borrow().as_deref() {
            Some(CollabMessage::DocumentState { version, .. }) => *version,
            _ => 0,
        }
    }

    pub fn publish(&self, content: serde_json::Value, version: u64) {
        if version > self.version() {
            self.snapshots
                .send_replace(Some(Arc::new(CollabMessage::DocumentState {
                    content,
                    version,
                })));
        }
    }

    pub(crate) fn roster(&self, exclude: Uuid) -> Vec<UserCursor> {
        self.participants
            .iter()
            .filter(|(id, _)| **id != exclude)
            .filter_map(|(_, peer)| peer.tabs.last().map(|(_, cursor)| cursor.clone()))
            .collect()
    }

    pub fn subscribe(&self, connection: Connection) -> Subscription {
        Subscription {
            connection,
            snapshots: self.snapshots.subscribe(),
            presence: self.presence.subscribe(),
            roster: self.roster(connection.user),
        }
    }

    pub fn join(&mut self, user_id: Uuid, username: String) -> Subscription {
        let connection = Connection {
            user: user_id,
            tab: Uuid::new_v4(),
        };
        let peer = self.participants.entry(user_id).or_default();
        let (username, color) = match peer.tabs.last() {
            Some((_, cursor)) => (cursor.username.clone(), cursor.color.clone()),
            None => {
                let color = USER_COLORS[self.color_index].to_owned();
                self.color_index = (self.color_index + 1) % USER_COLORS.len();
                let _ = self.presence.send(CollabMessage::UserJoined {
                    user_id,
                    username: username.clone(),
                    color: color.clone(),
                });
                (username, color)
            }
        };
        peer.tabs.insert(
            0,
            (
                connection.tab,
                UserCursor {
                    user_id,
                    username,
                    color,
                    position: CursorPosition {
                        path: vec![],
                        offset: 0,
                    },
                    selection: None,
                    last_active: Utc::now(),
                },
            ),
        );
        self.subscribe(connection)
    }

    pub fn leave(&mut self, connection: Connection) {
        let user_id = connection.user;
        let Some(peer) = self.participants.get_mut(&user_id) else {
            return;
        };
        let Some(index) = peer.tabs.iter().position(|(id, _)| *id == connection.tab) else {
            return;
        };
        peer.tabs.remove(index);
        if peer.tabs.is_empty() {
            self.participants.remove(&user_id);
            let _ = self.presence.send(CollabMessage::UserLeft { user_id });
        } else if index == peer.tabs.len() {
            let _ = self
                .presence
                .send(CollabMessage::CursorUpdate(peer.tabs[index - 1].1.clone()));
        }
    }

    pub fn update_cursor(&mut self, connection: Connection, cursor: UserCursor) {
        let Some(peer) = self.participants.get_mut(&connection.user) else {
            return;
        };
        let Some(index) = peer.tabs.iter().position(|(id, _)| *id == connection.tab) else {
            return;
        };
        let (tab, mut current) = peer.tabs.remove(index);
        current.position = cursor.position;
        current.selection = cursor.selection;
        current.last_active = Utc::now();
        let _ = self
            .presence
            .send(CollabMessage::CursorUpdate(current.clone()));
        peer.tabs.push((tab, current));
    }

    pub fn is_empty(&self) -> bool {
        self.participants.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_excludes_self_and_only_first_and_last_tab_emit_events() {
        let mut session = CollabSession::new();
        let alice = Uuid::new_v4();
        let bob = Uuid::new_v4();
        let mut a = session.join(alice, "Alice".into());
        assert!(a.roster.is_empty());
        let b = session.join(bob, "Bob".into());
        assert_eq!(b.roster.len(), 1);
        assert_eq!(b.roster[0].user_id, alice);
        assert!(
            matches!(a.presence.try_recv(), Ok(CollabMessage::UserJoined { user_id, .. }) if user_id == bob)
        );
        let mut cursor = session.roster(alice).remove(0);
        cursor.position.offset = 12;
        cursor.username = "changed".into();
        session.update_cursor(b.connection, cursor);
        assert!(
            matches!(a.presence.try_recv(), Ok(CollabMessage::CursorUpdate(peer)) if peer.username == "Bob")
        );
        let second = session.join(bob, "Second tab".into());
        session.leave(second.connection);
        assert!(a.presence.try_recv().is_err());
        let peers = session.roster(alice);
        assert_eq!(peers[0].username, "Bob");
        assert_eq!(peers[0].position.offset, 12);
        session.leave(b.connection);
        assert!(
            matches!(a.presence.try_recv(), Ok(CollabMessage::UserLeft {user_id}) if user_id == bob)
        );
        assert!(session.roster(alice).is_empty());
    }

    #[test]
    fn closing_the_active_tab_restores_the_last_live_cursor_even_after_lag() {
        let mut session = CollabSession::new();
        let mut observer = session.join(Uuid::new_v4(), "Observer".into());
        let bob = Uuid::new_v4();
        let first = session.join(bob, "Bob".into()).connection;
        let second = session.join(bob, "Bob".into()).connection;
        let mut cursor = session.roster(observer.connection.user).remove(0);
        cursor.user_id = Uuid::nil();
        for i in 0..160 {
            cursor.position.offset = i;
            session.update_cursor(if i % 2 == 0 { first } else { second }, cursor.clone());
        }
        assert!(matches!(
            observer.presence.try_recv(),
            Err(broadcast::error::TryRecvError::Lagged(_))
        ));
        let mut fresh = session.subscribe(observer.connection);
        assert_eq!(fresh.roster.len(), 1);
        assert_eq!(fresh.roster[0].position.offset, 159);
        session.leave(second);
        session.leave(second);
        session.update_cursor(second, cursor);
        assert!(
            matches!(fresh.presence.try_recv(), Ok(CollabMessage::CursorUpdate(c)) if c.user_id == bob && c.position.offset == 158)
        );
        assert!(fresh.presence.try_recv().is_err());
        assert_eq!(
            session.subscribe(observer.connection).roster[0]
                .position
                .offset,
            158
        );
        session.leave(first);
        assert!(
            matches!(fresh.presence.try_recv(), Ok(CollabMessage::UserLeft {user_id}) if user_id == bob)
        );
    }

    #[test]
    fn lagged_presence_resubscribes_with_current_peers_and_future_events() {
        let mut session = CollabSession::new();
        let alice = Uuid::new_v4();
        let bob = Uuid::new_v4();
        let mut a = session.join(alice, "Alice".into());
        for _ in 0..150 {
            let b = session.join(bob, "Bob".into());
            session.leave(b.connection);
        }
        let b = session.join(bob, "Bob".into());
        assert!(matches!(
            a.presence.try_recv(),
            Err(broadcast::error::TryRecvError::Lagged(_))
        ));
        let mut recovered = session.subscribe(a.connection);
        assert_eq!(recovered.roster[0].user_id, bob);
        session.leave(b.connection);
        assert!(
            matches!(recovered.presence.try_recv(), Ok(CollabMessage::UserLeft {user_id}) if user_id == bob)
        );
    }
}
