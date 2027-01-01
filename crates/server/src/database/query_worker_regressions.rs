use super::*;
use diesel::RunQueryDsl;
use diesel::connection::SimpleConnection;
use diesel::connection::TransactionManager;
use diesel_async::sync_connection_wrapper::SpawnBlocking;
use futures_util::future::BoxFuture;
use std::collections::HashSet;
use std::thread::{self, ThreadId};

#[derive(diesel::QueryableByName)]
struct Marker {
    #[diesel(sql_type = diesel::sql_types::Text)]
    marker: String,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    value: i64,
}
#[derive(diesel::QueryableByName)]
struct Count {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
}
fn database(capacity: u32) -> (tempfile::TempDir, Database) {
    let directory = tempfile::tempdir().unwrap();
    let database = Database::test_pool(&directory.path().join("query-worker.sqlite"), capacity);
    (directory, database)
}

async fn migrate(database: &Database) {
    database
        .run_startup_migrations(|connection| {
            crate::migrations::run(connection)?;
            connection
                .batch_execute("CREATE TABLE native_lifecycle_probe(value INTEGER NOT NULL);")?;
            Ok(())
        })
        .await
        .unwrap();
}
async fn settled(database: &Database) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let state = database.state();
            if state.admitted_operations == 0 && state.connections == state.idle_connections {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("real lease barriers must finish");
}

#[tokio::test(flavor = "current_thread")]
async fn admission_outlives_queued_cleanup_even_if_the_return_task_is_aborted() {
    for cancel in [false, true] {
        let (_directory, db) = database(1);
        db.prime_test_slot().await;
        let lease = db.test_checkout(Duration::from_secs(3)).await;
        assert_eq!(db.0.setup_activity.started.load(Ordering::SeqCst), 1);
        let worker = lease.worker();
        let (ready, started) = oneshot::channel();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let blocker = tokio::spawn(
            worker
                .prepare(move || {
                    ready.send(()).unwrap();
                    let _ = gate.recv_timeout(Duration::from_secs(15));
                })
                .run(),
        );
        tokio::time::timeout(Duration::from_secs(3), started)
            .await
            .unwrap()
            .unwrap();
        let (signal, queued) = oneshot::channel();
        worker.test_on_queued(signal);
        let returning = tokio::spawn(lease.finish());
        tokio::time::timeout(Duration::from_secs(3), queued)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(db.state().admitted_operations, 1);
        assert_eq!(db.state().idle_connections, 0);
        if cancel {
            returning.abort();
            assert!(returning.await.unwrap_err().is_cancelled());
            assert_eq!(db.state().admitted_operations, 1);
            assert_eq!(db.state().connections, 0);
        } else {
            assert!(!returning.is_finished());
        }
        release.send(()).unwrap();
        blocker.await.unwrap().unwrap();
        settled(&db).await;
        assert_eq!(db.state().connections, u32::from(!cancel));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_physical_database_connection_keeps_one_query_thread() {
    for capacity in [1_u32, 5_u32] {
        let (directory, database) = database(capacity);
        migrate(&database).await;
        let (stopped_send, stopped_recv) = std::sync::mpsc::channel();
        let mut leases = Vec::new();
        let mut workers = Vec::new();
        for index in 0..capacity {
            let mut lease = database.test_checkout(Duration::from_secs(3)).await;
            let worker = lease.worker();
            worker.test_on_stopped(stopped_send.clone());
            let marker = format!("physical-{capacity}-{index}");
            let stored = marker.clone();
            let initialized: ThreadId = lease.spawn_blocking(move |connection| {
                connection.batch_execute("CREATE TEMP TABLE fixed_worker_probe(marker TEXT NOT NULL,value INTEGER NOT NULL);")?;
                diesel::sql_query("INSERT INTO temp.fixed_worker_probe(marker,value) VALUES(?,0)")
                    .bind::<diesel::sql_types::Text,_>(stored).execute(connection)?;
                Ok(thread::current().id())
            }).await.unwrap();
            leases.push((lease, marker, HashSet::from([initialized])));
            workers.push(worker);
        }
        // Genuine bounded global-pool FS/blocking work may not move a
        // physical SQLite connection away from its dedicated query worker.
        let path = directory.path().join("dummy.bin");
        std::fs::write(&path, [7_u8; 4096]).unwrap();
        let mut releases = Vec::new();
        let mut blockers = Vec::new();
        for _ in 0..8 {
            let path = path.clone();
            let (release_send, release_recv) = std::sync::mpsc::channel::<()>();
            let (started_send, started_recv) = oneshot::channel();
            releases.push(release_send);
            blockers.push(tokio::task::spawn_blocking(move || {
                assert_eq!(std::fs::read(path).unwrap().len(), 4096);
                started_send.send(()).unwrap();
                let _ = release_recv.recv();
            }));
            tokio::time::timeout(Duration::from_secs(3), started_recv)
                .await
                .unwrap()
                .unwrap();
        }
        for value in 1_i64..=32 {
            for (lease, expected, threads) in &mut leases {
                let (row, tid) = lease
                    .spawn_blocking(|connection| {
                        diesel::sql_query("UPDATE temp.fixed_worker_probe SET value=value+1")
                            .execute(connection)?;
                        let row =
                            diesel::sql_query("SELECT marker,value FROM temp.fixed_worker_probe")
                                .get_result::<Marker>(connection)?;
                        Ok((row, thread::current().id()))
                    })
                    .await
                    .unwrap();
                assert_eq!((&row.marker, row.value), (&*expected, value));
                threads.insert(tid);
                assert_eq!(
                    threads.len(),
                    1,
                    "same TEMP owner must keep exactly one query ThreadId"
                );
            }
        }
        drop(releases);
        for blocker in blockers {
            blocker.await.unwrap();
        }
        drop(leases);
        settled(&database).await;
        drop(database); // Idle C close preserves its original synchronous contract.
        directory.close().unwrap();
        drop(workers);
        for _ in 0..capacity {
            stopped_recv.recv_timeout(Duration::from_secs(3)).unwrap();
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn declared_fifo_survives_a_cancelled_queued_caller() {
    let mut runtime = SqliteRuntime::new(Duration::from_secs(15));
    let worker = runtime.worker();
    let (stopped_send, stopped_recv) = std::sync::mpsc::channel();
    worker.test_on_stopped(stopped_send);
    let order = Arc::new(Mutex::new(Vec::new()));
    let first_order = order.clone();
    let (started_send, started_recv) = oneshot::channel();
    let (release_send, release_recv) = std::sync::mpsc::channel::<()>();
    let first = runtime.spawn_blocking(move || {
        first_order.lock().unwrap().push(1);
        started_send.send(()).unwrap();
        let _ = release_recv.recv();
    });
    let second_order = order.clone();
    let cancelled = runtime.spawn_blocking(move || second_order.lock().unwrap().push(2));
    let third_order = order.clone();
    let third = runtime.spawn_blocking(move || third_order.lock().unwrap().push(3));
    drop(cancelled); // Admitted detached work is not silently aborted or replayed.
    tokio::time::timeout(Duration::from_secs(3), started_recv)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*order.lock().unwrap(), [1]);
    release_send.send(()).unwrap();
    first.await.unwrap();
    third.await.unwrap();
    assert_eq!(*order.lock().unwrap(), [1, 2, 3]);
    drop(runtime);
    drop(worker);
    stopped_recv.recv_timeout(Duration::from_secs(3)).unwrap();
}

#[test]
fn queued_sql_survives_runtime_teardown_and_holds_admission_until_owner_destruction() {
    let (directory, database) = database(1);
    let url = directory.path().join("query-worker.sqlite");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (dummy_release_send, dummy_release_recv) = std::sync::mpsc::channel::<()>();
    let (sql_release_send, sql_release_recv) = std::sync::mpsc::channel::<()>();
    let (sql_started_send, sql_started_recv) = std::sync::mpsc::channel();
    let (released_send, released_recv) = std::sync::mpsc::channel();
    let (stopped_send, stopped_recv) = std::sync::mpsc::channel();
    let (lease, worker, sql, dummy) = runtime.block_on(async {
        migrate(&database).await;
        let mut lease = database.test_checkout(Duration::from_secs(3)).await;
        let worker = lease.worker();
        worker.test_on_release(released_send);
        worker.test_on_stopped(stopped_send);
        let (dummy_started_send, dummy_started_recv) = oneshot::channel();
        let dummy = worker.prepare(move || {
            dummy_started_send.send(()).unwrap();
            let _ = dummy_release_recv.recv();
        });
        let dummy = tokio::spawn(dummy.run());
        tokio::time::timeout(Duration::from_secs(3), dummy_started_recv)
            .await
            .unwrap()
            .unwrap();
        let (queued_send, queued_recv) = oneshot::channel();
        worker.test_on_queued(queued_send);
        let sql: BoxFuture<'static, QueryResult<()>> = lease.spawn_blocking(move |connection| {
            <SqliteConnection as Connection>::TransactionManager::begin_transaction(connection)?;
            diesel::sql_query("INSERT INTO native_lifecycle_probe(value) VALUES(77)")
                .execute(connection)?;
            sql_started_send.send(()).unwrap();
            // Leave the real write transaction open when returning. Once
            // the last opaque connection Arc is destroyed, it must roll back.
            let _ = sql_release_recv.recv();
            Ok(())
        });
        tokio::time::timeout(Duration::from_secs(3), queued_recv)
            .await
            .unwrap()
            .unwrap();
        // The actual mailbox insertion point fired while its native worker
        // is still gated in dummy. This is truly queued, not only registered.
        assert!(matches!(
            sql_started_recv.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        (lease, worker, sql, dummy)
    });
    drop(sql);
    drop(dummy);
    {
        let _entered = runtime.enter();
        drop(lease); // Queues its real cleanup, but this runtime is not driven again.
    }
    drop(runtime);
    let state = database.state();
    assert_eq!((state.connections, state.idle_connections), (0, 0));
    assert_eq!(
        state.admitted_operations, 1,
        "queued real SQL must keep its acquisition"
    );
    assert!(matches!(
        released_recv.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    dummy_release_send.send(()).unwrap();
    sql_started_recv
        .recv_timeout(Duration::from_secs(3))
        .unwrap();
    assert_eq!(
        database.state().admitted_operations,
        1,
        "running real SQL still owns admission after runtime teardown"
    );
    let mut peer = SqliteConnection::establish(url.to_str().unwrap()).unwrap();
    peer.batch_execute("PRAGMA busy_timeout=0;").unwrap();
    let locked = peer
        .batch_execute("BEGIN IMMEDIATE; ROLLBACK;")
        .expect_err("positive control: the real queued SQL now holds a writer lock");
    assert!(locked.to_string().contains("locked"), "{locked}");
    sql_release_send.send(()).unwrap();
    // Actual release callback completion, after opaque closure destruction;
    // no new runtime/checkout/timer or SQL retry can hide an idle writer.
    released_recv.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(database.state().admitted_operations, 0);
    peer.batch_execute("BEGIN IMMEDIATE; ROLLBACK;").unwrap();
    let rows = diesel::sql_query("SELECT COUNT(*) AS count FROM native_lifecycle_probe")
        .get_result::<Count>(&mut peer)
        .unwrap();
    assert_eq!(rows.count, 0, "abandoned write must roll back");
    drop(peer);
    drop(database);
    directory.close().unwrap();
    drop(worker);
    stopped_recv.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(matches!(
        released_recv.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
}
