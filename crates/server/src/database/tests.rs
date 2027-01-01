use super::*;
use crate::database::RunQueryDsl;
use diesel::connection::TransactionManager;
use diesel::prelude::*;

impl Database {
    pub(super) async fn test_checkout(&self, timeout: Duration) -> DatabaseLease {
        let progress = Arc::new(StartupCheckoutProgress::new());
        self.checkout(timeout, Some(progress.clone()))
            .await
            .unwrap_or_else(|error| {
                let activity = &self.0.setup_activity;
                panic!(
                    "{}, pool={:?}, setup_started={}, setup_active={}: {error:?}",
                    progress.failure_context(),
                    self.state(),
                    activity.started.load(Ordering::SeqCst),
                    activity.active.load(Ordering::SeqCst),
                )
            })
    }

    // Complete real file/WAL setup before measuring request admission,
    // cancellation or cleanup. Keep the pool's request and SQL deadlines.
    pub(super) async fn prime_test_slot(&self) {
        self.test_checkout(Duration::from_secs(5))
            .await
            .finish()
            .await;
        assert_eq!(self.state().admitted_operations, 0);
        assert_eq!(self.state().idle_connections, 1);
    }
}

fn cold_slot(operation_ms: u64) -> (tempfile::TempDir, Database) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("runtime.sqlite");
    let database = Database::with_timeouts(
        &path.to_string_lossy(),
        1,
        Duration::from_secs(1),
        Duration::from_millis(operation_ms),
        Duration::from_millis(30),
    )
    .unwrap();
    (directory, database)
}

async fn single_slot(operation_ms: u64) -> (tempfile::TempDir, Database) {
    let (directory, database) = cold_slot(operation_ms);
    database.prime_test_slot().await;
    (directory, database)
}

async fn settled(database: &Database) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while {
            let status = database.state();
            status.admitted_operations != 0 || status.connections != status.idle_connections
        } {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .expect("all blocking cleanup must retire");
}

#[tokio::test(flavor = "current_thread")]
async fn query_leases_do_not_survive_external_waits_on_clone_handles() {
    let (_directory, database) = single_slot(500).await;
    let baseline = database.state().checkouts;
    let mut first = database.clone();
    let mut second = database.clone();
    assert_eq!(
        database.state().checkouts,
        baseline,
        "constructing handles performs no checkout"
    );
    let value: i32 = diesel::select(7.into_sql::<diesel::sql_types::Integer>())
        .get_result(&mut first)
        .await
        .unwrap();
    assert_eq!(value, 7);
    // The first handle stays alive across an unrelated asynchronous wait.
    tokio::time::sleep(Duration::from_millis(10)).await;
    let other: i32 = diesel::select(9.into_sql::<diesel::sql_types::Integer>())
        .get_result(&mut second)
        .await
        .unwrap();
    assert_eq!(other, 9);
    settled(&database).await;
    assert_eq!(database.state().checkouts, baseline + 2);
    assert_eq!(database.state().idle_connections, 1);
}

#[tokio::test(flavor = "current_thread")]
async fn completed_runs_return_the_slot_before_exposing_business_results() {
    use diesel::connection::SimpleConnection;

    let (_directory, database) = single_slot(5_000).await;
    database
        .run(|connection| {
            connection.batch_execute(
                "CREATE TEMP TABLE completed_run(value INTEGER); INSERT INTO completed_run VALUES(7)",
            )
        })
        .await
        .unwrap();
    // No yield, wait-for-idle or retry may hide a leftover cleanup lease.
    assert_eq!(database.state().admitted_operations, 0);
    assert_eq!(database.state().idle_connections, 1);
    let result = database
        .run(|_| Err::<(), _>(diesel::result::Error::RollbackTransaction))
        .await;
    assert!(matches!(
        result,
        Err(diesel::result::Error::RollbackTransaction)
    ));
    assert_eq!(database.state().admitted_operations, 0);
    assert_eq!(database.state().idle_connections, 1);
    let value = database
        .run(|connection| {
            diesel::RunQueryDsl::get_result::<i32>(
                diesel::select(diesel::dsl::sql::<diesel::sql_types::Integer>(
                    "(SELECT value FROM completed_run)",
                )),
                connection,
            )
        })
        .await
        .unwrap();
    assert_eq!(value, 7);
    assert_eq!(database.state().admitted_operations, 0);
    assert_eq!(database.state().idle_connections, 1);
}

#[tokio::test(flavor = "current_thread")]
async fn cleanup_retirement_preserves_an_already_committed_business_result() {
    use diesel::connection::SimpleConnection;

    let (directory, database) = single_slot(5_000).await;
    let result = database
        .run(|connection| {
            connection.batch_execute(
                "CREATE TABLE committed_result(value INTEGER); INSERT INTO committed_result VALUES(1)",
            )?;
            <SqliteConnection as Connection>::TransactionManager::begin_transaction(connection)?;
            connection.batch_execute("INSERT INTO committed_result VALUES(2)")?;
            Ok::<_, diesel::result::Error>(42)
        })
        .await
        .unwrap();
    assert_eq!(
        result, 42,
        "cleanup must not invite retrying a committed write"
    );
    settled(&database).await;
    assert_eq!(database.state().connections, 0);
    let mut peer =
        SqliteConnection::establish(directory.path().join("runtime.sqlite").to_str().unwrap())
            .unwrap();
    // A new app checkout must not hide an improperly recycled writer.
    peer.batch_execute("PRAGMA busy_timeout=0; BEGIN IMMEDIATE; ROLLBACK;")
        .unwrap();
    let value = diesel::RunQueryDsl::get_result::<i32>(
        diesel::select(diesel::dsl::sql::<diesel::sql_types::Integer>(
            "(SELECT SUM(value) FROM committed_result)",
        )),
        &mut peer,
    )
    .unwrap();
    assert_eq!(value, 1, "keep autocommit, roll back abandoned transaction");
}

#[tokio::test(flavor = "current_thread")]
async fn cancelled_writer_retains_turn_on_worker_while_readers_use_other_slots() {
    let directory = tempfile::tempdir().unwrap();
    let db = Database::with_timeouts(
        &directory.path().join("writers.sqlite").to_string_lossy(),
        2,
        Duration::from_secs(5),
        Duration::from_secs(5),
        Duration::from_secs(1),
    )
    .unwrap();
    let (started, running) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let owner = db.clone();
    let first = tokio::spawn(async move {
        owner
            .run_write(move |conn| {
                conn.immediate_transaction::<_, Error, _>(|_| {
                    started.send(()).unwrap();
                    blocked.recv_timeout(Duration::from_secs(10)).unwrap();
                    Ok(())
                })
            })
            .await
    });
    running.await.unwrap();
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    let before = db.state().checkouts;
    let next = db.run_write(|_| Ok::<_, Error>(17));
    tokio::pin!(next);
    assert!(futures_util::poll!(&mut next).is_pending());
    assert_eq!(db.state().admitted_operations, 2);
    let value = db
        .run(|conn| {
            diesel::RunQueryDsl::get_result::<i32>(
                diesel::select(7.into_sql::<diesel::sql_types::Integer>()),
                conn,
            )
        })
        .await
        .unwrap();
    assert_eq!(value, 7);
    assert_eq!(db.state().checkouts, before + 1);
    assert!(futures_util::poll!(&mut next).is_pending());
    release.send(()).unwrap();
    assert_eq!(next.await.unwrap(), 17);
    settled(&db).await;
}

#[tokio::test(flavor = "current_thread")]
async fn queued_writes_share_admission_and_deadline_without_leasing_or_leaking() {
    let (_dir, db) = single_slot(5000).await;
    let before = db.state().checkouts;
    let guard = db.0.writer.lock().await;
    {
        let queued = db.run_write(|_| Ok::<_, Error>(1));
        tokio::pin!(queued);
        assert!(futures_util::poll!(&mut queued).is_pending());
        assert_eq!(db.state().admitted_operations, 1);
        let timed = db.checkout_for(Duration::from_millis(20), None, true);
        tokio::pin!(timed);
        assert!(futures_util::poll!(&mut timed).is_pending());
        assert_eq!(db.state().admitted_operations, 2);
        assert!(db.run_write(|_| Ok::<_, Error>(3)).await.is_err());
        let error = timed
            .await
            .err()
            .expect("second writer must time out before checkout");
        let failure = AppError::observed(&error);
        assert_eq!(failure.status_code(), 503);
        assert_eq!(telemetry::database_cause(&failure), "writer_queue_timeout");
        assert_eq!(db.state().admitted_operations, 1);
    }
    assert_eq!(db.state().admitted_operations, 0);
    assert_eq!(db.state().checkouts, before);
    drop(guard);
    assert_eq!(db.run_write(|_| Ok::<_, Error>(4)).await.unwrap(), 4);
    settled(&db).await;
}

#[tokio::test(flavor = "current_thread")]
async fn cancelled_blocking_sql_keeps_admission_until_the_worker_really_finishes() {
    let (_directory, database) = single_slot(5_000).await;
    let initial_checkouts = database.state().checkouts;
    let (started, running) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let (finished, completion) = oneshot::channel();
    let provider = database.clone();
    let operation = tokio::spawn(async move {
        provider
            .run(move |_| {
                let _ = started.send(());
                blocked.recv_timeout(Duration::from_secs(10)).unwrap();
                let _ = finished.send(());
                Ok::<_, diesel::result::Error>(())
            })
            .await
    });
    if let Err(error) = tokio::time::timeout(Duration::from_secs(3), running)
        .await
        .unwrap()
    {
        panic!(
            "callback did not start: {error}; operation result: {:?}",
            operation.await
        );
    }
    operation.abort();
    assert!(operation.await.unwrap_err().is_cancelled());
    assert_eq!(
        database.state().admitted_operations,
        1,
        "cancelled caller cannot release running work"
    );
    // This yield must progress while the synchronous callback is gated.
    tokio::task::yield_now().await;
    let mut next = database.clone();
    assert!(
        tokio::time::timeout(
            Duration::from_millis(40),
            diesel::select(1.into_sql::<diesel::sql_types::Integer>()).get_result::<i32>(&mut next)
        )
        .await
        .is_err(),
        "the busy slot cannot be borrowed before cleanup"
    );
    assert_eq!(database.state().checkouts, initial_checkouts + 1);
    assert_eq!(database.state().admitted_operations, 2);
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), completion)
        .await
        .unwrap()
        .unwrap();
    settled(&database).await;
    let value: i32 = diesel::select(1.into_sql::<diesel::sql_types::Integer>())
        .get_result(&mut next)
        .await
        .unwrap();
    assert_eq!(value, 1);
    settled(&database).await;
}

#[tokio::test(flavor = "current_thread")]
async fn operation_deadline_retains_capacity_even_when_cleanup_also_times_out() {
    // The channel keeps the worker blocked for both deadlines. Leave enough
    // time for the independent replacement connection to open on a busy host.
    let (_directory, database) = single_slot(250).await;
    let (started, running) = oneshot::channel();
    let (release, blocked) = std::sync::mpsc::channel();
    let (finished, completion) = oneshot::channel();
    let provider = database.clone();
    let operation = tokio::spawn(async move {
        provider
            .run(move |_| {
                let _ = started.send(());
                blocked.recv_timeout(Duration::from_secs(10)).unwrap();
                let _ = finished.send(());
                Ok::<_, diesel::result::Error>(())
            })
            .await
    });
    if let Err(error) = tokio::time::timeout(Duration::from_secs(3), running)
        .await
        .unwrap()
    {
        panic!(
            "deadline probe did not start: {error}; operation result: {:?}",
            operation.await
        );
    }
    assert!(operation.await.unwrap().is_err());
    // Observe cleanup discarding its slot after its own deadline rather
    // than assuming both deadlines elapsed within a fixed wall-clock sleep.
    tokio::time::timeout(Duration::from_secs(3), async {
        while database.state().connections != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        database.state().admitted_operations,
        1,
        "discarding a timed-out pool slot must not free its running work's admission"
    );
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), completion)
        .await
        .unwrap()
        .unwrap();
    settled(&database).await;
    let mut next = database.clone();
    assert_eq!(
        diesel::select(1.into_sql::<diesel::sql_types::Integer>())
            .get_result::<i32>(&mut next)
            .await
            .unwrap(),
        1
    );
    settled(&database).await;
}

#[tokio::test(flavor = "current_thread")]
async fn cancelled_transaction_is_discarded_and_rolls_back() {
    use diesel::connection::SimpleConnection;

    let (directory, database) = single_slot(500).await;
    // A longer checkout does not extend the worker's 500 ms SQL deadline.
    // Prepare the fixture outside that worker, then observe the writer lock
    // from this independent connection before another checkout can mask it.
    let mut peer =
        SqliteConnection::establish(directory.path().join("runtime.sqlite").to_str().unwrap())
            .unwrap();
    peer.batch_execute("PRAGMA busy_timeout=0; CREATE TABLE entries(value INTEGER NOT NULL);")
        .unwrap();
    let mut provider = database.clone();
    let (inserted, observed) = oneshot::channel();
    let mut transaction = Box::pin(async {
        let mut lease = provider.lease().await?;
        diesel_async::AsyncConnection::transaction(&mut *lease, async move |connection| {
            diesel::sql_query("INSERT INTO entries(value) VALUES (7)")
                .execute(connection)
                .await?;
            let _ = inserted.send(());
            std::future::pending::<diesel::QueryResult<()>>().await
        })
        .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        tokio::select! {
            result = &mut transaction => panic!("transaction ended before cancellation: {result:?}"),
            result = observed => result.unwrap(),
        }
    }).await.unwrap();
    drop(transaction);
    settled(&database).await;
    peer.batch_execute("BEGIN IMMEDIATE; ROLLBACK;").unwrap();
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        total: i64,
    }
    let count: Count = diesel::sql_query("SELECT COUNT(*) AS total FROM entries")
        .get_result(&mut provider)
        .await
        .unwrap();
    assert_eq!(
        count.total, 0,
        "an abandoned transaction must not be committed/recycled"
    );
    settled(&database).await;
}

#[tokio::test(flavor = "current_thread")]
async fn admission_is_bounded_and_checkout_expires() {
    let (_directory, database) = single_slot(500).await;
    let mut provider = database.clone();
    let lease = provider.lease().await.unwrap();
    let mut waiter = database.clone();
    let waiting = tokio::spawn(async move { waiter.lease().await.map(|_| ()) });
    tokio::time::timeout(Duration::from_secs(1), async {
        while database.state().admitted_operations != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut excess = database.clone();
    let error = excess
        .lease()
        .await
        .err()
        .expect("a third operation is rejected immediately");
    assert!(error.to_string().contains("admission capacity"));
    let error = waiting.await.unwrap().unwrap_err();
    assert_eq!(
        telemetry::database_cause(&AppError::observed(&error)),
        "checkout_timeout"
    );
    drop(lease);
    settled(&database).await;
    assert_eq!(database.state().idle_connections, 1);
}

#[tokio::test(flavor = "current_thread")]
async fn cancelled_cold_checkouts_keep_setup_workers_and_admission_bounded() {
    use diesel::connection::SimpleConnection;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("locked-setup.sqlite");
    let url = path.to_string_lossy();
    let mut lock = SqliteConnection::establish(&url).unwrap();
    lock.batch_execute(
        "PRAGMA journal_mode=DELETE; CREATE TABLE entries(value INTEGER); BEGIN EXCLUSIVE;",
    )
    .unwrap();
    let database = Database::with_timeouts(
        &url,
        1,
        Duration::from_millis(200),
        Duration::from_secs(5),
        Duration::from_secs(10),
    )
    .unwrap();

    let mut first = database.clone();
    let timed_out = tokio::spawn(async move { first.lease().await.map(|_| ()) });
    // Observe the real blocking setup rather than assuming it started within
    // a short Windows scheduling window. The exclusive lock blocks its WAL PRAGMA.
    tokio::time::timeout(Duration::from_secs(3), async {
        while database.0.setup_activity.started.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("SQLite setup must start");
    let error = timed_out.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("checkout timed out"));
    assert_eq!(database.state().admitted_operations, 1);
    assert_eq!(database.0.setup_activity.active.load(Ordering::SeqCst), 1);

    let mut second = database.clone();
    let cancelled = tokio::spawn(async move { second.lease().await.map(|_| ()) });
    tokio::time::timeout(Duration::from_secs(3), async {
        while database.0.pool.status().waiting != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("both checkout owners must reach the single-slot pool");
    cancelled.abort();
    assert!(cancelled.await.unwrap_err().is_cancelled());

    for _ in 0..16 {
        let mut excess = database.clone();
        let error = excess
            .lease()
            .await
            .err()
            .expect("cancelled and timed-out setup still consume admission");
        assert!(error.to_string().contains("admission capacity"));
        assert_eq!(database.state().admitted_operations, 2);
    }
    assert_eq!(database.0.setup_activity.started.load(Ordering::SeqCst), 1);
    assert_eq!(database.0.setup_activity.peak.load(Ordering::SeqCst), 1);
    assert_eq!(database.state().connections, 0);
    assert_eq!(database.state().checkouts, 0);

    lock.batch_execute("ROLLBACK").unwrap();
    settled(&database).await;
    assert_eq!(database.0.setup_activity.active.load(Ordering::SeqCst), 0);
    assert_eq!(database.0.setup_activity.started.load(Ordering::SeqCst), 1);
    assert_eq!(database.state().checkouts, 2);
    assert_eq!(database.state().connections, 1);
    assert_eq!(database.state().idle_connections, 1);
    let mut recovered = database.clone();
    assert_eq!(
        diesel::select(42.into_sql::<diesel::sql_types::Integer>())
            .get_result::<i32>(&mut recovered)
            .await
            .unwrap(),
        42,
        "a late setup and cancelled waiter must both retire cleanly"
    );
    settled(&database).await;
}

#[tokio::test(flavor = "current_thread")]
async fn startup_exposes_sqlite_setup_failure_and_reuses_the_migration_connection() {
    use diesel::connection::SimpleConnection;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("startup.sqlite");
    let url = path.to_string_lossy();
    let mut lock = SqliteConnection::establish(&url).unwrap();
    lock.batch_execute(
        "PRAGMA journal_mode=DELETE; CREATE TABLE existing(value INTEGER); BEGIN EXCLUSIVE;",
    )
    .unwrap();

    // This lock outlasts the short request checkout deadline. Startup
    // must expose the SQLite setup failure before attempting migrations.
    let database = Database::with_timeouts(
        &url,
        1,
        Duration::from_millis(25),
        Duration::from_secs(5),
        Duration::from_millis(250),
    )
    .unwrap();
    let error = database
        .run_startup_migrations(|_| panic!("migrations ran without a ready connection"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("SQLite WAL setup"), "{error:#}");
    assert!(format!("{error:#}").contains("database is locked"));
    assert_eq!(database.state().checkouts, 0);

    lock.batch_execute("ROLLBACK").unwrap();
    drop(lock);
    database
        .run_startup_migrations(|connection| {
            connection.batch_execute(
                "CREATE TEMP TABLE startup_probe(value INTEGER); \
                 INSERT INTO startup_probe VALUES (42);",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    settled(&database).await;
    assert_eq!(database.state().checkouts, 1);

    #[derive(diesel::QueryableByName)]
    struct Probe {
        #[diesel(sql_type = diesel::sql_types::Integer)]
        value: i32,
    }
    let mut provider = database.clone();
    let probe: Probe = diesel::sql_query("SELECT value FROM startup_probe")
        .get_result(&mut provider)
        .await
        .unwrap();
    assert_eq!(probe.value, 42);
    assert_eq!(database.0.setup_activity.started.load(Ordering::SeqCst), 2);
    settled(&database).await;
}

/// One new file and pool per measurement. Run the same binary at idle and
/// during compilation so that Cargo's build lock cannot serialize the samples.
#[tokio::test(flavor = "current_thread")]
#[ignore = "cold file timing and forced WAL contention; run with --ignored --nocapture"]
async fn profile_cold_sqlite_checkout() {
    use diesel::connection::SimpleConnection;
    use serde_json::json;

    let mut failures = Vec::new();
    for (sample, seconds) in (0..20).flat_map(|i| [(i, 3), (i, 15)]).chain([(20, 3)]) {
        let control = sample == 20;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cold.sqlite");
        let url = path.to_string_lossy();
        let lock = control.then(|| {
            let mut connection = SqliteConnection::establish(&url).unwrap();
            connection
                .batch_execute("PRAGMA journal_mode=DELETE; CREATE TABLE t(x); BEGIN EXCLUSIVE;")
                .unwrap();
            connection
        });
        let deadline = Duration::from_secs(seconds);
        let db = Database::with_timeouts(
            &url,
            1,
            deadline,
            Duration::from_secs(15),
            if control {
                Duration::from_secs(10)
            } else {
                Duration::from_secs(3)
            },
        )
        .unwrap();
        let unix_us = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_micros()
        };
        let before_us = unix_us();
        let progress = Arc::new(StartupCheckoutProgress::new());
        let result = db.checkout(deadline, Some(progress.clone())).await;
        let activity = &db.0.setup_activity;
        let active = activity.active.load(Ordering::SeqCst);
        let stages = {
            let timeline = progress.0.lock().unwrap();
            let end = Instant::now();
            timeline
                .iter()
                .enumerate()
                .map(|(i, &(stage, start))| {
                    let until = timeline.get(i + 1).map_or(end, |&(_, t)| t);
                    (stage, until.duration_since(start).as_micros())
                })
                .collect::<Vec<_>>()
        };
        let after_us = unix_us();
        #[cfg(windows)]
        let worker_tid = activity.native_tid.load(Ordering::SeqCst);
        #[cfg(not(windows))]
        let worker_tid = 0;
        let slowest = stages.iter().max_by_key(|s| s.1).unwrap().0;
        let error = result.as_ref().err().map(ToString::to_string);
        let record = json!({
            "sample":sample, "deadline_s":seconds, "exclusive_lock":control,
            "pid":std::process::id(), "worker_tid":worker_tid,
            "before_us":before_us, "after_us":after_us,
            "stages_us":stages, "elapsed_us":stages.iter().map(|s|s.1).sum::<u128>(),
            "longest":slowest, "started":activity.started.load(Ordering::SeqCst),
            "active":active, "peak":activity.peak.load(Ordering::SeqCst),
            "admitted":db.state().admitted_operations, "error":error
        });
        println!("sqlite_checkout {record}");
        drop(lock);
        if let Ok(lease) = result {
            lease.finish().await;
        }
        settled(&db).await;
        let passed = if control {
            error.is_some_and(|e| e.contains("checkout timed out"))
                && slowest == "SQLite WAL setup"
                && stages.last().unwrap().0 == slowest
                && active == 1
        } else {
            error.is_none() && active == 0 && stages.last().unwrap().0 == "pool checkout completion"
        };
        if !passed || record["peak"] != 1 || record["started"] != 1 {
            failures.push(record);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn checkout_diagnostics_keep_the_slowest_stage_after_worker_completion() {
    let now = Instant::now();
    let progress = StartupCheckoutProgress(Mutex::new(vec![
        ("pool acquisition", now - Duration::from_secs(4)),
        ("SQLite WAL setup", now - Duration::from_secs(3)),
        ("pool checkout completion", now),
    ]));
    let context = progress.failure_context();
    assert!(
        context.contains("during pool checkout completion"),
        "{context}"
    );
    assert!(
        context.contains("longest: SQLite WAL setup 3000 ms"),
        "{context}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn startup_distinguishes_migration_errors_from_connection_errors() {
    use diesel::connection::SimpleConnection;

    let (_directory, database) = cold_slot(5_000);
    let error = database
        .run_startup_migrations(|connection| {
            connection.batch_execute("INSERT INTO absent_table VALUES (1);")?;
            Ok(())
        })
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Startup database migrations failed");
    assert!(format!("{error:#}").contains("no such table: absent_table"));
    assert_eq!(database.state().checkouts, 1);
    settled(&database).await;
}

#[tokio::test(flavor = "current_thread")]
async fn connections_use_wal_and_busy_timeout() {
    let (_directory, database) = single_slot(500).await;
    let mut provider = database.clone();
    #[derive(diesel::QueryableByName)]
    struct JournalMode {
        #[diesel(sql_type = diesel::sql_types::Text)]
        journal_mode: String,
    }
    let enabled: JournalMode = diesel::sql_query("PRAGMA journal_mode")
        .get_result(&mut provider)
        .await
        .unwrap();
    assert_eq!(enabled.journal_mode, "wal");
    #[derive(diesel::QueryableByName)]
    struct BusyTimeout {
        #[diesel(sql_type = diesel::sql_types::Integer)]
        timeout: i32,
    }
    let timeout: BusyTimeout = diesel::sql_query("PRAGMA busy_timeout")
        .get_result(&mut provider)
        .await
        .unwrap();
    assert_eq!(timeout.timeout, 30);
    settled(&database).await;
}
