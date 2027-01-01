use crate::database::RunQueryDsl;
use chrono::Utc;
use diesel::prelude::*;
use salvo::prelude::*;
use std::sync::Arc;
use uuid::Uuid;

use crate::database::models::{ConversionJob, DocumentType};
use crate::database::schema::conversion_jobs::dsl as cj;
use crate::database::schema::documents::dsl as d;
use crate::error::AppError;
use syntra_core::dto::ApiResponse;
use syntra_export::ExportFormat;

use crate::handlers::access::load_accessible_file;
use crate::middleware::auth::get_user_id;
use crate::services::{StorageBackend, StorageService};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn require_source_access(
    conn: &mut impl crate::database::ConnectionSource,
    file_id: &str,
    user_id: &str,
) -> Result<(), AppError> {
    match load_accessible_file(conn, file_id, user_id, "viewer").await? {
        Some(file) if !file.is_trashed && !file.is_folder => Ok(()),
        _ => Err(AppError::NotFound("Source file not found".into())),
    }
}

const EXPORT_CONCURRENCY: u32 = 2;
static EXPORT_WORKERS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(EXPORT_CONCURRENCY as usize);

async fn run_export_worker<T: Send + 'static>(
    workers: &'static tokio::sync::Semaphore,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let permit = workers
        .acquire()
        .await
        .map_err(|_| "Conversion worker unavailable".to_string())?;
    // The permit follows the blocking work even if its caller is cancelled.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .map_err(|_| "Conversion worker failed".to_string())
}

// Background jobs have no HTTP caller to retry temporary pool backpressure.
// Each attempt releases its lease before waiting; permanent SQL errors stop.
async fn retry_database<T, F, Fut>(mut query: F) -> diesel::QueryResult<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = diesel::QueryResult<T>>,
{
    for attempt in 0..4 {
        match query().await {
            Ok(value) => return Ok(value),
            Err(error) => {
                if !AppError::observed(&error).is_transient_database() || attempt == 3 {
                    return Err(error);
                }
                tokio::time::sleep(std::time::Duration::from_millis(100 << attempt)).await;
            }
        }
    }
    unreachable!()
}

pub(super) mod export;
use export::{Output, export_content};
use syntra_core::diagnostic::{Category, Diagnostic};

fn diagnostics(job: &ConversionJob) -> Vec<Diagnostic> {
    job.diagnostics_json
        .as_deref()
        .map(|raw| {
            serde_json::from_str(raw).unwrap_or_else(|_| {
                vec![Diagnostic::new(
                    Category::InvalidModel,
                    "conversion_jobs",
                    "diagnostics",
                    "Cannot read stored conversion report",
                )]
            })
        })
        .unwrap_or_default()
}

#[derive(serde::Serialize)]
struct JobResponse {
    #[serde(flatten)]
    job: ConversionJob,
    diagnostics: Vec<Diagnostic>,
    warning: Option<&'static str>,
}
impl From<ConversionJob> for JobResponse {
    fn from(job: ConversionJob) -> Self {
        let diagnostics = diagnostics(&job);
        let warning = diagnostics
            .iter()
            .any(|d| d.category == Category::FirstWorksheet)
            .then_some(export::FIRST_SHEET);
        Self {
            job,
            diagnostics,
            warning,
        }
    }
}

#[cfg(test)]
mod conversion_worker_tests {
    use super::*;

    #[tokio::test]
    async fn csv_defaults_to_visible_sheet_but_calculates_hidden_inputs() {
        use syntra_doc_engine::{CellValue, Workbook, calc::SheetVisibility};
        let mut book = Workbook::new("Totals".into());
        book.sheets[0].visibility = SheetVisibility::VeryHidden;
        book.sheets[0].set_cell(0, 0, CellValue::Number(7.));
        book.add_sheet("Report".into())
            .set_formula(0, 0, "=Sheet1!A1+8".into());
        let raw = serde_json::to_string(&book).unwrap();
        let csv = export_content(raw.clone(), DocumentType::Calc, ExportFormat::Csv, None)
            .await
            .unwrap();
        assert_eq!(csv.data, b"15\r\n");
        let explicit = export_content(
            raw,
            DocumentType::Calc,
            ExportFormat::Csv,
            Some(book.sheets[0].id),
        )
        .await
        .unwrap();
        assert_eq!(explicit.data, b"7\r\n");
    }

    #[tokio::test]
    async fn csv_export_recalculates_formulas_using_later_sheets() {
        use syntra_doc_engine::{CellValue, Workbook};

        let mut book = Workbook::new("Totals".into());
        book.sheets[0].set_formula(0, 0, "=SUM('Line items'!A1:A2)".into());
        let items = book.add_sheet("Line items".into());
        items.set_cell(0, 0, CellValue::Number(7.0));
        items.set_formula(1, 0, "=A1+1".into());
        let csv = export_content(
            serde_json::to_string(&book).unwrap(),
            DocumentType::Calc,
            ExportFormat::Csv,
            None,
        )
        .await
        .unwrap()
        .data;
        assert_eq!(csv, b"15\r\n");
    }

    #[tokio::test]
    async fn cancelled_export_releases_its_slot_only_after_blocking_work_finishes() {
        use std::time::Duration;
        static WORKERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let caller = tokio::spawn(run_export_worker(&WORKERS, move || {
            started.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
        }));
        tokio::time::timeout(Duration::from_secs(5), ready)
            .await
            .unwrap()
            .unwrap();
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        assert!(WORKERS.try_acquire().is_err());

        release.send(()).unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), run_export_worker(&WORKERS, || 42))
                .await
                .unwrap()
                .unwrap(),
            42
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn worker_exports_writer_content_to_html_and_native_package() {
        let mut document = syntra_doc_engine::WriterDocument::new("Worker export".into());
        document.add_paragraph("Off-thread conversion content");
        let content = serde_json::to_string(&document).unwrap();
        let html = export_content(
            content.clone(),
            DocumentType::Writer,
            ExportFormat::Html,
            None,
        )
        .await
        .unwrap()
        .data;
        assert!(
            String::from_utf8(html)
                .unwrap()
                .contains("Off-thread conversion content")
        );
        let package = export_content(content, DocumentType::Writer, ExportFormat::Docx, None)
            .await
            .unwrap()
            .data;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap();
        assert!(archive.by_name("word/document.xml").is_ok());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn worker_keeps_invalid_document_failure_and_json_bytes() {
        let invalid = export_content("{}".into(), DocumentType::Writer, ExportFormat::Docx, None)
            .await
            .unwrap_err();
        assert_eq!(invalid.category, Category::InvalidModel);
        assert_eq!(invalid.part, "writer");
        let malformed = export_content("{".into(), DocumentType::Writer, ExportFormat::Pdf, None)
            .await
            .unwrap_err();
        assert_eq!(malformed.category, Category::InvalidModel);
        let mut empty = syntra_doc_engine::Workbook::new("Empty".into());
        empty.sheets.clear();
        assert!(
            export_content(
                serde_json::to_string(&empty).unwrap(),
                DocumentType::Calc,
                ExportFormat::Csv,
                None
            )
            .await
            .is_err()
        );
        let source = " {\"preserve\":true} ";
        assert_eq!(
            export_content(source.into(), DocumentType::Calc, ExportFormat::Json, None)
                .await
                .unwrap()
                .data,
            source.as_bytes()
        );
    }
}

/// PDFs are files rather than native editor documents. Convert their text layer
/// without requiring a documents row, and retain an exact PDF-to-PDF copy.
async fn export_pdf_source(
    conn: &crate::state::DbPool,
    storage: &StorageBackend,
    source_file_id: &str,
    user: &str,
    format: ExportFormat,
) -> Result<Output<Vec<u8>>, Diagnostic> {
    let invalid = |msg: String| Diagnostic::new(Category::InvalidModel, "pdf", "source", msg);
    let limit = || {
        Diagnostic::new(
            Category::ResourceLimit,
            "pdf",
            "source",
            "PDF source exceeds the 32 MiB conversion limit",
        )
    };
    let file = load_accessible_file(&mut conn.clone(), source_file_id, user, "viewer")
        .await
        .map_err(|error| invalid(error.to_string()))?
        .filter(|file| !file.is_trashed && !file.is_folder)
        .ok_or_else(|| invalid("Source file is missing or inaccessible".into()))?;
    if !file.name.to_ascii_lowercase().ends_with(".pdf")
        && file.mime_type.as_deref() != Some("application/pdf")
    {
        return Err(export::unsupported());
    }
    if !(0..=32 * 1024 * 1024).contains(&file.size) {
        return Err(limit());
    }
    let bytes = storage
        .read_file(&file.path)
        .await
        .map_err(|error| invalid(error.to_string()))?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err(limit());
    }
    let title = file.name.trim_end_matches(".pdf").to_owned();
    if format == ExportFormat::Pdf {
        return run_export_worker(&EXPORT_WORKERS, move || {
            syntra_export::pdf_import::validate_pdf(&bytes).map_err(invalid)?;
            Ok(Output::clean(bytes))
        })
        .await
        .map_err(export::worker)?;
    }
    let imported = run_export_worker(&EXPORT_WORKERS, move || {
        syntra_export::pdf_import::pdf_to_writer(&bytes, &title)
    })
    .await
    .map_err(export::worker)?
    .map_err(invalid)?;
    let content =
        serde_json::to_string(&imported.document).map_err(|error| invalid(error.to_string()))?;
    export_content(content, DocumentType::Writer, format, None).await
}

#[derive(diesel::QueryableByName)]
struct Job {
    #[diesel(sql_type=diesel::sql_types::Text)]
    id: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    source_file_id: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    user_id: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    target_format: String,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    sheet_id: Option<String>,
    #[diesel(sql_type=diesel::sql_types::Text)]
    attempt: String,
}

// SQLite serializes this statement across processes. No startup reset or
// read-then-write claim. A crash before publication leaves only a timed lease.
async fn claim(conn: &mut crate::state::DbPool) -> diesel::QueryResult<Option<Job>> {
    diesel::sql_query(
        "UPDATE conversion_jobs
        SET status='processing', attempt=?, lease_until=unixepoch()+120,
            reclaims=reclaims+(status='processing')
        WHERE id=(SELECT id FROM conversion_jobs INDEXED BY conversion_fifo
            WHERE status IN ('pending','processing')
            AND (status='pending' OR coalesce(lease_until,0)<=unixepoch())
            ORDER BY created_at,id LIMIT 1)
        RETURNING id,source_file_id,user_id,target_format,sheet_id,attempt",
    )
    .bind::<diesel::sql_types::Text, _>(Uuid::new_v4().to_string())
    .get_result::<Job>(conn)
    .await
    .optional()
}

enum Failure {
    Source(String),
    Export(Diagnostic),
    Storage(String),
}
impl Failure {
    fn stage(&self) -> &'static str {
        match self {
            Self::Source(_) => "source",
            Self::Export(_) => "export",
            Self::Storage(_) => "storage",
        }
    }
    fn message(&self) -> &str {
        match self {
            Self::Source(s) | Self::Storage(s) => s,
            Self::Export(d) => &d.message,
        }
    }
}

async fn perform_conversion(
    conn: &mut crate::state::DbPool,
    job: &Job,
    storage: &StorageBackend,
) -> Result<Output<String>, Failure> {
    let source_file_id = job.source_file_id.as_str();
    let target_format = job.target_format.as_str();
    let source_user = &job.user_id;
    require_source_access(conn, source_file_id, source_user)
        .await
        .map_err(|e| Failure::Source(e.to_string()))?;
    let export_format = ExportFormat::from_extension(target_format)
        .ok_or_else(|| Failure::Export(export::unsupported()))?;
    // Read the source document content via the documents table.
    let database = conn.clone();
    let doc_row = retry_database(|| {
        let mut conn = database.clone();
        async move {
            d::documents
                .filter(d::file_id.eq(source_file_id))
                .select((d::doc_type, d::content))
                .first::<(String, Option<String>)>(&mut conn)
                .await
        }
    })
    .await
    .optional()
    .map_err(AppError::from)
    .and_then(|row| {
        row.map(|(kind, content)| crate::database::document_type(&kind).map(|kind| (kind, content)))
            .transpose()
    });

    let exported = match doc_row {
        Ok(Some((_, None))) => Err(export::missing_snapshot()),
        Ok(Some((kind, Some(content)))) => {
            let sheet = job
                .sheet_id
                .as_deref()
                .map(Uuid::parse_str)
                .transpose()
                .map_err(|_| Failure::Export(export::invalid_sheet()))?;
            export::document(
                conn,
                storage,
                source_user,
                content,
                kind,
                export_format,
                sheet,
            )
            .await
        }
        Ok(None) => {
            export_pdf_source(conn, storage, source_file_id, source_user, export_format).await
        }
        Err(error) => return Err(Failure::Source(error.to_string())),
    };

    let data = exported.map_err(Failure::Export)?;
    let path = format!(
        "conversions/{}/{}.{}",
        job.attempt,
        job.id,
        export_format.extension()
    );
    storage
        .write_file(&path, &data.data, "application/octet-stream")
        .await
        .map_err(|e| Failure::Storage(format!("Failed to write output file: {e}")))?;
    Ok(Output {
        data: path,
        diagnostics: data.diagnostics,
    })
}

async fn publish(
    conn: &mut crate::state::DbPool,
    job: &Job,
    result: &Result<Output<String>, Failure>,
) -> diesel::QueryResult<usize> {
    let report: &[Diagnostic] = match result {
        Ok(output) => &output.diagnostics,
        Err(Failure::Export(error)) => std::slice::from_ref(error),
        Err(_) => &[],
    };
    let encoded =
        (!report.is_empty()).then(|| serde_json::to_string(report).expect("diagnostics serialize"));
    diesel::update(
        cj::conversion_jobs
            .filter(cj::id.eq(&job.id))
            .filter(cj::status.eq("processing"))
            .filter(cj::attempt.eq(&job.attempt))
            .filter(
                cj::lease_until
                    .gt(diesel::dsl::sql::<diesel::sql_types::BigInt>("unixepoch()").nullable()),
            ),
    )
    .set((
        cj::status.eq(if result.is_ok() {
            "completed"
        } else {
            "failed"
        }),
        cj::output_path.eq(result.as_ref().ok().map(|output| &output.data)),
        cj::diagnostics_json.eq(encoded),
        cj::error_message.eq(result.as_ref().err().map(Failure::message)),
        cj::failure_stage.eq(result.as_ref().err().map(Failure::stage)),
        cj::completed_at.eq(Some(Utc::now().to_rfc3339())),
        cj::attempt.eq(None::<String>),
        cj::lease_until.eq(None::<i64>),
    ))
    .execute(conn)
    .await
}

async fn renew(pool: &mut crate::state::DbPool, job: &Job) -> diesel::QueryResult<usize> {
    diesel::sql_query("UPDATE conversion_jobs SET lease_until=unixepoch()+120 WHERE id=? AND status='processing' AND attempt=? AND lease_until>unixepoch()")
                        .bind::<diesel::sql_types::Text,_>(&job.id).bind::<diesel::sql_types::Text,_>(&job.attempt)
                        .execute(pool).await
}

async fn drain(
    mut pool: crate::state::DbPool,
    storage: Arc<StorageBackend>,
) -> diesel::QueryResult<()> {
    while let Some(job) = claim(&mut pool).await? {
        let mut worker = pool.clone();
        let work = perform_conversion(&mut worker, &job, &storage);
        tokio::pin!(work);
        loop {
            tokio::select! {
                result = &mut work => {
                    // Never delete on an ambiguous database error. Reconciliation
                    // handles abandoned attempt paths after the retention window.
                    if publish(&mut pool, &job, &result).await? == 0
                        && let Ok(Output { data: path, .. }) = result
                        && let Err(error) = storage.delete_file(&path).await
                    {
                        tracing::warn!(%path,%error,"Failed to remove superseded output");
                    }
                    break;
                }
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {
                    let renewed = renew(&mut pool,&job).await?;
                    if renewed == 0 { break; }
                }
            }
        }
    }
    Ok(())
}

// Jobs live in SQLite. A signal only means "check this database again".
// Each application owns a fixed set of receivers. Signals coalesce while
// workers are busy, including between the last empty claim and the next wait.
pub fn wake_conversion_workers(state: &crate::state::AppState) {
    let signal = state.capacity.conversions.get_or_init(|| {
        let (signal, initial) = tokio::sync::watch::channel(());
        for _ in 0..EXPORT_CONCURRENCY {
            let mut jobs = initial.clone();
            let db = state.db.clone();
            let storage = state.storage.clone();
            tokio::spawn(async move {
                use futures_util::FutureExt;
                use tokio::time::{Duration, timeout};
                loop {
                    // Also recover expired leases and jobs from other processes.
                    if let Ok(Err(_)) = timeout(Duration::from_secs(10), jobs.changed()).await {
                        return;
                    }
                    let work = drain(db.clone(), storage.clone());
                    match std::panic::AssertUnwindSafe(work).catch_unwind().await {
                        Ok(Ok(())) => {}
                        Ok(Err(error)) => {
                            tracing::error!(%error, "Conversion queue unavailable, retrying on next poll");
                        }
                        Err(_) => {
                            tracing::error!("Conversion worker panicked, recovering on next poll");
                        }
                    }
                }
            });
        }
        signal
    });
    signal.send_replace(());
}

#[cfg(test)]
mod recovery;

#[cfg(test)]
mod lease_tests {
    use super::*;
    #[tokio::test]
    #[ignore = "holds a real SQLite write lock beyond the 120-second lease"]
    async fn backlog_recovers_after_lease_outage() {
        use super::super::monitoring::queue_stats;
        use diesel::connection::SimpleConnection;
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue.db");
        let mut pool = crate::database::Database::test_pool(&path, 4);
        pool.run_startup_migrations(|db|{
            crate::migrations::run(db)?;
            db.batch_execute("INSERT INTO users(id,username,email,password_hash) VALUES ('u','u','u@example.org','unused');
                INSERT INTO files(id,name,path,owner_id) VALUES ('f','file','','u');
                WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<9999)
                INSERT INTO conversion_jobs(id,user_id,source_file_id,target_format,created_at)
                SELECT printf('%05d',n),'u','f','pdf','2020-01-01T00:00:00Z' FROM seq;
                CREATE TABLE claims(seq INTEGER PRIMARY KEY, job TEXT UNIQUE);
                CREATE TRIGGER track_claims AFTER UPDATE OF status ON conversion_jobs
                WHEN new.status='processing' BEGIN INSERT INTO claims(job) VALUES(new.id); END;")?;
            Ok(())
        }).await.unwrap();
        let stale = claim(&mut pool).await.unwrap().unwrap();
        assert_eq!(stale.id, "00000");
        assert_eq!(renew(&mut pool, &stale).await.unwrap(), 1);
        let stats = queue_stats(&mut pool).await.unwrap();
        assert_eq!((stats.pending, stats.processing), (9999, 1));
        assert!(stats.oldest > 0);
        let mut lock = diesel::SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        lock.batch_execute("DELETE FROM claims; BEGIN IMMEDIATE;")
            .unwrap();
        let start = Instant::now();
        let mut failures = 0;
        while start.elapsed() < Duration::from_secs(121) {
            assert!(renew(&mut pool, &stale).await.is_err());
            assert!(claim(&mut pool).await.is_err());
            failures += 1;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        lock.batch_execute("ROLLBACK;").unwrap();
        let recovered = Instant::now();
        assert_eq!(renew(&mut pool, &stale).await.unwrap(), 0);
        assert_eq!(
            publish(&mut pool, &stale, &Ok(Output::clean("late".into())))
                .await
                .unwrap(),
            0
        );
        let mut tasks = tokio::task::JoinSet::new();
        let barrier = Arc::new(tokio::sync::Barrier::new(EXPORT_CONCURRENCY as usize));
        for _ in 0..EXPORT_CONCURRENCY {
            let mut db = pool.clone();
            let ready = barrier.clone();
            tasks.spawn(async move {
                let mut count = 0;
                while let Some(job) = claim(&mut db).await.unwrap() {
                    if count == 0 {
                        ready.wait().await;
                    }
                    let result = match job.id.as_str() {
                        "00000" => Err(Failure::Source("missing".into())),
                        "00001" => Err(Failure::Export(export::unsupported())),
                        "00002" => Err(Failure::Storage("full".into())),
                        _ => Ok(Output::clean(format!("conversions/{}/output.pdf", job.id))),
                    };
                    assert_eq!(publish(&mut db, &job, &result).await.unwrap(), 1);
                    count += 1;
                }
                count
            });
        }
        assert_eq!(tasks.len(), EXPORT_CONCURRENCY as usize);
        let counts = tokio::time::timeout(Duration::from_secs(180), tasks.join_all())
            .await
            .unwrap();
        assert_eq!(counts.iter().sum::<usize>(), 10000);
        assert!(counts.iter().all(|&n| n > 0));
        let stats = queue_stats(&mut pool).await.unwrap();
        assert_eq!(
            (
                stats.pending,
                stats.processing,
                stats.oldest,
                stats.reclaims
            ),
            (0, 0, 0, 1)
        );
        assert_eq!(
            (stats.failed, stats.source, stats.export, stats.storage),
            (3, 1, 1, 1)
        );
        #[derive(diesel::QueryableByName)]
        struct Check {
            #[diesel(sql_type=diesel::sql_types::BigInt)]
            bad: i64,
        }
        let check = diesel::RunQueryDsl::get_result::<Check>(
            diesel::sql_query(
                "SELECT count(*) AS bad FROM claims WHERE seq-1<>cast(job AS INTEGER)",
            ),
            &mut lock,
        )
        .unwrap();
        assert_eq!(check.bad, 0);
        eprintln!(
            "blocked polls={failures}, workers={counts:?}, recovery={:?}",
            recovered.elapsed()
        );
    }

    #[tokio::test]
    async fn only_current_attempt_can_publish_or_fail() {
        use diesel::connection::SimpleConnection;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.db");
        let mut a = crate::database::Database::test_pool(&path, 2);
        a.run_startup_migrations(|db|{
            crate::migrations::run(db)?;
            db.batch_execute("INSERT INTO users(id,username,email,password_hash) VALUES ('u','u','u@example.org','unused');
            INSERT INTO files(id,name,path,owner_id) VALUES ('f','file','','u');
            INSERT INTO conversion_jobs(id,user_id,source_file_id,target_format,created_at) VALUES ('j','u','f','pdf','now');")?;
            Ok(())
        }).await.unwrap();
        let mut b = crate::database::Database::test_pool(&path, 2);
        let (left, right) = tokio::join!(claim(&mut a), claim(&mut b));
        let (left, right) = (left.unwrap(), right.unwrap());
        assert_ne!(left.is_some(), right.is_some());
        let stale = left.or(right).unwrap();
        let orphan = dir.path().join(&stale.attempt);
        std::fs::write(&orphan, b"unpublished").unwrap();
        diesel::sql_query("UPDATE conversion_jobs SET lease_until=0")
            .execute(&mut a)
            .await
            .unwrap();
        assert_eq!(
            publish(&mut a, &stale, &Err(Failure::Source("expired".into())))
                .await
                .unwrap(),
            0
        );
        let current = claim(&mut b).await.unwrap().unwrap();
        assert_ne!(current.attempt, stale.attempt);
        assert_eq!(
            publish(&mut b, &current, &Ok(Output::clean("winner".into())))
                .await
                .unwrap(),
            1
        );
        for outcome in [
            Ok(Output::clean(orphan.display().to_string())),
            Err(Failure::Export(export::unsupported())),
        ] {
            assert_eq!(publish(&mut a, &stale, &outcome).await.unwrap(), 0);
        }
        assert!(claim(&mut a).await.unwrap().is_none());
        let row = cj::conversion_jobs
            .select((cj::status, cj::output_path))
            .first::<(String, Option<String>)>(&mut a)
            .await
            .unwrap();
        assert_eq!(row, ("completed".into(), Some("winner".into())));
    }
}

// ---------------------------------------------------------------------------
// POST /convert  (Create a conversion job)
// ---------------------------------------------------------------------------

#[handler]
pub async fn create_conversion(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    #[derive(serde::Deserialize)]
    struct CreateConversionRequest {
        file_id: String,
        target_format: String,
        sheet_id: Option<Uuid>,
    }

    let body: CreateConversionRequest = match req.parse_json().await {
        Ok(b) => b,
        Err(e) => {
            res.status_code(StatusCode::BAD_REQUEST);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Validation(e.to_string()).to_response(),
            )));
            return;
        }
    };

    let mut conn = state.db.clone();

    if let Err(error) = require_source_access(&mut conn, &body.file_id, &uid).await {
        super::render_error(res, error);
        return;
    }

    let now = Utc::now();
    let job_id = Uuid::new_v4().to_string();

    if body.sheet_id.is_some()
        && ExportFormat::from_extension(&body.target_format) != Some(ExportFormat::Csv)
    {
        super::render_error(res, AppError::Format(export::csv_options()));
        return;
    }
    let new_job = ConversionJob {
        id: job_id,
        user_id: uid,
        source_file_id: body.file_id,
        target_format: body.target_format,
        sheet_id: body.sheet_id.map(|id| id.to_string()),
        status: "pending".to_string(),
        output_path: None,
        error_message: None,
        diagnostics_json: None,
        created_at: now.to_rfc3339(),
        completed_at: None,
    };

    if let Err(e) = diesel::insert_into(cj::conversion_jobs)
        .values(&new_job)
        .execute(&mut conn)
        .await
    {
        super::render_error(res, AppError::database(e));
        return;
    }

    drop(conn);
    wake_conversion_workers(&state);

    res.status_code(StatusCode::CREATED);
    res.render(Json(ApiResponse::ok(JobResponse::from(new_job))));
}

// ---------------------------------------------------------------------------
// POST /convert/:id/retry
// ---------------------------------------------------------------------------

#[handler]
pub async fn retry_conversion(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let Some(uid) = get_user_id(depot) else {
        res.status_code(StatusCode::UNAUTHORIZED);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Auth("Not authenticated".into()).to_response(),
        )));
        return;
    };
    let job_id: String = req.param("id").unwrap_or_default();
    let mut conn = state.db.clone();
    let job = cj::conversion_jobs
        .filter(cj::id.eq(&job_id))
        .filter(cj::user_id.eq(&uid))
        .select(ConversionJob::as_select())
        .first::<ConversionJob>(&mut conn)
        .await
        .optional();
    let Ok(Some(job)) = job else {
        res.status_code(StatusCode::NOT_FOUND);
        res.render(Json(ApiResponse::<()>::err(
            AppError::NotFound("Conversion job not found".into()).to_response(),
        )));
        return;
    };
    if let Err(error) = require_source_access(&mut conn, &job.source_file_id, &uid).await {
        super::render_error(res, error);
        return;
    }
    if !matches!(job.status.as_str(), "failed" | "cancelled") {
        res.status_code(StatusCode::CONFLICT);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Validation("Only failed or cancelled conversions can be retried".into())
                .to_response(),
        )));
        return;
    }
    let claimed = diesel::update(
        cj::conversion_jobs
            .filter(cj::id.eq(&job.id))
            .filter(cj::status.eq_any(["failed", "cancelled"])),
    )
    .set((
        cj::status.eq("pending"),
        cj::output_path.eq(None::<String>),
        cj::error_message.eq(None::<String>),
        cj::diagnostics_json.eq(None::<String>),
        cj::failure_stage.eq(None::<String>),
        cj::completed_at.eq(None::<String>),
    ))
    .execute(&mut conn)
    .await;
    match claimed {
        Ok(1) => {}
        Ok(_) => {
            res.status_code(StatusCode::CONFLICT);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Validation("Conversion was already requeued".into()).to_response(),
            )));
            return;
        }
        Err(error) => {
            super::render_error(res, AppError::database(error));
            return;
        }
    }
    drop(conn);
    wake_conversion_workers(&state);
    res.status_code(StatusCode::ACCEPTED);
    res.render(Json(ApiResponse::ok(
        serde_json::json!({"id":job.id,"status":"pending"}),
    )));
}

// ---------------------------------------------------------------------------
// GET /convert/:id  (Get conversion job status)
// ---------------------------------------------------------------------------

#[handler]
pub async fn get_conversion(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let job_id_param: String = req.param("id").unwrap_or_default();

    let mut conn = state.db.clone();

    match cj::conversion_jobs
        .filter(cj::id.eq(&job_id_param))
        .filter(cj::user_id.eq(&uid))
        .select(ConversionJob::as_select())
        .first::<ConversionJob>(&mut conn)
        .await
        .optional()
    {
        Ok(Some(job)) => {
            if let Err(error) = require_source_access(&mut conn, &job.source_file_id, &uid).await {
                super::render_error(res, error);
                return;
            }

            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(JobResponse::from(job))));
        }
        Ok(None) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Conversion job not found".into()).to_response(),
            )));
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
        }
    }
}

// ---------------------------------------------------------------------------
// GET /convert/:id/download  (Download converted file)
// ---------------------------------------------------------------------------

#[handler]
pub async fn download_conversion(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let job_id_param: String = req.param("id").unwrap_or_default();

    let mut conn = state.db.clone();

    let job = match cj::conversion_jobs
        .filter(cj::id.eq(&job_id_param))
        .filter(cj::user_id.eq(&uid))
        .select(ConversionJob::as_select())
        .first::<ConversionJob>(&mut conn)
        .await
        .optional()
    {
        Ok(Some(j)) => j,
        Ok(None) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Conversion job not found".into()).to_response(),
            )));
            return;
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
            return;
        }
    };

    if let Err(error) = require_source_access(&mut conn, &job.source_file_id, &uid).await {
        super::render_error(res, error);
        return;
    }
    drop(conn);
    let report = diagnostics(&job);
    if job.status == "failed"
        && let Some(error) = report.first()
    {
        super::render_error(res, AppError::Format(error.clone()));
        return;
    }
    if job.status != "completed" {
        res.status_code(StatusCode::BAD_REQUEST);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Validation(format!(
                "Conversion job is not completed (status: {})",
                job.status
            ))
            .to_response(),
        )));
        return;
    }

    let output_path = match &job.output_path {
        Some(p) => p.clone(),
        None => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Internal("Conversion output path is missing".into()).to_response(),
            )));
            return;
        }
    };

    let data = match state.storage.read_file(&output_path).await {
        Ok(d) => d,
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(e.to_response())));
            return;
        }
    };

    export::headers(res, &report);
    // `target_format` is user-supplied; sanitize before placing it in a header
    // to prevent header injection / parse panics.
    let file_name = StorageService::sanitize_file_name(&format!("converted.{}", job.target_format));
    res.status_code(StatusCode::OK);
    res.headers_mut()
        .insert("content-type", "application/octet-stream".parse().unwrap());
    if let Ok(cd) = format!("attachment; filename=\"{}\"", file_name).parse() {
        res.headers_mut().insert("content-disposition", cd);
    }
    res.body(salvo::http::body::ResBody::Once(bytes::Bytes::from(data)));
}

// ---------------------------------------------------------------------------
// GET /convert  (List user's conversion jobs)
// ---------------------------------------------------------------------------

#[handler]
pub async fn list_conversions(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let page: u32 = req.query("page").unwrap_or(1);
    let per_page: u32 = req.query("per_page").unwrap_or(50);
    let offset_val = ((page.saturating_sub(1)) * per_page) as i64;
    let limit_val = per_page as i64;

    let mut conn = state.db.clone();

    match cj::conversion_jobs
        .filter(cj::user_id.eq(&uid))
        .order(cj::created_at.desc())
        .limit(limit_val)
        .offset(offset_val)
        .select(ConversionJob::as_select())
        .load::<ConversionJob>(&mut conn)
        .await
    {
        Ok(rows) => {
            let mut accessible = Vec::new();
            for job in rows {
                match require_source_access(&mut conn, &job.source_file_id, &uid).await {
                    Ok(()) => accessible.push(JobResponse::from(job)),
                    Err(AppError::Forbidden(_) | AppError::NotFound(_)) => {}
                    Err(error) => {
                        super::render_error(res, error);
                        return;
                    }
                }
            }
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(accessible)));
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
        }
    }
}

#[cfg(test)]
mod review_conversion_regressions {
    use super::*;
    #[tokio::test]
    async fn csv_exports_formula_results_after_recalculation() {
        let mut book = syntra_doc_engine::Workbook::new("CSV".into());
        book.sheets[0].set_cell(0, 0, syntra_doc_engine::calc::CellValue::Number(1.0));
        book.sheets[0].set_formula(0, 1, "=A1+2".into());
        let bytes = export_content(
            serde_json::to_string(&book).unwrap(),
            DocumentType::Calc,
            ExportFormat::Csv,
            None,
        )
        .await
        .unwrap()
        .data;
        assert_eq!(String::from_utf8(bytes).unwrap(), "1,3\r\n");
    }

    #[tokio::test]
    async fn csv_recalculates_saved_text_errors_and_dependency_chains() {
        use syntra_doc_engine::calc::CellValue;
        let mut book = syntra_doc_engine::Workbook::new("Saved results".into());
        let sheet = &mut book.sheets[0];
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        sheet.set_formula(2, 0, "=SUM(A1:A2)".into());
        sheet.set_cell(0, 1, CellValue::Text("quoted, \"text\"".into()));
        sheet.set_formula(1, 1, "=B1".into());
        sheet.set_formula(2, 1, "=A3*2".into());
        sheet.set_formula(0, 2, "=1/0".into());
        sheet.set_formula(1, 2, "=C1".into());
        // Saved formula caches must not be mistaken for authoritative results.
        // This is the same export path used by a persisted Calc download.
        for cell in sheet
            .cells
            .values_mut()
            .filter(|cell| cell.formula.is_some())
        {
            cell.value = CellValue::Text("stale cache must not escape".into());
        }
        let content = serde_json::to_string(&book).unwrap();
        let bytes = export_content(content, DocumentType::Calc, ExportFormat::Csv, None)
            .await
            .unwrap()
            .data;
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "1,\"quoted, \"\"text\"\"\",#DIV/0!\r\n2,\"quoted, \"\"text\"\"\",#DIV/0!\r\n3,6,\r\n"
        );
    }
    #[tokio::test]
    async fn csv_refuses_unbounded_dense_output_but_xlsx_stays_sparse() {
        let mut book = syntra_doc_engine::Workbook::new("Sparse".into());
        book.sheets[0].set_cell(
            1_048_575,
            16_383,
            syntra_doc_engine::calc::CellValue::Number(1.0),
        );
        let content = serde_json::to_string(&book).unwrap();
        assert!(
            export_content(content.clone(), DocumentType::Calc, ExportFormat::Csv, None)
                .await
                .unwrap_err()
                .category
                == Category::ResourceLimit
        );
        let all_slots = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            EXPORT_WORKERS.acquire_many(EXPORT_CONCURRENCY),
        )
        .await
        .expect("a rejected export must return its slot")
        .unwrap();
        drop(all_slots);
        assert!(
            export_content(content, DocumentType::Calc, ExportFormat::Xlsx, None)
                .await
                .is_ok()
        );
    }
}

#[cfg(test)]
mod imported_download_export_regressions {
    use super::*;
    #[tokio::test]
    async fn imported_models_export_latest_values_as_standard_office_packages() {
        use syntra_doc_engine::calc::CellValue;
        let mut workbook = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
            "../../../export/tests/fixtures/external-formulas.xlsx"
        ))
        .unwrap();
        workbook.sheets[0].set_cell(0, 0, CellValue::Number(20.0));
        let bytes = export_content(
            serde_json::to_string(&workbook).unwrap(),
            DocumentType::Calc,
            ExportFormat::Xlsx,
            None,
        )
        .await
        .unwrap()
        .data;
        assert_eq!(&bytes[..2], b"PK");
        let parsed = syntra_export::xlsx::xlsx_to_workbook(&bytes).unwrap();
        assert!(matches!(
            parsed.sheets[0].get_cell(0, 1).unwrap().value,
            CellValue::Number(21.0)
        ));
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("xl/worksheets/sheet1.xml").unwrap(),
            &mut xml,
        )
        .unwrap();
        assert!(xml.contains("<f>A1+1</f>"));
        assert!(xml.contains("<v>21</v>"));

        let mut slides = syntra_export::pptx::pptx_to_presentation(include_bytes!(
            "../../../export/tests/fixtures/external-slide-order.pptx"
        ))
        .unwrap();
        if let syntra_doc_engine::slides::SlideElement::TextBox(text) =
            &mut slides.slides[0].elements[0]
        {
            text.content[0].text = "Edited imported slide".into();
        }
        let bytes = export_content(
            serde_json::to_string(&slides).unwrap(),
            DocumentType::Slides,
            ExportFormat::Pptx,
            None,
        )
        .await
        .unwrap()
        .data;
        assert_eq!(&bytes[..2], b"PK");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("ppt/slides/slide1.xml").unwrap(),
            &mut xml,
        )
        .unwrap();
        assert!(xml.contains("Edited imported slide"));

        let mut writer = syntra_doc_engine::WriterDocument::new("Imported Writer".into());
        writer.add_paragraph("Original paragraph");
        let original = syntra_export::docx::writer_to_docx(&writer).unwrap();
        let mut imported = syntra_export::docx::docx_to_writer(&original).unwrap();
        imported.add_paragraph("Edited imported paragraph");
        let bytes = export_content(
            serde_json::to_string(&imported).unwrap(),
            DocumentType::Writer,
            ExportFormat::Docx,
            None,
        )
        .await
        .unwrap()
        .data;
        assert_eq!(&bytes[..2], b"PK");
        let parsed = syntra_export::docx::docx_to_writer(&bytes).unwrap();
        assert!(
            syntra_doc_engine::writer::writer_content_to_plain(
                &serde_json::to_value(parsed).unwrap()
            )
            .contains("Edited imported paragraph")
        );
    }
}
