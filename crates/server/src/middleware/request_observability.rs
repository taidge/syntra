//! Correlate overload responses without logging credentials or user input.

use std::future::Future;
use std::sync::atomic::{
    AtomicU8, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex};
use std::time::Instant;

mod write_trace;
use write_trace::WriteTrace;

use crate::error::AppError;
use salvo::prelude::*;

use crate::database::telemetry::TransactionSnapshot;
pub(crate) use crate::database::telemetry::database_cause;

#[derive(Clone, Copy)]
struct UnavailableReason {
    stage: &'static str,
    cause: &'static str,
}

#[derive(Default)]
pub(crate) struct DatabaseObservation {
    request_id: Option<uuid::Uuid>,
    write_trace: Option<Arc<WriteTrace>>,
    pub(crate) checkout_attempts: AtomicU64,
    pub(crate) checkouts_acquired: AtomicU64,
    pub(crate) checkout_wait_us: AtomicU64,
    pub(crate) statements_started: AtomicU64,
    pub(crate) statements_completed: AtomicU64,
    pub(crate) sql_run_us: AtomicU64,
    pub(crate) document_write_us: AtomicU64,
    local_writes: AtomicU64,
    local_times: [AtomicU64; 9],
    writer_wait_us: AtomicU64,
    reserve_wait_us: AtomicU64,
    finish_wait_us: AtomicU64,
    commit_wait_us: AtomicU64,
    last_database_error: Mutex<Option<&'static str>>,
    unavailable_reason: Mutex<Option<UnavailableReason>>,
    operation_timeout: Mutex<Option<OperationTimeout>>,
    transaction: Mutex<Option<TransactionSnapshot>>,
}

impl DatabaseObservation {
    // Capture the label in the waiting task. The SQL worker only receives
    // its operation context after it has acquired the writer and connection.
    pub(crate) fn record_writer_wait(&self, start: Instant, elapsed_us: u64, acquired: bool) {
        self.writer_wait_us.fetch_add(elapsed_us, Relaxed);
        let _ = DATABASE_STAGE.try_with(|stage| {
            if let Some(trace) = &self.write_trace {
                trace.queue(stage, start, elapsed_us, acquired);
            }
            let counter = match *stage {
                "blob_write_reservation" => &self.reserve_wait_us,
                "blob_write_finish" => &self.finish_wait_us,
                "document_metadata_commit" => &self.commit_wait_us,
                _ => return,
            };
            counter.fetch_add(elapsed_us, Relaxed);
        });
    }

    pub(crate) fn record_local_write(&self, times: [Instant; 10]) {
        self.local_writes.fetch_add(1, Relaxed);
        for (counter, interval) in self.local_times.iter().zip(times.windows(2)) {
            counter.fetch_add((interval[1] - interval[0]).as_micros() as u64, Relaxed);
        }
    }
}

struct DatabaseObservationContext {
    observation: Arc<DatabaseObservation>,
    operation: Option<Arc<DatabaseOperationProgress>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum WorkerPhase {
    AsyncQueue,
    WaitingPredecessor,
    BlockingQueue,
    Running,
    Returning,
}

impl WorkerPhase {
    fn label(self) -> &'static str {
        match self {
            Self::AsyncQueue => "async_queue",
            Self::WaitingPredecessor => "waiting_predecessor",
            Self::BlockingQueue => "blocking_queue",
            Self::Running => "running",
            Self::Returning => "returning",
        }
    }
}

pub(crate) struct DatabaseOperationProgress {
    stage: &'static str,
    phase: AtomicU8,
    pub(crate) statements_started: AtomicU64,
    pub(crate) statements_completed: AtomicU64,
}

#[derive(Clone, Copy, Debug)]
struct OperationTimeout {
    stage: &'static str,
    phase: WorkerPhase,
    statements_started: u64,
    statements_completed: u64,
}

struct DatabaseSnapshot {
    checkout_attempts: u64,
    checkouts_acquired: u64,
    checkout_wait_us: u64,
    statements_started: u64,
    statements_completed: u64,
    sql_run_us: u64,
    last_observed_db_pressure: Option<&'static str>,
    unavailable_reason: Option<UnavailableReason>,
    operation: Option<OperationTimeout>,
    transaction: Option<TransactionSnapshot>,
}

impl DatabaseOperationProgress {
    pub(crate) fn set_phase(&self, phase: WorkerPhase) {
        self.phase.store(phase as u8, Release);
    }

    fn snapshot(&self) -> OperationTimeout {
        let phase = match self.phase.load(Acquire) {
            phase if phase == WorkerPhase::AsyncQueue as u8 => WorkerPhase::AsyncQueue,
            phase if phase == WorkerPhase::WaitingPredecessor as u8 => {
                WorkerPhase::WaitingPredecessor
            }
            phase if phase == WorkerPhase::BlockingQueue as u8 => WorkerPhase::BlockingQueue,
            phase if phase == WorkerPhase::Running as u8 => WorkerPhase::Running,
            _ => WorkerPhase::Returning,
        };
        // Read completed first so a concurrently starting query cannot make
        // the reported completed count exceed the started count.
        let statements_completed = self.statements_completed.load(Acquire);
        OperationTimeout {
            stage: self.stage,
            phase,
            statements_started: self.statements_started.load(Relaxed),
            statements_completed,
        }
    }
}

tokio::task_local! {
    static DATABASE_OBSERVATION: DatabaseObservationContext;
    static DATABASE_STAGE: &'static str;
    static DATABASE_OPERATION: Arc<DatabaseOperationProgress>;
}

/// Generated by this server, never taken from a caller-supplied header.
pub(crate) fn current_request_id() -> Option<uuid::Uuid> {
    DATABASE_OBSERVATION
        .try_with(|ctx| ctx.observation.request_id)
        .ok()
        .flatten()
}

pub(crate) fn current_database_observation() -> Option<Arc<DatabaseObservation>> {
    DATABASE_OBSERVATION
        .try_with(|context| context.observation.clone())
        .ok()
}

pub(crate) fn current_write_trace() -> Option<Arc<WriteTrace>> {
    DATABASE_OBSERVATION
        .try_with(|context| context.observation.write_trace.clone())
        .ok()
        .flatten()
}

pub(crate) fn observe_database_operation<T>(work: impl FnOnce() -> T) -> T {
    let Ok(stage) = DATABASE_STAGE.try_with(|&stage| stage) else {
        return work();
    };
    // Only the labeled call's worker receives this state. A lease's later
    // cleanup barrier is independent and cannot overwrite the deadline phase.
    DATABASE_OPERATION.sync_scope(
        Arc::new(DatabaseOperationProgress {
            stage,
            phase: AtomicU8::new(WorkerPhase::AsyncQueue as u8),
            statements_started: AtomicU64::new(0),
            statements_completed: AtomicU64::new(0),
        }),
        work,
    )
}

pub(crate) fn current_database_operation() -> Option<Arc<DatabaseOperationProgress>> {
    DATABASE_OPERATION.try_with(Arc::clone).ok()
}

pub(crate) fn observe_statement(
    record: impl FnOnce(&DatabaseObservation, Option<&DatabaseOperationProgress>),
) {
    let _ = DATABASE_OBSERVATION.try_with(|context| {
        record(&context.observation, context.operation.as_deref());
    });
}

pub(crate) fn record_sqlite_transaction(snapshot: TransactionSnapshot) {
    observe_statement(|observation, _| {
        if snapshot.finished
            && let Some(trace) = &observation.write_trace
        {
            trace.transaction(snapshot);
        }
        *observation.transaction.lock().unwrap() = Some(snapshot);
    });
}

/// Propagate only observation to the SQLite worker. No change to task ownership
/// or cancellation semantics is needed.
pub(crate) fn with_database_observation<T>(
    observation: Option<Arc<DatabaseObservation>>,
    operation: Option<Arc<DatabaseOperationProgress>>,
    work: impl FnOnce() -> T,
) -> T {
    match observation {
        Some(observation) => DATABASE_OBSERVATION.sync_scope(
            DatabaseObservationContext {
                observation,
                operation,
            },
            work,
        ),
        None => work(),
    }
}

/// Capture from the calling task, before the returned future is spawned.
pub(crate) fn with_request_database_observation<F: Future>(
    work: F,
) -> impl Future<Output = F::Output> {
    let observation = current_database_observation();
    async move {
        match observation {
            Some(observation) => scope_database_observation(observation, work).await,
            None => work.await,
        }
    }
}

async fn scope_database_observation<F: Future>(
    observation: Arc<DatabaseObservation>,
    work: F,
) -> F::Output {
    DATABASE_OBSERVATION
        .scope(
            DatabaseObservationContext {
                observation,
                operation: None,
            },
            work,
        )
        .await
}

/// A WebSocket upgrade's request scope does not describe subsequent messages.
/// Each operation owns fresh counters, including its final authorization check.
pub(crate) async fn observe_ws_operation<T>(
    document_id: uuid::Uuid,
    op_client_id: uuid::Uuid,
    op_counter: u64,
    work: impl Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    let db = Arc::new(DatabaseObservation::default());
    let started = Instant::now();
    let result =
        scope_database_observation(db.clone(), with_database_stage("ws_operation", work)).await;
    if let Err(error) = &result
        && error.status_code() >= 500
    {
        let DatabaseSnapshot {
            checkout_attempts,
            checkouts_acquired,
            checkout_wait_us,
            statements_started,
            statements_completed,
            sql_run_us,
            last_observed_db_pressure,
            unavailable_reason,
            operation,
            transaction,
        } = db.snapshot();
        let fallback_cause = match error {
            AppError::Database(_) => database_cause(error),
            AppError::Storage(_) => "storage_failure",
            AppError::Internal(_) => "internal_failure",
            _ => "server_failure",
        };
        let reason = unavailable_reason.unwrap_or(UnavailableReason {
            stage: "ws_operation",
            cause: fallback_cause,
        });
        let operation_stage = operation.map(|operation| operation.stage);
        let operation_phase = operation.map(|operation| operation.phase.label());
        let operation_statements_started = operation.map(|operation| operation.statements_started);
        let operation_statements_completed =
            operation.map(|operation| operation.statements_completed);
        let elapsed_us = started.elapsed().as_micros() as u64;
        let transaction_stage = transaction.map(|value| value.stage.label());
        let transaction_phase = transaction.map(TransactionSnapshot::phase_label);
        let transaction_known_immediate = transaction.map(|value| value.known_immediate);
        let transaction_finished = transaction.map(|value| value.finished);
        let transaction_elapsed_us = transaction.map(TransactionSnapshot::elapsed_us);
        let transaction_begin_wait_us = transaction.map(TransactionSnapshot::begin_wait_us);
        tracing::warn!(
            %document_id, %op_client_id, op_counter,
            stage = reason.stage, cause = reason.cause, ?last_observed_db_pressure,
            ?operation_stage, ?operation_phase, ?operation_statements_started,
            ?operation_statements_completed, elapsed_us, checkout_attempts,
            checkouts_acquired, checkout_wait_us, statements_started,
            statements_completed, sql_run_us,
            writer_wait_us = db.writer_wait_us.load(Relaxed),
            reserve_wait_us = db.reserve_wait_us.load(Relaxed),
            finish_wait_us = db.finish_wait_us.load(Relaxed),
            commit_wait_us = db.commit_wait_us.load(Relaxed),
            ?transaction_stage, ?transaction_phase, ?transaction_known_immediate,
            ?transaction_finished, ?transaction_elapsed_us, ?transaction_begin_wait_us,
            "WebSocket operation failed"
        );
    }
    result
}

/// Mark a stage only when its error is propagated. Nested stages can retain a
/// more specific reason as their error is rendered by an outer handler.
pub(crate) async fn with_database_stage<T>(
    stage: &'static str,
    work: impl Future<Output = Result<T, AppError>>,
) -> Result<T, AppError> {
    if DATABASE_OBSERVATION.try_with(|_| ()).is_err() {
        return work.await;
    }
    let result = DATABASE_STAGE.scope(stage, work).await;
    if let Err(error) = &result {
        record_database_response(stage, error);
    }
    result
}

impl DatabaseObservation {
    fn snapshot(&self) -> DatabaseSnapshot {
        // Read completion before started, matching timeout progress snapshots
        // when a late worker is still finishing.
        let statements_completed = self.statements_completed.load(Relaxed);
        DatabaseSnapshot {
            checkout_attempts: self.checkout_attempts.load(Relaxed),
            checkouts_acquired: self.checkouts_acquired.load(Relaxed),
            checkout_wait_us: self.checkout_wait_us.load(Relaxed),
            statements_started: self.statements_started.load(Relaxed),
            statements_completed,
            sql_run_us: self.sql_run_us.load(Relaxed),
            last_observed_db_pressure: *self.last_database_error.lock().unwrap(),
            unavailable_reason: *self.unavailable_reason.lock().unwrap(),
            operation: *self.operation_timeout.lock().unwrap(),
            transaction: *self.transaction.lock().unwrap(),
        }
    }

    pub(crate) fn record_pressure(&self, error: &AppError) {
        if error.is_transient_database() {
            *self.last_database_error.lock().unwrap() = Some(database_cause(error));
        }
    }

    pub(crate) fn record_operation_timeout(&self, operation: &DatabaseOperationProgress) {
        *self.operation_timeout.lock().unwrap() = Some(operation.snapshot());
    }
}

pub(crate) fn record_failure(stage: &'static str, cause: &'static str) {
    let _ = DATABASE_OBSERVATION.try_with(|context| {
        *context.observation.unavailable_reason.lock().unwrap() =
            Some(UnavailableReason { stage, cause });
    });
}

pub(crate) fn record_database_response(stage: &'static str, error: &AppError) {
    if error.is_transient_database() {
        let _ = DATABASE_OBSERVATION.try_with(|context| {
            context
                .observation
                .unavailable_reason
                .lock()
                .unwrap()
                .get_or_insert_with(|| UnavailableReason {
                    stage,
                    cause: database_cause(error),
                });
        });
    }
}

/// Install before IP rules and authentication so early rejections get the
/// same generated identifier and timing information as handler responses.
#[handler]
pub async fn observe_http_request(
    req: &mut Request,
    depot: &mut Depot,
    res: &mut Response,
    ctrl: &mut FlowCtrl,
) {
    let request_id = uuid::Uuid::new_v4();
    let started = Instant::now();
    let db = Arc::new(DatabaseObservation {
        request_id: Some(request_id),
        write_trace: WriteTrace::enabled(started),
        ..Default::default()
    });
    scope_database_observation(db.clone(), ctrl.call_next(req, depot, res)).await;

    res.headers_mut().insert(
        "x-request-id",
        request_id
            .to_string()
            .parse()
            .expect("UUID is a valid header value"),
    );
    let elapsed_us = started.elapsed().as_micros() as u64;
    let DatabaseSnapshot {
        checkout_attempts,
        checkouts_acquired,
        checkout_wait_us,
        statements_started,
        statements_completed,
        sql_run_us,
        last_observed_db_pressure,
        unavailable_reason,
        operation,
        transaction,
    } = db.snapshot();
    let status = res.status_code.unwrap_or(StatusCode::OK);
    if let Some(trace) = &db.write_trace {
        trace.emit(request_id, status.as_u16());
    }
    let reason = if matches!(
        status,
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS
    ) {
        unavailable_reason
    } else {
        None
    };
    if status == StatusCode::SERVICE_UNAVAILABLE
        || status == StatusCode::TOO_MANY_REQUESTS && reason.is_some()
    {
        let reason = reason.unwrap_or(UnavailableReason {
            stage: "response",
            cause: "unspecified",
        });
        let operation_stage = operation.map(|operation| operation.stage);
        let operation_phase = operation.map(|operation| operation.phase.label());
        let operation_statements_started = operation.map(|operation| operation.statements_started);
        let operation_statements_completed =
            operation.map(|operation| operation.statements_completed);
        let transaction_stage = transaction.map(|value| value.stage.label());
        let transaction_phase = transaction.map(TransactionSnapshot::phase_label);
        let transaction_known_immediate = transaction.map(|value| value.known_immediate);
        let transaction_finished = transaction.map(|value| value.finished);
        let transaction_elapsed_us = transaction.map(TransactionSnapshot::elapsed_us);
        let transaction_begin_wait_us = transaction.map(TransactionSnapshot::begin_wait_us);
        tracing::warn!(
            %request_id, stage = reason.stage, cause = reason.cause, ?last_observed_db_pressure,
            ?operation_stage, ?operation_phase, ?operation_statements_started,
            ?operation_statements_completed,
            elapsed_us, checkout_attempts, checkouts_acquired, checkout_wait_us,
            statements_started, statements_completed, sql_run_us,
            writer_wait_us = db.writer_wait_us.load(Relaxed),
            reserve_wait_us = db.reserve_wait_us.load(Relaxed),
            finish_wait_us = db.finish_wait_us.load(Relaxed),
            commit_wait_us = db.commit_wait_us.load(Relaxed),
            ?transaction_stage, ?transaction_phase, ?transaction_known_immediate,
            ?transaction_finished, ?transaction_elapsed_us, ?transaction_begin_wait_us,
            "HTTP {} response", status.as_u16()
        );
    } else {
        let [
            reserve,
            copy,
            queue,
            prepare,
            create,
            write,
            close,
            resume,
            finish,
        ] = &db.local_times;
        let (create, write, close) = (
            create.load(Relaxed),
            write.load(Relaxed),
            close.load(Relaxed),
        );
        tracing::trace!(
            %request_id, elapsed_us, checkout_attempts, checkouts_acquired, checkout_wait_us,
            statements_started, statements_completed, sql_run_us,
            document_write_us = db.document_write_us.load(Relaxed),
            local_writes = db.local_writes.load(Relaxed),
            local_reserve_us = reserve.load(Relaxed),
            local_copy_us = copy.load(Relaxed),
            local_queue_us = queue.load(Relaxed),
            local_prepare_us = prepare.load(Relaxed),
            local_write_us = create + write + close,
            local_create_us = create,
            local_write_all_us = write,
            local_close_us = close,
            local_resume_us = resume.load(Relaxed),
            local_finish_us = finish.load(Relaxed),
            writer_wait_us = db.writer_wait_us.load(Relaxed),
            reserve_wait_us = db.reserve_wait_us.load(Relaxed),
            finish_wait_us = db.finish_wait_us.load(Relaxed),
            commit_wait_us = db.commit_wait_us.load(Relaxed),
            transaction_stage = transaction.map(|value| value.stage.label()),
            transaction_finished = transaction.map(|value| value.finished),
            transaction_elapsed_us = transaction.map(TransactionSnapshot::elapsed_us),
            transaction_begin_wait_us = transaction.map(TransactionSnapshot::begin_wait_us),
            "HTTP request completed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{Database, SqliteRuntime};
    use diesel::RunQueryDsl;
    use diesel_async::sync_connection_wrapper::SpawnBlocking;
    use std::io::{self, Write};
    use std::time::Duration;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn nested_writer_waits_belong_only_to_the_active_stage() {
        let db = Arc::new(DatabaseObservation::default());
        scope_database_observation(db.clone(), async {
            db.record_writer_wait(Instant::now(), 1, true);
            with_database_stage("document_metadata_commit", async {
                for (stage, us) in [("blob_write_reservation", 2), ("blob_write_finish", 4)] {
                    with_database_stage(stage, async {
                        tokio::task::yield_now().await;
                        db.record_writer_wait(Instant::now(), us, true);
                        Ok(())
                    })
                    .await?;
                }
                db.record_writer_wait(Instant::now(), 8, true);
                Ok(())
            })
            .await
            .unwrap();
        })
        .await;
        assert_eq!(db.writer_wait_us.load(Relaxed), 15);
        assert_eq!(db.reserve_wait_us.load(Relaxed), 2);
        assert_eq!(db.finish_wait_us.load(Relaxed), 4);
        assert_eq!(db.commit_wait_us.load(Relaxed), 8);
    }

    #[tokio::test]
    async fn local_write_intervals_cover_completed_writes_only() {
        use crate::services::{StorageBackend, StorageService};
        let root = tempfile::tempdir().unwrap();
        let storage = StorageBackend::Local(StorageService::new(root.path().to_str().unwrap()));
        let db = Arc::new(DatabaseObservation::default());
        scope_database_observation(db.clone(), async {
            let start = Instant::now();
            for path in ["first/item", "second/item"] {
                storage
                    .write_file(path, b"data", "text/plain")
                    .await
                    .unwrap();
            }
            let elapsed = start.elapsed().as_micros() as u64;
            let totals = || db.local_times.each_ref().map(|v| v.load(Relaxed));
            let timings = totals();
            assert_eq!(db.local_writes.load(Relaxed), 2);
            assert!(timings.iter().sum::<u64>() <= elapsed);
            assert!(
                storage
                    .write_file("first/item/child", b"x", "text/plain")
                    .await
                    .is_err()
            );
            assert_eq!(storage.read_file("first/item").await.unwrap(), b"data");
            storage.delete_file("second/item").await.unwrap();
            assert_eq!(db.local_writes.load(Relaxed), 2);
            assert_eq!(totals(), timings);
        })
        .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn failed_finalization_keeps_file_and_reservation_intervals() {
        use crate::services::{StorageBackend, StorageService};
        use diesel::connection::SimpleConnection;

        let logs = LogCapture::default();
        let _subscriber =
            tracing::subscriber::set_default(logs.subscriber_at(tracing::Level::TRACE));
        let root = tempfile::tempdir().unwrap();
        let database = Database::test_pool(&root.path().join("write.db"), 1);
        database
            .run_startup_migrations(|connection| {
                crate::migrations::run(connection)?;
                connection.batch_execute(
                    "CREATE TRIGGER fence BEFORE UPDATE OF state ON blob_inventory
                 WHEN NEW.state='ready' BEGIN SELECT RAISE(ABORT, 'private_abort'); END;",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let storage = StorageBackend::Local(StorageService::new(root.path().to_str().unwrap()));
        storage.attach_database(database.clone()).unwrap();
        let id = uuid::Uuid::new_v4();
        let observation = Arc::new(DatabaseObservation {
            request_id: Some(id),
            write_trace: WriteTrace::enabled(Instant::now()),
            ..Default::default()
        });
        scope_database_observation(observation.clone(), async {
            let pool = database.clone();
            tokio::spawn(with_request_database_observation(async move {
                assert_eq!(current_request_id(), Some(id));
                pool.run(move |_| {
                    assert_eq!(current_request_id(), Some(id));
                    Ok::<_, diesel::result::Error>(())
                })
                .await
                .unwrap();
            }))
            .await
            .unwrap();
            let error = storage
                .write_file("private_filename", b"private_data", "text/plain")
                .await
                .unwrap_err();
            assert!(matches!(error, AppError::Database(_)));
        })
        .await;
        assert!(current_request_id().is_none());
        database
            .run(|_| {
                assert!(current_request_id().is_none());
                Ok::<_, diesel::result::Error>(())
            })
            .await
            .unwrap();
        assert_eq!(
            std::fs::read(root.path().join("private_filename")).unwrap(),
            b"private_data"
        );
        assert_eq!(observation.local_writes.load(Relaxed), 1);
        let trace = observation.write_trace.as_ref().unwrap();
        assert!(!logs.text().contains("HTTP write interval"));
        trace.emit(id, 500);
        let text = logs.text();
        let lines = text
            .lines()
            .filter(|line| line.contains("HTTP write interval"))
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), 4, "{text}");
        for (index, kind) in ["writer_queue", "transaction", "file_create", "writer_queue"]
            .iter()
            .enumerate()
        {
            let line = lines[index];
            assert!(
                line.contains(&id.to_string()) && line.contains(&format!("kind=\"{kind}\"")),
                "{line}"
            );
            assert!(line.contains("status=500") && line.contains("truncated=false"));
            assert!(!line.contains("private_"));
        }
        assert!(
            lines[1].contains("transaction_sequence=") && lines[1].contains("connection_sequence=")
        );
        assert!(lines[1].contains("phase=\"write_commit_wait\""));
        assert!(lines[3].contains("stage=\"blob_write_finish\""));
        #[cfg(windows)]
        for line in [lines[1], lines[2]] {
            assert!(line.contains("worker_tid="));
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn writer_timeout_is_not_a_database_transaction() {
        let logs = LogCapture::default();
        let _subscriber =
            tracing::subscriber::set_default(logs.subscriber_at(tracing::Level::TRACE));
        let root = tempfile::tempdir().unwrap();
        let database = Database::with_timeouts(
            root.path().join("write.db").to_str().unwrap(),
            2,
            Duration::from_millis(200),
            Duration::from_secs(15),
            Duration::from_secs(3),
        )
        .unwrap();
        database.run_startup_migrations(|_| Ok(())).await.unwrap();
        let (held, ready) = oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let owner = database.clone();
        let writer = tokio::spawn(async move {
            owner
                .run_write(move |_| {
                    held.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(10)).unwrap();
                    Ok::<_, AppError>(())
                })
                .await
        });
        ready.await.unwrap();
        let id = uuid::Uuid::new_v4();
        let db = Arc::new(DatabaseObservation {
            request_id: Some(id),
            write_trace: WriteTrace::enabled(Instant::now()),
            ..Default::default()
        });
        let result = scope_database_observation(
            db.clone(),
            with_database_stage(
                "blob_write_reservation",
                database.run_write(|_| -> Result<(), AppError> { panic!("writer must not run") }),
            ),
        )
        .await;
        release.send(()).unwrap();
        writer.await.unwrap().unwrap();
        assert_eq!(result.unwrap_err().status_code(), 503);
        db.write_trace.as_ref().unwrap().emit(id, 503);
        let text = logs.text();
        let mut events = text
            .lines()
            .filter(|line| line.contains("HTTP write interval"));
        let event = events.next().unwrap();
        assert!(
            event.contains("success=false") && event.contains("kind=\"writer_queue\""),
            "{event}"
        );
        assert!(!event.contains("worker_tid=") && !event.contains("transaction_sequence="));
        assert!(events.next().is_none());
    }

    #[derive(Clone, Default)]
    struct LogCapture(Arc<Mutex<Vec<u8>>>);

    impl Write for LogCapture {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl LogCapture {
        fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync + 'static {
            self.subscriber_at(tracing::Level::WARN)
        }
        fn subscriber_at(
            &self,
            level: tracing::Level,
        ) -> impl tracing::Subscriber + Send + Sync + 'static {
            let writer = self.clone();
            tracing_subscriber::fmt()
                .with_ansi(false)
                .without_time()
                .with_max_level(level)
                .with_writer(move || writer.clone())
                .finish()
        }
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    async fn settled(database: &Database) {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let status = database.state();
                if status.admitted_operations == 0 && status.connections == status.idle_connections
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("owned database cleanup must retire");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn websocket_scopes_only_warn_for_server_failures_and_do_not_log_error_text() {
        let logs = LogCapture::default();
        let _subscriber = tracing::subscriber::set_default(logs.subscriber());
        let document = uuid::Uuid::new_v4();
        let client = uuid::Uuid::new_v4();
        observe_ws_operation(document, client, 1, async { Ok::<_, AppError>(()) })
            .await
            .unwrap();
        for error in [
            AppError::Conflict("private-document-sentinel".into()),
            AppError::Auth("private-token-sentinel".into()),
            AppError::RateLimit("private-budget-sentinel".into()),
        ] {
            observe_ws_operation(document, client, 2, async { Err::<(), _>(error) })
                .await
                .unwrap_err();
        }
        assert!(logs.text().is_empty());
        observe_ws_operation(document, client, 3, async {
            Err::<(), _>(AppError::Storage(
                "private-token-sentinel/private-document-sentinel".into(),
            ))
        })
        .await
        .unwrap_err();
        let text = logs.text();
        assert_eq!(text.matches("WebSocket operation failed").count(), 1);
        assert!(text.contains("cause=\"storage_failure\""));
        assert!(text.contains("operation_phase=None"));
        assert!(!text.contains("private-token-sentinel"));
        assert!(!text.contains("private-document-sentinel"));
        assert!(!text.contains("private-budget-sentinel"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn websocket_operation_inherits_spawned_sql_stage_and_isolates_late_cleanup() {
        let logs = LogCapture::default();
        let _subscriber = tracing::subscriber::set_default(logs.subscriber());
        let document = uuid::Uuid::new_v4();
        let client = uuid::Uuid::new_v4();
        for (counter, stage) in ["blob_write_finish", "document_metadata_commit"]
            .into_iter()
            .enumerate()
        {
            let database = Database::with_timeouts(
                ":memory:",
                1,
                Duration::from_secs(3),
                Duration::from_millis(500),
                Duration::from_millis(30),
            )
            .unwrap();
            database.run_startup_migrations(|_| Ok(())).await.unwrap();
            settled(&database).await;
            let worker_db = database.clone();
            let (release, blocked) = std::sync::mpsc::channel();
            let (entered, started) = oneshot::channel();
            let (captured, observation) = oneshot::channel();
            let work = observe_ws_operation(document, client, counter as u64, async move {
                let parent = current_database_observation().unwrap();
                assert!(captured.send(parent.clone()).is_ok());
                let spawned = with_request_database_observation(async move {
                    assert!(Arc::ptr_eq(
                        &parent,
                        &current_database_observation().unwrap()
                    ));
                    with_database_stage(
                        stage,
                        worker_db.run(move |connection| {
                            diesel::sql_query("CREATE TABLE probe(value INTEGER)")
                                .execute(connection)?;
                            entered.send(()).unwrap();
                            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                            Ok::<_, AppError>(())
                        }),
                    )
                    .await
                });
                tokio::spawn(spawned).await.unwrap()
            });
            let task = tokio::spawn(work);
            let observation = observation.await.unwrap();
            tokio::time::timeout(Duration::from_secs(3), started)
                .await
                .unwrap()
                .unwrap();
            let error = task.await.unwrap().unwrap_err();
            assert_eq!(database_cause(&error), "operation_timeout");
            let snapshot = observation.snapshot();
            let operation = snapshot.operation.unwrap();
            assert_eq!(operation.stage, stage);
            assert_eq!(operation.phase, WorkerPhase::Running);
            assert_eq!(operation.statements_started, 1);
            assert_eq!(operation.statements_completed, 1);
            assert_eq!(snapshot.unavailable_reason.unwrap().stage, stage);
            assert_eq!(snapshot.checkout_attempts, 1);
            assert_eq!(snapshot.checkouts_acquired, 1);
            assert_eq!(snapshot.statements_started, 1);
            assert_eq!(snapshot.statements_completed, 1);

            // A new operation starts while the old worker still owns cleanup.
            observe_ws_operation(document, client, 100 + counter as u64, async {
                let fresh = current_database_observation().unwrap();
                assert!(!Arc::ptr_eq(&fresh, &observation));
                assert_eq!(fresh.snapshot().checkout_attempts, 0);
                assert!(fresh.snapshot().unavailable_reason.is_none());
                assert!(fresh.snapshot().operation.is_none());
                release.send(()).unwrap();
                settled(&database).await;
                assert_eq!(fresh.snapshot().statements_started, 0);
                assert!(fresh.snapshot().operation.is_none());
                Ok::<_, AppError>(())
            })
            .await
            .unwrap();
            let late = observation.snapshot().operation.unwrap();
            assert_eq!(late.stage, stage);
            assert_eq!(late.phase, WorkerPhase::Running);
        }
        let text = logs.text();
        assert_eq!(text.matches("WebSocket operation failed").count(), 2);
        assert!(text.contains("stage=\"blob_write_finish\""));
        assert!(text.contains("stage=\"document_metadata_commit\""));
        assert!(text.contains("operation_phase=Some(\"running\")"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_deadline_waiting_for_the_predecessor_reports_no_running_sql() {
        let mut runtime = SqliteRuntime::new(Duration::from_millis(250));
        let (release, blocked) = std::sync::mpsc::channel();
        let (entered, started) = oneshot::channel();
        let first = runtime.spawn_blocking(move || {
            entered.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        tokio::time::timeout(Duration::from_secs(3), started)
            .await
            .unwrap()
            .unwrap();

        let (executed, mut execution) = oneshot::channel();
        let observation = Arc::new(DatabaseObservation::default());
        DATABASE_OBSERVATION
            .scope(
                DatabaseObservationContext {
                    observation: observation.clone(),
                    operation: None,
                },
                async {
                    let error = with_database_stage("document_preflight", async {
                        let queued = observe_database_operation(|| {
                            runtime.spawn_blocking(move || executed.send(()).unwrap())
                        });
                        queued.await.map_err(AppError::database)
                    })
                    .await
                    .unwrap_err();
                    assert!(error.is_transient_database());
                    record_database_response("documents", &error);
                },
            )
            .await;
        let detail = observation.operation_timeout.lock().unwrap().unwrap();
        assert_eq!(detail.stage, "document_preflight");
        assert_eq!(detail.phase, WorkerPhase::WaitingPredecessor);
        assert_eq!(detail.statements_started, 0);
        assert_eq!(detail.statements_completed, 0);
        let reason = observation.unavailable_reason.lock().unwrap().unwrap();
        assert_eq!(reason.stage, "document_preflight");
        assert_eq!(reason.cause, "operation_timeout");
        assert_eq!(
            execution.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        );

        release.send(()).unwrap();
        first.await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), execution)
            .await
            .unwrap()
            .unwrap();
    }
}
