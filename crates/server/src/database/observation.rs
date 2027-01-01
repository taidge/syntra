//! Diesel statement and transaction events, independent of pool ownership.
use super::{
    memory,
    telemetry::{self, ConnectionTransactionObservation, DatabaseTelemetry, TransactionPhase},
};
use crate::{
    error::AppError,
    middleware::request_observability::{observe_statement, record_sqlite_transaction},
};
use diesel::{
    Connection, SqliteConnection,
    connection::{Instrumentation, InstrumentationEvent},
};
use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::Instant,
};

pub(super) fn install(connection: &mut SqliteConnection, telemetry: Arc<DatabaseTelemetry>) {
    connection.set_instrumentation(SqliteObservation {
        query_started: None,
        transaction: telemetry.connection(),
        transaction_control: None,
        telemetry,
    });
}

struct SqliteObservation {
    query_started: Option<Instant>,
    transaction: Arc<Mutex<ConnectionTransactionObservation>>,
    transaction_control: Option<TransactionPhase>,
    telemetry: Arc<DatabaseTelemetry>,
}

impl Instrumentation for SqliteObservation {
    fn on_connection_event(&mut self, event: InstrumentationEvent<'_>) {
        match event {
            InstrumentationEvent::BeginTransaction { depth, .. } if depth.get() == 1 => {
                self.transaction.lock().unwrap().begin();
                self.transaction_control = Some(TransactionPhase::BeginWait);
                self.publish_transaction();
            }
            InstrumentationEvent::CommitTransaction { depth, .. } if depth.get() == 1 => {
                self.transaction
                    .lock()
                    .unwrap()
                    .change_phase(TransactionPhase::CommitWait);
                self.transaction_control = Some(TransactionPhase::CommitWait);
                self.publish_transaction();
            }
            InstrumentationEvent::RollbackTransaction { depth, .. } if depth.get() == 1 => {
                self.transaction
                    .lock()
                    .unwrap()
                    .change_phase(TransactionPhase::RollbackWait);
                self.transaction_control = Some(TransactionPhase::RollbackWait);
                self.publish_transaction();
            }
            InstrumentationEvent::StartQuery { .. } => {
                self.query_started = Some(Instant::now());
                observe_statement(|observation, operation| {
                    observation
                        .statements_started
                        .fetch_add(1, Ordering::Relaxed);
                    if let Some(operation) = operation {
                        operation.statements_started.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
            InstrumentationEvent::FinishQuery { error, .. } => {
                let elapsed = self.query_started.take().map(|started| started.elapsed());
                let app_error = error.map(|error| AppError::observed(error));
                let error_cause = app_error.as_ref().map(telemetry::database_cause);
                observe_statement(|observation, operation| {
                    if let Some(elapsed) = elapsed {
                        observation
                            .sql_run_us
                            .fetch_add(elapsed.as_micros() as u64, Ordering::Relaxed);
                        observation
                            .statements_completed
                            .fetch_add(1, Ordering::Relaxed);
                        if let Some(operation) = operation {
                            operation
                                .statements_completed
                                .fetch_add(1, Ordering::Release);
                        }
                    }
                    if let Some(error) = &app_error {
                        observation.record_pressure(error);
                    }
                });
                let control = self.transaction_control.take();
                if control.is_none() && error.is_none() {
                    return;
                }
                let mut transaction = self.transaction.lock().unwrap();
                let mut completed_snapshot = None;
                if control == Some(TransactionPhase::BeginWait) && error.is_none() {
                    transaction.change_phase(TransactionPhase::Active);
                } else if control == Some(TransactionPhase::BeginWait)
                    || matches!(
                        control,
                        Some(TransactionPhase::CommitWait | TransactionPhase::RollbackWait)
                    ) && error.is_none()
                {
                    if let Some(snapshot) = transaction.finish() {
                        completed_snapshot = Some(snapshot);
                        self.telemetry.report_transaction_end(
                            &mut transaction,
                            snapshot,
                            error_cause,
                        );
                    }
                } else if error.is_some()
                    && let Some(snapshot) = transaction.snapshot()
                {
                    completed_snapshot = Some(snapshot);
                    self.telemetry
                        .report_transaction_end(&mut transaction, snapshot, error_cause);
                }
                let snapshot = completed_snapshot.or_else(|| transaction.snapshot());
                drop(transaction);
                if let Some(snapshot) = snapshot {
                    record_sqlite_transaction(snapshot);
                }
            }
            _ => {}
        }
    }
}

impl SqliteObservation {
    fn publish_transaction(&self) {
        let snapshot = self.transaction.lock().unwrap().snapshot();
        if let Some(snapshot) = snapshot {
            record_sqlite_transaction(snapshot);
        }
    }
}

pub(super) fn sample_requested_sqlite_memory(connection: &mut SqliteConnection) {
    let Some(observation) = connection
        .instrumentation()
        .downcast_ref::<SqliteObservation>()
    else {
        return;
    };
    let epoch = observation.telemetry.memory_epoch();
    if epoch == 0 {
        return;
    }
    // This is only the existing numeric observation, never an opaque connection,
    // Inner, Admission or WorkerControl owner. Release its lock before FFI.
    let slot = observation.transaction.clone();
    if slot
        .lock()
        .unwrap()
        .memory
        .is_some_and(|sample| sample.epoch == epoch)
    {
        return;
    }
    let sample = memory::sample(connection, epoch);
    let mut observation = slot.lock().unwrap();
    observation.memory = Some(sample);
    observation.memory_pending = true;
}

impl Drop for SqliteObservation {
    fn drop(&mut self) {
        // Closing a connection ends its transaction; a monitor must not retain
        // a stale active-writer description after the physical owner retires.
        let _ = self.transaction.lock().unwrap().finish();
        // Instrumentation replacement/disposal is not proof of physical close.
        self.telemetry
            .memory_observation_disposed(&self.transaction);
    }
}
