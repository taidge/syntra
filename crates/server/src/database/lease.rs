//! A checked-out connection owns its admission through the cleanup barrier.
//! Only a successful, transaction-free barrier may publish an idle slot.
use super::{DbConnection, SqliteManager, observation, worker::WorkerHandle};
use deadpool::managed::Object;
use diesel::{
    Connection, SqliteConnection,
    connection::{TransactionManager, TransactionManagerStatus},
    result::Error,
};
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};
use tokio::sync::OwnedSemaphorePermit;

pub(super) type Admission = Arc<OwnedSemaphorePermit>;

// Field drop order matters. Close the wrapper before handing the permit to
// the worker, including when disposal unwinds or native work is still running.
pub(super) struct ManagedSqlite {
    pub(super) connection: DbConnection,
    retirement: Retirement,
}

struct Retirement {
    worker: WorkerHandle,
    admission: Option<Admission>,
}

impl Drop for Retirement {
    fn drop(&mut self) {
        self.worker.release_after_jobs(self.admission.take());
    }
}

impl ManagedSqlite {
    pub(super) fn new(
        connection: DbConnection,
        worker: WorkerHandle,
        admission: Admission,
    ) -> Self {
        Self {
            connection,
            retirement: Retirement {
                worker,
                admission: Some(admission),
            },
        }
    }
}

pub struct DatabaseLease {
    connection: Option<Object<SqliteManager>>,
}

impl Deref for DatabaseLease {
    type Target = DbConnection;
    fn deref(&self) -> &Self::Target {
        &self.connection.as_ref().expect("live lease").connection
    }
}

impl DerefMut for DatabaseLease {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.connection.as_mut().expect("live lease").connection
    }
}

impl DatabaseLease {
    pub(super) fn new(mut connection: Object<SqliteManager>, admission: Admission) -> Self {
        // A fresh physical connection already has a clone from setup. A
        // recycled one gets the new permit here, before any further await.
        connection.retirement.admission = Some(admission);
        Self {
            connection: Some(connection),
        }
    }

    #[cfg(test)]
    pub(super) fn worker(&self) -> WorkerHandle {
        self.connection.as_ref().unwrap().retirement.worker.clone()
    }

    fn take_cleanup(&mut self) -> Option<Cleanup> {
        self.connection
            .take()
            .map(|connection| Cleanup(Some(connection)))
    }

    pub(super) async fn finish(mut self) {
        if let Some(cleanup) = self.take_cleanup() {
            cleanup.run().await;
        }
    }
}

impl Drop for DatabaseLease {
    fn drop(&mut self) {
        if let Some(cleanup) = self.take_cleanup()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(cleanup.run());
        }
    }
}

// If no runtime is available or a task is cancelled (even before its first
// poll), Drop removes the object from deadpool instead of recycling it.
struct Cleanup(Option<Object<SqliteManager>>);

impl Cleanup {
    async fn run(mut self) {
        let connection = self.0.as_mut().expect("cleanup owner");
        let barrier = connection.connection.spawn_blocking(|connection| {
            let status = <SqliteConnection as Connection>::TransactionManager::transaction_manager_status_mut(connection);
            if !matches!(status, TransactionManagerStatus::Valid(valid) if valid.transaction_depth().is_none()) {
                return Err(Error::RollbackTransaction);
            }
            observation::sample_requested_sqlite_memory(connection);
            Ok(())
        });
        if barrier.await.is_ok() {
            let admission = connection.retirement.admission.take();
            // Return the slot before allowing another checkout.
            drop(self.0.take());
            drop(admission);
        }
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(connection) = self.0.take() {
            drop(Object::take(connection));
        }
    }
}
