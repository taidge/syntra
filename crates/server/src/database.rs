//! Short query leases with per-connection SQLite workers and bounded admission.
//!
//! Cloning a Database never checks out a connection. Only a SQL future
//! or an explicit transaction acquires one. No raw pool escapes this module.
use crate::{
    config::DatabaseConfig,
    error::AppError,
    middleware::request_observability::{current_database_observation, observe_database_operation},
};
use anyhow::Context;
use deadpool::managed::Pool;
use diesel::{
    Connection, SqliteConnection,
    result::{Error, QueryResult},
};
use diesel_async::{
    pooled_connection::{PoolError as ManagerError, PoolableConnection, RecyclingMethod},
    sync_connection_wrapper::SyncConnectionWrapper,
};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
#[cfg(test)]
use tokio::sync::oneshot;

pub mod diagnostics;
mod lease;
mod memory;
pub mod models;
mod observation;
mod query;
pub use query::{ConnectionSource, RunQueryDsl};
mod runtime;
pub mod schema;
mod search_excerpt;
pub(crate) mod telemetry;
mod worker;

pub use lease::DatabaseLease;
use lease::{Admission, ManagedSqlite};
pub use runtime::SqliteRuntime;
use telemetry::{DatabaseTelemetry, GcObservation, GcWorkerObservation};
use worker::WorkerHandle;

pub type DbConnection = SyncConnectionWrapper<SqliteConnection, SqliteRuntime>;

#[cfg(windows)]
pub(crate) fn current_thread_id() -> u32 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    // SAFETY: No input, handles or caller-owned storage. The ID is
    // correlated only within the recorded operation interval.
    unsafe { GetCurrentThreadId() }
}

pub fn document_type(value: &str) -> Result<syntra_core::types::DocumentType, AppError> {
    value.parse().map_err(|error| {
        AppError::database(error).with_database_context("Invalid stored document type")
    })
}

fn failure(message: impl Into<String>) -> Error {
    Error::QueryBuilderError(Box::new(std::io::Error::other(message.into())))
}

struct Inner {
    pool: Pool<SqliteManager>,
    admission: Arc<Semaphore>,
    writer: Arc<tokio::sync::Mutex<()>>,
    checkout_timeout: Duration,
    operation_timeout: Duration,
    admission_limit: usize,
    checkouts: AtomicU64,
    telemetry: Arc<DatabaseTelemetry>,
    #[cfg(test)]
    setup_activity: Arc<SetupActivity>,
}

// Only startup and diagnostic checkouts collect a timeline. A completion
// notification can arrive just after the deadline, hiding a long WAL wait.
struct StartupCheckoutProgress(Mutex<Vec<(&'static str, Instant)>>);

impl StartupCheckoutProgress {
    fn new() -> Self {
        Self(Mutex::new(vec![("pool acquisition", Instant::now())]))
    }

    fn advance(&self, stage: &'static str) {
        let (previous, elapsed) = {
            let mut stages = self.0.lock().unwrap();
            let now = Instant::now();
            let &(previous, start) = stages.last().unwrap();
            stages.push((stage, now));
            (previous, now.duration_since(start))
        };
        tracing::debug!(
            stage = previous,
            elapsed_ms = elapsed.as_millis() as u64,
            "Startup database connection stage completed"
        );
    }

    fn failure_context(&self) -> String {
        let stages = self.0.lock().unwrap();
        let now = Instant::now();
        let &(stage, start) = stages.last().unwrap();
        let (slowest, duration) = stages
            .iter()
            .enumerate()
            .map(|(i, &(name, since))| {
                let end = stages.get(i + 1).map_or(now, |&(_, time)| time);
                (name, end.duration_since(since))
            })
            .max_by_key(|&(_, elapsed)| elapsed)
            .unwrap();
        format!(
            "Startup database checkout failed during {stage} ({} ms in stage, {} ms total, longest: {slowest} {} ms)",
            now.duration_since(start).as_millis(),
            now.duration_since(stages[0].1).as_millis(),
            duration.as_millis(),
        )
    }
}

tokio::task_local! {
    static STARTUP_CHECKOUT_PROGRESS: Arc<StartupCheckoutProgress>;
    static CHECKOUT_ADMISSION: Admission;
}

#[cfg(test)]
#[derive(Default)]
struct SetupActivity {
    #[cfg(windows)]
    native_tid: std::sync::atomic::AtomicU32,
    started: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
}

#[cfg(test)]
struct SetupWorker(Arc<SetupActivity>);

#[cfg(test)]
impl Drop for SetupWorker {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Cloneable query provider. It contains no checked-out connection.
#[derive(Clone)]
pub struct Database(Arc<Inner>);

#[derive(Debug, Clone, Copy)]
pub struct DatabaseStatus {
    pub connections: u32,
    pub idle_connections: u32,
    pub admitted_operations: usize,
    pub checkouts: u64,
}

struct SqliteManager {
    url: String,
    busy_setting: String,
    operation_timeout: Duration,
    telemetry: Arc<DatabaseTelemetry>,
    #[cfg(test)]
    setup_activity: Arc<SetupActivity>,
}
impl deadpool::managed::Manager for SqliteManager {
    type Type = ManagedSqlite;
    type Error = ManagerError;

    async fn create(&self) -> Result<ManagedSqlite, Self::Error> {
        let worker = WorkerHandle::start().map_err(|error| {
            ManagerError::ConnectionError(diesel::ConnectionError::BadConnection(error.to_string()))
        })?;
        let runtime = SqliteRuntime::with_worker(self.operation_timeout, worker.clone());
        let admission = CHECKOUT_ADMISSION.try_with(Arc::clone).map_err(|_| {
            ManagerError::ConnectionError(diesel::ConnectionError::BadConnection(
                "Missing database admission owner".into(),
            ))
        })?;
        let progress = STARTUP_CHECKOUT_PROGRESS.try_with(Arc::clone).ok();
        let url = self.url.clone();
        let busy_setting = self.busy_setting.clone();
        let telemetry = self.telemetry.clone();
        let connection_worker = worker.clone();
        #[cfg(test)]
        let setup_activity = self.setup_activity.clone();
        if let Some(progress) = &progress {
            progress.advance("blocking worker queue");
        }
        let prepared = worker.prepare(move || {
            use diesel::connection::SimpleConnection;
            #[cfg(test)]
            let _activity = {
                #[cfg(windows)]
                setup_activity
                    .native_tid
                    .store(current_thread_id(), Ordering::SeqCst);
                let active = setup_activity.active.fetch_add(1, Ordering::SeqCst) + 1;
                setup_activity.peak.fetch_max(active, Ordering::SeqCst);
                setup_activity.started.fetch_add(1, Ordering::SeqCst);
                SetupWorker(setup_activity)
            };
            let advance = |stage| {
                if let Some(progress) = &progress {
                    progress.advance(stage);
                }
            };
            advance("SQLite open");
            let mut connection = SqliteConnection::establish(&url)?;
            for (stage, sql) in [
                ("SQLite busy timeout", busy_setting.as_str()),
                ("SQLite WAL setup", "PRAGMA journal_mode=WAL;"),
                ("SQLite synchronous setup", "PRAGMA synchronous=NORMAL;"),
            ] {
                advance(stage);
                connection
                    .batch_execute(sql)
                    .map_err(|error| diesel::ConnectionError::BadConnection(error.to_string()))?;
            }
            search_excerpt::register(&mut connection)
                .map_err(diesel::ConnectionError::CouldntSetupConfiguration)?;
            advance("pool checkout completion");
            observation::install(&mut connection, telemetry);
            Ok::<_, diesel::ConnectionError>(ManagedSqlite::new(
                SyncConnectionWrapper::with_runtime(connection, runtime),
                connection_worker,
                admission,
            ))
        });
        prepared
            .run()
            .await
            .map_err(|error| {
                ManagerError::ConnectionError(diesel::ConnectionError::BadConnection(
                    error.to_string(),
                ))
            })?
            .map_err(ManagerError::ConnectionError)
    }

    async fn recycle(
        &self,
        connection: &mut ManagedSqlite,
        _: &deadpool::managed::Metrics,
    ) -> deadpool::managed::RecycleResult<Self::Error> {
        let connection = &mut connection.connection;
        if std::thread::panicking() || connection.is_broken() {
            return Err(deadpool::managed::RecycleError::Message(
                "Broken connection".into(),
            ));
        }
        connection
            .ping(&RecyclingMethod::Fast)
            .await
            .map_err(ManagerError::QueryError)?;
        Ok(())
    }
}

impl Database {
    #[cfg(test)]
    pub(crate) fn test_pool(path: &std::path::Path, max_connections: u32) -> Self {
        Self::with_timeouts(
            path.to_str().unwrap(),
            max_connections,
            Duration::from_secs(3),
            Duration::from_secs(15),
            Duration::from_secs(3),
        )
        .unwrap()
    }

    pub fn connect(config: &DatabaseConfig) -> QueryResult<Self> {
        let path = crate::services::database_backup::sqlite_url_to_path(&config.url)
            .map_err(|error| failure(error.to_string()))?;
        Self::with_timeouts(
            &path.to_string_lossy(),
            config.max_connections,
            Duration::from_millis(config.checkout_timeout_ms),
            Duration::from_millis(config.operation_timeout_ms),
            Duration::from_millis(config.busy_timeout_ms),
        )
    }

    pub fn with_timeouts(
        url: &str,
        max_connections: u32,
        checkout_timeout: Duration,
        operation_timeout: Duration,
        busy_timeout: Duration,
    ) -> QueryResult<Self> {
        if max_connections == 0
            || checkout_timeout.is_zero()
            || operation_timeout.is_zero()
            || busy_timeout.is_zero()
        {
            return Err(failure(
                "database connection count and timeouts must be positive",
            ));
        }
        let capacity = usize::try_from(max_connections)
            .map_err(|_| failure("database connection count too large"))?;
        let admitted = capacity
            .checked_mul(2)
            .filter(|size| *size <= Semaphore::MAX_PERMITS)
            .ok_or_else(|| failure("database admission capacity too large"))?;
        let busy_ms = busy_timeout.as_millis().min(i32::MAX as u128);
        let busy_setting = format!("PRAGMA busy_timeout={busy_ms};");
        let telemetry = DatabaseTelemetry::new(capacity);
        #[cfg(test)]
        let setup_activity = Arc::new(SetupActivity::default());
        let manager = SqliteManager {
            url: url.to_owned(),
            busy_setting,
            operation_timeout,
            telemetry: telemetry.clone(),
            #[cfg(test)]
            setup_activity: setup_activity.clone(),
        };
        let pool = Pool::builder(manager)
            .max_size(capacity)
            .runtime(deadpool::Runtime::Tokio1)
            .build()
            .map_err(|error| failure(error.to_string()))?;
        Ok(Self(Arc::new(Inner {
            pool,
            admission: Arc::new(Semaphore::new(admitted)),
            writer: Arc::new(tokio::sync::Mutex::new(())),
            checkout_timeout,
            operation_timeout,
            admission_limit: admitted,
            checkouts: AtomicU64::new(0),
            telemetry,
            #[cfg(test)]
            setup_activity,
        })))
    }

    pub fn state(&self) -> DatabaseStatus {
        let status = self.0.pool.status();
        DatabaseStatus {
            connections: status.size as u32,
            idle_connections: status.available as u32,
            admitted_operations: self.0.admission_limit - self.0.admission.available_permits(),
            checkouts: self.0.checkouts.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn observe_gc(&self) -> (GcWorkerObservation, GcObservation) {
        self.0.telemetry.start_gc()
    }

    #[cfg(test)]
    pub(crate) fn telemetry(&self) -> Arc<DatabaseTelemetry> {
        self.0.telemetry.clone()
    }

    /// Run legacy pure synchronous SQL helpers on the adapter's blocking worker.
    /// This closure cannot borrow its connection across an HTTP/storage await.
    pub async fn run<R, E, F>(&self, callback: F) -> Result<R, E>
    where
        F: FnOnce(&mut SqliteConnection) -> Result<R, E> + Send + 'static,
        R: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        self.run_callback(false, callback).await
    }

    /// Queue short writes to this pool before leasing a worker. SQLite still
    /// enforces transaction isolation against other connections and processes.
    pub(crate) async fn run_write<R, E, F>(&self, callback: F) -> Result<R, E>
    where
        F: FnOnce(&mut SqliteConnection) -> Result<R, E> + Send + 'static,
        R: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        self.run_callback(true, callback).await
    }

    async fn run_callback<R, E, F>(&self, write: bool, callback: F) -> Result<R, E>
    where
        F: FnOnce(&mut SqliteConnection) -> Result<R, E> + Send + 'static,
        R: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        let (mut connection, writer) = self.observed_checkout(write).await.map_err(E::from)?;
        let result = observe_database_operation(|| {
            connection.spawn_blocking(move |connection| {
                // The SQL job can outlive its caller's timeout or cancellation.
                let _writer = writer;
                Ok(callback(connection))
            })
        })
        .await;
        match result {
            Ok(result) => {
                // The callback has finished. Do not accumulate its cleanup as
                // hidden admission pressure across sequential short queries.
                // Cleanup failure retires the slot without changing a possibly
                // committed business result into a retryable error.
                connection.finish().await;
                result
            }
            // An overdue/running callback retains the existing Drop fallback;
            // never extend an operation deadline by awaiting a second barrier.
            Err(error) => Err(E::from(error)),
        }
    }

    /// Open the first pooled connection and run migrations before starting
    /// traffic. The short request lease deadline also covers queueing, so it
    /// can mask the SQLite busy timeout during cold connection setup.
    pub async fn run_startup_migrations<F>(&self, callback: F) -> anyhow::Result<()>
    where
        F: FnOnce(&mut SqliteConnection) -> anyhow::Result<()> + Send + 'static,
    {
        let progress = Arc::new(StartupCheckoutProgress::new());
        let timeout = self.0.checkout_timeout.max(self.0.operation_timeout);
        let started_at = Instant::now();
        let mut connection = self
            .checkout(timeout, Some(progress.clone()))
            .await
            .with_context(|| progress.failure_context())?;
        tracing::info!(
            elapsed_ms = started_at.elapsed().as_millis() as u64,
            "Startup database connection ready"
        );
        connection
            .spawn_blocking(move |connection| Ok(callback(connection)))
            .await
            .context("Startup database migration worker failed")?
            .context("Startup database migrations failed")
    }

    async fn checkout(
        &self,
        timeout: Duration,
        startup: Option<Arc<StartupCheckoutProgress>>,
    ) -> QueryResult<DatabaseLease> {
        self.checkout_for(timeout, startup, false)
            .await
            .map(|(lease, _)| lease)
    }

    async fn checkout_for(
        &self,
        timeout: Duration,
        startup: Option<Arc<StartupCheckoutProgress>>,
        write: bool,
    ) -> QueryResult<(DatabaseLease, Option<tokio::sync::OwnedMutexGuard<()>>)> {
        self.0.telemetry.ensure_monitor();
        let permit = self.0.admission.clone().try_acquire_owned().map_err(|_| {
            Error::QueryBuilderError(Box::new(diagnostics::DatabaseCause::Capacity))
        })?;
        let admission = Arc::new(permit);
        // Waiting writers count against bounded admission but hold no connection.
        // Share one deadline with checkout and cancel queued work on drop.
        let deadline = tokio::time::Instant::now() + timeout;
        let timed_out =
            |cause: diagnostics::DatabaseCause| Error::QueryBuilderError(Box::new(cause));
        let writer = if write {
            let start = Instant::now();
            let result =
                tokio::time::timeout_at(deadline, self.0.writer.clone().lock_owned()).await;
            if let Some(observation) = current_database_observation() {
                observation.record_writer_wait(
                    start,
                    start.elapsed().as_micros() as u64,
                    result.is_ok(),
                );
            }
            Some(result.map_err(|_| timed_out(diagnostics::DatabaseCause::WriterTimeout))?)
        } else {
            None
        };
        let inner = self.0.clone();
        // Cancellation only detaches this owner. In particular, an in-progress
        // SQLite setup must retain both deadpool's slot and our admission until
        // its blocking worker finishes. A late lease follows the usual cleanup.
        let checkout = tokio::spawn(async move {
            let acquisition = CHECKOUT_ADMISSION.scope(admission.clone(), inner.pool.get());
            let connection = match startup {
                Some(progress) => STARTUP_CHECKOUT_PROGRESS.scope(progress, acquisition).await,
                None => acquisition.await,
            }
            .map_err(|error| Error::QueryBuilderError(Box::new(error)))?;
            inner.checkouts.fetch_add(1, Ordering::Relaxed);
            Ok::<_, Error>(DatabaseLease::new(connection, admission))
        });
        let lease = tokio::time::timeout_at(deadline, checkout)
            .await
            .map_err(|_| timed_out(diagnostics::DatabaseCause::CheckoutTimeout))?
            .map_err(|error| failure(format!("database checkout task failed: {error}")))??;
        Ok((lease, writer))
    }

    async fn observed_checkout(
        &self,
        write: bool,
    ) -> QueryResult<(DatabaseLease, Option<tokio::sync::OwnedMutexGuard<()>>)> {
        let checkout = self.checkout_for(self.0.checkout_timeout, None, write);
        let Some(observation) = current_database_observation() else {
            return checkout.await;
        };
        let started = Instant::now();
        observation
            .checkout_attempts
            .fetch_add(1, Ordering::Relaxed);
        let result = checkout.await;
        observation
            .checkout_wait_us
            .fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        match &result {
            Ok(_) => {
                observation
                    .checkouts_acquired
                    .fetch_add(1, Ordering::Relaxed);
            }
            Err(error) => {
                observation.record_pressure(&AppError::observed(error));
            }
        }
        result
    }
}

impl ConnectionSource for Database {
    type Lease<'a> = DatabaseLease;

    async fn lease(&mut self) -> QueryResult<Self::Lease<'_>> {
        self.observed_checkout(false).await.map(|(lease, _)| lease)
    }
}

#[cfg(test)]
mod tests;

// Bounded diagnostic of physical SQLite connection thread migration.
#[cfg(test)]
mod thread_migration_probe;

// Regression for cancellation of an unpolled database cleanup owner.
#[cfg(test)]
mod cleanup_owner_cancellation_regression;
// Real SQLite and worker lifecycle regressions.
#[cfg(test)]
mod query_worker_regressions;
