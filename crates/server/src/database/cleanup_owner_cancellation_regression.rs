use super::*;
use diesel::RunQueryDsl;
use diesel::connection::SimpleConnection;
use diesel::connection::{TransactionManager, TransactionManagerStatus};

#[derive(diesel::QueryableByName)]
struct Count {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
}

#[test]
fn shutdown_before_cleanup_owner_is_polled_retires_the_sqlite_writer() {
    retained_writer_is_disposed(false);
}

#[test]
fn dropping_a_lease_without_entering_runtime_retires_the_sqlite_writer() {
    retained_writer_is_disposed(true);
}

fn retained_writer_is_disposed(without_runtime: bool) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cleanup-owner.sqlite");
    let url = path.to_str().unwrap().to_owned();
    let database = Database::with_timeouts(
        &url,
        1,
        Duration::from_secs(3),
        Duration::from_secs(15),
        Duration::from_secs(3),
    )
    .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let lease = runtime.block_on(async {
        database
            .run_startup_migrations(|connection| {
                connection.batch_execute(
                    "CREATE TABLE cleanup_owner_probe(value INTEGER NOT NULL);",
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let mut lease = database
            .checkout(Duration::from_secs(3), None)
            .await
            .unwrap();
        lease
            .spawn_blocking(|connection| {
                // Use Diesel's managed transaction, not raw BEGIN with an
                // invisible transaction-manager depth. INSERT obtains a
                // real SQLite writer lock before this worker returns.
                <SqliteConnection as Connection>::TransactionManager::begin_transaction(
                    connection,
                )?;
                diesel::sql_query("INSERT INTO cleanup_owner_probe(value) VALUES(42)")
                    .execute(connection)?;
                let status = <SqliteConnection as Connection>::TransactionManager::transaction_manager_status_mut(connection);
                assert!(matches!(status, TransactionManagerStatus::Valid(valid) if valid.transaction_depth().is_some()));
                Ok(())
            })
            .await
            .unwrap();
        lease
    });

    let mut peer = SqliteConnection::establish(&url).unwrap();
    peer.batch_execute("PRAGMA busy_timeout=0;").unwrap();
    let before = peer
        .batch_execute("BEGIN IMMEDIATE; ROLLBACK;")
        .expect_err("positive control: retained lease must hold the SQLite writer");
    assert!(before.to_string().contains("locked"), "{before}");

    // Entering is not driving a current-thread runtime. drop(lease) queues
    // its real cleanup worker/owner, but neither new async task can run in
    // this scope or after it: there is no subsequent block_on/yield/sleep.
    if without_runtime {
        // No Tokio context: cleanup creation must dispose without spawning.
        drop(lease);
        assert_eq!(database.state().idle_connections, 0);
    } else {
        let _entered = runtime.enter();
        drop(lease);
        assert_eq!(database.state().idle_connections, 0);
    }
    // Current-thread shutdown cancels and drops queued async futures. The
    // pool remains strongly owned by `database`, so default Object::drop
    // would put the unchecked writer into idle instead of closing it.
    drop(runtime);

    // No new application checkout occurs: recycle-on-next-borrow cannot
    // hide a lingering idle writer. This must work without waiting for a
    // later request or a timer, and must not commit the abandoned write.
    peer.batch_execute("BEGIN IMMEDIATE; ROLLBACK;")
        .expect("cancelled cleanup owner must retire its SQLite writer immediately");
    let count: Count = diesel::sql_query("SELECT COUNT(*) AS count FROM cleanup_owner_probe")
        .get_result(&mut peer)
        .unwrap();
    assert_eq!(
        count.count, 0,
        "abandoned write must roll back, never publish"
    );
    let state = database.state();
    assert_eq!(
        state.connections, 0,
        "uncertified connection must leave the pool"
    );
    assert_eq!(state.idle_connections, 0);
    assert_eq!(state.admitted_operations, 0);

    drop(peer);
    drop(database);
    directory.close().unwrap();
}
