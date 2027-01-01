use super::*;
use crate::state::DbPool;
use diesel::connection::SimpleConnection;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use syntra_doc_engine::{CellValue, Presentation, SlideLayout, Workbook, WriterDocument};

fn connect(root: &Path) -> (DbPool, Arc<StorageBackend>) {
    let pool = DbPool::test_pool(&root.join("queue.db"), 4);
    let storage = Arc::new(StorageBackend::Local(StorageService::new(
        root.join("files").to_str().unwrap(),
    )));
    storage.attach_database(pool.clone()).unwrap();
    (pool, storage)
}

fn source(i: usize) -> (&'static str, &'static str, String) {
    let tag = format!("document-{i}");
    let large = i % 2 == 1;
    match i % 3 {
        0 => {
            let mut doc = WriterDocument::new(tag.clone());
            doc.add_paragraph(&tag.repeat(if large { 8000 } else { 1 }));
            ("writer", "docx", serde_json::to_string(&doc).unwrap())
        }
        1 => {
            let mut book = Workbook::new(tag.clone());
            for row in 0..if large { 3000 } else { 1 } {
                book.sheets[0].set_cell(row, 0, CellValue::Text(tag.clone()));
            }
            ("calc", "xlsx", serde_json::to_string(&book).unwrap())
        }
        _ => {
            let mut slides = Presentation::new(tag);
            for _ in 0..if large { 40 + i } else { i } {
                slides.add_slide(SlideLayout::TitleSlide);
            }
            ("slides", "pptx", serde_json::to_string(&slides).unwrap())
        }
    }
}

const COUNT: usize = 12;

fn seed(db: &mut SqliteConnection) -> anyhow::Result<()> {
    use diesel::sql_types::Text;
    crate::migrations::run(db)?;
    db.batch_execute("CREATE TABLE starts(job TEXT, tenant TEXT, ms INTEGER);
 CREATE TRIGGER track_start AFTER UPDATE OF attempt ON conversion_jobs WHEN new.attempt IS NOT NULL
 BEGIN INSERT INTO starts VALUES(new.id,new.user_id,CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)); END;")?;
    let tenants = [Uuid::new_v4().to_string(), Uuid::new_v4().to_string()];
    for user in &tenants {
        diesel::RunQueryDsl::execute(diesel::sql_query("INSERT INTO users(id,username,email,password_hash) VALUES (?1,?1,?1||'@test.invalid','unused')").bind::<Text,_>(user),db)?;
    }
    for i in 0..COUNT {
        let user = &tenants[(i + i / 6) % 2];
        let id = Uuid::new_v4().to_string();
        let (kind, ext, data) = source(i);
        diesel::RunQueryDsl::execute(
            diesel::sql_query("INSERT INTO files(id,name,path,owner_id) VALUES (?1,?1,?1,?2)")
                .bind::<Text, _>(&id)
                .bind::<Text, _>(user),
            db,
        )?;
        diesel::RunQueryDsl::execute(
            diesel::sql_query(
                "INSERT INTO documents(id,file_id,doc_type,content) VALUES (?1,?1,?2,?3)",
            )
            .bind::<Text, _>(&id)
            .bind::<Text, _>(kind)
            .bind::<Text, _>(data),
            db,
        )?;
        diesel::RunQueryDsl::execute(diesel::sql_query("INSERT INTO conversion_jobs(id,user_id,source_file_id,target_format,created_at) VALUES (?,?,?,?,?)").bind::<Text,_>(Uuid::from_u128(i as u128+1).to_string()).bind::<Text,_>(user).bind::<Text,_>(&id).bind::<Text,_>(ext).bind::<Text,_>(Utc::now().to_rfc3339()),db)?;
    }
    Ok(())
}

async fn worker(root: &Path, id: usize) {
    let (mut db, storage) = connect(root);
    let job = claim(&mut db).await.unwrap().unwrap();
    assert_eq!(renew(&mut db, &job).await.unwrap(), 1);
    std::fs::write(root.join(format!("ready-{id}")), job.id.as_bytes()).unwrap();
    let start = Instant::now();
    while !root.join(format!("ready-{}", 1 - id)).exists() {
        assert!(start.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let result = perform_conversion(&mut db, &job, &storage).await;
    assert_eq!(publish(&mut db, &job, &result).await.unwrap(), 1);
    drain(db, storage).await.unwrap();
}

#[tokio::test]
#[ignore = "starts two subprocesses and blocks SQLite beyond the 120-second lease"]
async fn mixed_export_recovery() {
    if let Some(root) = std::env::var_os("SYNTRA_RECOVERY_CHILD") {
        return worker(
            Path::new(&root),
            std::env::var("SYNTRA_WORKER_ID").unwrap().parse().unwrap(),
        )
        .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("files")).unwrap();
    let (mut db, storage) = connect(root);
    db.run_startup_migrations(seed).await.unwrap();
    let stale = claim(&mut db).await.unwrap().unwrap();
    let result = perform_conversion(&mut db, &stale, &storage).await;
    let orphan = result
        .as_ref()
        .unwrap_or_else(|e| panic!("{}", e.message()));
    assert_eq!(renew(&mut db, &stale).await.unwrap(), 1);
    let mut lock = SqliteConnection::establish(root.join("queue.db").to_str().unwrap()).unwrap();
    lock.batch_execute("BEGIN IMMEDIATE").unwrap();
    let outage = Instant::now();
    for err in [
        renew(&mut db, &stale).await.unwrap_err(),
        publish(&mut db, &stale, &result).await.unwrap_err(),
    ] {
        assert!(AppError::observed(&err).is_transient_database());
    }
    tokio::time::sleep(Duration::from_secs(121).saturating_sub(outage.elapsed())).await;
    lock.batch_execute("ROLLBACK").unwrap();
    let begin = Instant::now();
    let released = Utc::now().timestamp_millis();
    assert_eq!(renew(&mut db, &stale).await.unwrap(), 0);
    assert_eq!(publish(&mut db, &stale, &result).await.unwrap(), 0);
    let mut workers = [0, 1].map(|id| {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.args(["mixed_export_recovery", "--ignored", "--nocapture"])
            .env("SYNTRA_RECOVERY_CHILD", root)
            .env("SYNTRA_WORKER_ID", id.to_string())
            .spawn()
            .unwrap()
    });
    for child in &mut workers {
        while child.try_wait().unwrap().is_none() {
            if begin.elapsed() > Duration::from_secs(90) {
                child.kill().unwrap();
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    for child in &mut workers {
        assert!(child.wait().unwrap().success());
    }
    let elapsed = begin.elapsed();
    eprintln!(
        "recovery {elapsed:?}, {:.2} jobs/s",
        COUNT as f64 / elapsed.as_secs_f64()
    );
    #[derive(QueryableByName)]
    struct Wait {
        #[diesel(sql_type=diesel::sql_types::Text)]
        tenant: String,
        #[diesel(sql_type=diesel::sql_types::BigInt)]
        ms: i64,
    }
    let waits = diesel::sql_query("SELECT tenant,ms FROM starts WHERE ms>=? ORDER BY ms")
        .bind::<diesel::sql_types::BigInt, _>(released)
        .load::<Wait>(&mut db)
        .await
        .unwrap();
    assert_eq!(waits.len(), COUNT);
    let mut tenants = std::collections::BTreeMap::new();
    for row in waits {
        tenants
            .entry(row.tenant)
            .or_insert_with(Vec::new)
            .push(row.ms - released);
    }
    assert_eq!(tenants.len(), 2);
    for (i, wait) in tenants.values().enumerate() {
        assert_eq!(wait.len(), COUNT / 2);
        eprintln!("tenant {i} wait after unlock (ms): {wait:?}");
    }

    assert!(root.join("files").join(&orphan.data).is_file());
    let mut cursor = storage.begin_scan().await.unwrap();
    let config = crate::config::MaintenanceConfig {
        orphan_grace_seconds: 300,
        scan_page_size: 2,
        ..Default::default()
    };
    let mut queued = 0;
    while !cursor.finished() {
        queued += crate::services::maintenance::reconcile_page(
            &db,
            &storage,
            &mut cursor,
            &config,
            Utc::now().timestamp() + 301,
        )
        .await
        .unwrap();
    }
    assert_eq!(queued, 1);
    crate::services::persistence::drain_storage_gc(&db, &storage)
        .await
        .unwrap();
    assert!(!root.join("files").join(&orphan.data).exists());
    let rows = cj::conversion_jobs
        .order(cj::id)
        .select((cj::status, cj::output_path, cj::reclaims, cj::error_message))
        .load::<(String, Option<String>, i64, Option<String>)>(&mut db)
        .await
        .unwrap();
    assert_eq!(rows.len(), COUNT);
    for (i, (status, path, reclaims, error)) in rows.into_iter().enumerate() {
        assert_eq!(status, "completed", "{i}: {error:?}");
        assert_eq!(reclaims, i64::from(i == 0));
        let bytes = storage.read_file(&path.unwrap()).await.unwrap();
        let tag = format!("document-{i}");
        match i % 3 {
            0 => assert!(
                syntra_export::docx::docx_to_writer(&bytes)
                    .unwrap()
                    .to_plain_text()
                    .contains(&tag)
            ),
            1 => assert!(matches!(
                &syntra_export::xlsx::xlsx_to_workbook(&bytes)
                    .unwrap()
                    .sheets[0]
                    .get_cell(if i % 2 == 1 { 2999 } else { 0 }, 0)
                    .unwrap()
                    .value,
                CellValue::Text(value) if value==&tag
            )),
            _ => assert_eq!(
                syntra_export::pptx::pptx_to_presentation(&bytes)
                    .unwrap()
                    .slides
                    .len(),
                1 + i + if i % 2 == 1 { 40 } else { 0 }
            ),
        }
    }
}
