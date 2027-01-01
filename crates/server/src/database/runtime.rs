//! Per-connection FIFO dispatch and deadlines for Diesel's blocking adapter.
use super::{diagnostics, worker::WorkerHandle};
use crate::{
    error::AppError,
    middleware::request_observability::{
        WorkerPhase, current_database_observation, current_database_operation,
        with_database_observation,
    },
};
use diesel_async::sync_connection_wrapper::SpawnBlocking;
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::sync::oneshot;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

pub struct SqliteRuntime {
    tail: Option<oneshot::Receiver<()>>,
    operation_timeout: Duration,
    worker: Result<WorkerHandle, Arc<str>>,
}
impl SqliteRuntime {
    pub(crate) fn new(operation_timeout: Duration) -> Self {
        Self {
            tail: None,
            operation_timeout,
            worker: WorkerHandle::start().map_err(|error| Arc::from(error.to_string())),
        }
    }

    #[cfg(test)]
    pub(super) fn worker(&self) -> WorkerHandle {
        self.worker.as_ref().unwrap().clone()
    }
    pub(super) fn with_worker(operation_timeout: Duration, worker: WorkerHandle) -> Self {
        Self {
            tail: None,
            operation_timeout,
            worker: Ok(worker),
        }
    }
}

impl SpawnBlocking for SqliteRuntime {
    fn get_runtime() -> Self {
        Self::new(Duration::from_secs(15))
    }

    fn spawn_blocking<'a, R>(
        &mut self,
        task: impl FnOnce() -> R + Send + 'static,
    ) -> BoxFuture<'a, Result<R, BoxError>>
    where
        R: Send + 'static,
    {
        let predecessor = self.tail.take();
        let (finished, next) = oneshot::channel();
        self.tail = Some(next);
        let observation = current_database_observation();
        let worker_observation = observation.clone();
        let operation = current_database_operation();
        let worker_operation = operation.clone();
        // Registration occurs before predecessor wait. Runtime cancellation
        // destroys the unqueued callback before its outstanding guard retires.
        let prepared = self
            .worker
            .as_ref()
            .map(|handle| {
                handle.prepare(move || {
                    if let Some(progress) = &worker_operation {
                        progress.set_phase(WorkerPhase::Running);
                    }
                    let result = with_database_observation(
                        worker_observation,
                        worker_operation.clone(),
                        task,
                    );
                    if let Some(progress) = &worker_operation {
                        progress.set_phase(WorkerPhase::Returning);
                    }
                    result
                })
            })
            .map_err(Arc::clone);
        let waiting_operation = operation.clone();
        let worker = tokio::spawn(async move {
            if let Some(predecessor) = predecessor {
                if let Some(progress) = &waiting_operation {
                    progress.set_phase(WorkerPhase::WaitingPredecessor);
                }
                let _ = predecessor.await;
            }
            if let Some(progress) = &waiting_operation {
                progress.set_phase(WorkerPhase::BlockingQueue);
            }
            let result = match prepared {
                Ok(prepared) => prepared.run().await,
                Err(error) => Err(Box::new(std::io::Error::other(error.to_string())) as BoxError),
            };
            let _ = finished.send(());
            result
        });
        let timeout = self.operation_timeout;
        Box::pin(async move {
            let result = tokio::time::timeout(timeout, worker)
                .await
                .map_err(|_| -> BoxError {
                    let timeout = diagnostics::DatabaseCause::OperationTimeout;
                    if let Some(observation) = observation {
                        observation.record_pressure(&AppError::database(timeout));
                        if let Some(operation) = operation {
                            observation.record_operation_timeout(&operation);
                        }
                    }
                    Box::new(diagnostics::WorkerTimeout)
                })?;
            result.map_err(|error| -> BoxError { Box::new(error) })?
        })
    }
}
