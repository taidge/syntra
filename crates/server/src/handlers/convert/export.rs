//! The direct endpoint and queue share one dispatch and one bounded report.
use super::*;
use crate::services::{
    pdf_renderer::{self, WriterOutput},
    pdf_resources,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::time::Instant;
use syntra_core::diagnostic::{Category::*, Diagnostic};

#[derive(Debug)]
pub(crate) struct Output<T> {
    pub data: T,
    pub diagnostics: Vec<Diagnostic>,
}

impl<T> Output<T> {
    pub fn clean(data: T) -> Self {
        Self {
            data,
            diagnostics: Vec::new(),
        }
    }
}

pub(crate) fn import_notices(kind: DocumentType, messages: &[String]) -> Vec<Diagnostic> {
    let (part, scope) = match kind {
        DocumentType::Calc => ("xl/workbook.xml", "workbook"),
        DocumentType::Slides => ("ppt/presentation.xml", "presentation"),
        _ => return Vec::new(),
    };
    messages
        .iter()
        .take(33)
        .map(|message| Diagnostic::new(Approximation, part, scope, message))
        .collect()
}

pub(crate) fn worker(message: String) -> Diagnostic {
    Diagnostic::new(Worker, "/", "export", message)
}

pub(crate) fn invalid_sheet() -> Diagnostic {
    Diagnostic::new(InvalidModel, "request", "sheet_id", "Invalid sheet_id")
}

pub(crate) fn csv_options() -> Diagnostic {
    Diagnostic::new(
        Unsupported,
        "request",
        "sheet_id",
        "sheet_id is only valid for CSV",
    )
}

pub(crate) fn missing_snapshot() -> Diagnostic {
    Diagnostic::new(InvalidModel, "snapshot", "/", "Missing document snapshot")
}

pub(crate) fn unsupported() -> Diagnostic {
    Diagnostic::new(
        Unsupported,
        "request",
        "target_format",
        "Unsupported export format",
    )
}

pub(crate) const FIRST_SHEET: &str =
    "CSV exports only the first visible worksheet. Use sheet_id to select another.";

// Never copy untrusted text into an HTTP header. Keep the same report in
// the response and the job row, including an explicit truncation notice.
fn report(notices: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let mut report = Vec::new();
    let mut remaining = 2700usize;
    for notice in notices {
        if !matches!(notice.category, Approximation | Omission | FirstWorksheet) {
            continue;
        }
        let size = serde_json::to_vec(&notice)
            .expect("diagnostic serializes")
            .len()
            + 1;
        if size > remaining || report.len() == 32 {
            report.push(Diagnostic::new(
                Omission,
                "/",
                "diagnostics",
                "Further warnings omitted. Check the source document.",
            ));
            break;
        }
        report.push(notice);
        remaining -= size;
    }
    report
}

pub(crate) fn headers(res: &mut Response, diagnostics: &[Diagnostic]) {
    if diagnostics.is_empty() {
        return;
    }
    if diagnostics.iter().any(|d| d.category == FirstWorksheet) {
        res.headers_mut().insert(
            "x-syntra-warning",
            salvo::http::HeaderValue::from_static(FIRST_SHEET),
        );
    }
    let bytes = serde_json::to_vec(diagnostics).expect("diagnostics serialize");
    res.headers_mut().insert(
        "x-syntra-diagnostics",
        STANDARD
            .encode(bytes)
            .parse()
            .expect("base64 is header safe"),
    );
}

pub(crate) async fn document(
    db: &crate::database::Database,
    storage: &StorageBackend,
    user: &str,
    content: String,
    kind: DocumentType,
    format: ExportFormat,
    sheet_id: Option<Uuid>,
) -> Result<Output<Vec<u8>>, Diagnostic> {
    dispatch(content, kind, format, sheet_id, Some((db, storage, user))).await
}

pub(crate) async fn export_content(
    content: String,
    kind: DocumentType,
    format: ExportFormat,
    sheet_id: Option<Uuid>,
) -> Result<Output<Vec<u8>>, Diagnostic> {
    dispatch(content, kind, format, sheet_id, None).await
}

type Resources<'a> = (&'a crate::database::Database, &'a StorageBackend, &'a str);

fn invalid_model(kind: DocumentType, e: serde_json::Error) -> Diagnostic {
    Diagnostic::new(
        InvalidModel,
        kind.as_str(),
        format!("line {}, column {}", e.line(), e.column()),
        e.to_string(),
    )
}

// A blocked filesystem call, driver or process wait may outlast the
// browser's own timer. The caller has the same absolute deadline while
// the worker keeps its permit until it actually exits.
async fn until_print_deadline<T>(
    format: &'static str,
    deadline: Instant,
    work: impl std::future::Future<Output = Result<T, Diagnostic>>,
) -> Result<T, Diagnostic> {
    let timeout = || {
        Diagnostic::new(
            Rendering,
            format,
            "print",
            format!(
                "{} rendering timed out at the document deadline",
                format.to_ascii_uppercase()
            ),
        )
    };
    if Instant::now() >= deadline {
        return Err(timeout());
    }
    match tokio::time::timeout_at(deadline.into(), work).await {
        Ok(result) if Instant::now() < deadline => result,
        _ => Err(timeout()),
    }
}

fn text_warnings(doc: &mut syntra_doc_engine::WriterDocument) -> Vec<Diagnostic> {
    let mut warnings = std::mem::take(&mut doc.metadata.import_diagnostics);
    if !doc.professional.revisions.is_empty() {
        warnings.insert(0, Diagnostic::new(
            Omission, "writer", "professional.revisions",
            "Text export shows the final view. Tracked changes are omitted. Use DOCX to keep them.",
        ));
    }
    warnings
}

pub(crate) async fn note_preview(
    content: String,
    resources: Resources<'_>,
) -> Result<Vec<u8>, Diagnostic> {
    print(
        content,
        Some(WriterOutput::NotePreview),
        DocumentType::Writer,
        Some(resources),
    )
    .await
    .map(|out| out.data)
}

async fn print(
    content: String,
    writer: Option<WriterOutput>,
    kind: DocumentType,
    resources: Option<Resources<'_>>,
) -> Result<Output<Vec<u8>>, Diagnostic> {
    let deadline = Instant::now() + pdf_renderer::PRINT_TIMEOUT;
    let format = match writer {
        Some(WriterOutput::NotePreview) => "note-preview",
        Some(WriterOutput::Html) => "html",
        None => "pdf",
    };
    until_print_deadline(format, deadline, async move {
        use serde::Deserialize;
        let mut snapshot: serde_json::Value = run_export_worker(&EXPORT_WORKERS, move || {
            serde_json::from_str(&content).map_err(|e| invalid_model(kind, e))
        })
        .await
        .map_err(worker)??;
        if let Some((db, storage, user)) = resources {
            pdf_resources::inline_images(db, storage, user, &mut snapshot)
                .await
                .map_err(|msg| Diagnostic::new(Rendering, format, "resources", msg))?;
        }
        let request_id = crate::middleware::request_observability::current_request_id();
        run_export_worker(&EXPORT_WORKERS, move || {
            let invalid = |e| invalid_model(kind, e);
            if let Some(output) = writer {
                let mut doc = serde_json::from_value(snapshot).map_err(invalid)?;
                let warnings = text_warnings(&mut doc);
                let data = pdf_renderer::writer_layout_until(doc, output, deadline, request_id)
                    .map_err(|msg| Diagnostic::new(Rendering, format, "layout", msg))?;
                return Ok(Output {
                    data,
                    diagnostics: report(warnings),
                });
            }
            let warnings = if kind == DocumentType::Writer {
                snapshot
                    .pointer("/metadata/import_diagnostics")
                    .map(Vec::<Diagnostic>::deserialize)
                    .transpose()
                    .map_err(invalid)?
                    .unwrap_or_default()
            } else {
                let messages = snapshot
                    .pointer("/metadata/import_warnings")
                    .map(Vec::<String>::deserialize)
                    .transpose()
                    .map_err(invalid)?
                    .unwrap_or_default();
                import_notices(kind, &messages)
            };
            let data = pdf_renderer::render_until(&snapshot, kind.as_str(), deadline, request_id)
                .map_err(|msg| Diagnostic::new(Rendering, "pdf", "print", msg))?;
            Ok(Output {
                data,
                diagnostics: report(warnings),
            })
        })
        .await
        .map_err(worker)?
    })
    .await
}

async fn dispatch(
    content: String,
    kind: DocumentType,
    format: ExportFormat,
    sheet_id: Option<Uuid>,
    resources: Option<Resources<'_>>,
) -> Result<Output<Vec<u8>>, Diagnostic> {
    use ExportFormat::*;
    if sheet_id.is_some() && format != Csv {
        return Err(csv_options());
    }
    if !kind.exports().server.contains(&format.extension()) {
        return Err(unsupported());
    }
    if format == Json {
        return Ok(Output::clean(content.into_bytes()));
    }
    if matches!(format, Pdf | Html) {
        return print(
            content,
            (format == Html).then_some(WriterOutput::Html),
            kind,
            resources,
        )
        .await;
    }
    run_export_worker(&EXPORT_WORKERS, move || {
        let invalid = |e| invalid_model(kind,e);
        let encode = |msg: String| Diagnostic::new(Encoding, format.extension(), "encode", msg);
        let mut warnings;
        let data = match (kind, format) {
            (DocumentType::Writer, _) => {
                let mut doc: syntra_doc_engine::WriterDocument =
                    serde_json::from_str(&content).map_err(invalid)?;
                match format {
                    Docx => {
                        warnings = std::mem::take(&mut doc.metadata.import_diagnostics);
                        syntra_export::docx::writer_to_docx(&doc).map_err(encode)?
                    }
                    Markdown | PlainText => {
                        warnings = text_warnings(&mut doc);
                        syntra_export::writer_to_text(doc, format, syntra_doc_engine::writer::ReviewDecision::Accept)
                            .map_err(encode)?.into_bytes()
                    }
                    _ => return Err(unsupported()),
                }
            }
            (DocumentType::Calc, Csv | Xlsx) => {
                let mut book: syntra_doc_engine::Workbook =
                    serde_json::from_str(&content).map_err(invalid)?;
                warnings = import_notices(kind, &book.metadata.import_warnings);
                book.recalculate();
                if format == Xlsx {
                    let (bytes, stats) = syntra_export::xlsx::workbook_to_xlsx_with_stats(&book).map_err(encode)?;
                    if let Some((sheet, row)) = stats.first_hidden_overlap {
                        warnings.insert(0, Diagnostic::new(
                            Approximation,
                            &format!("xl/worksheets/sheet{sheet}.xml"),
                            format!("row[{row}]"),
                            format!("{} manually hidden row(s) also excluded by filters. XLSX records only one hidden flag. Clearing filters after reopening may reveal these rows.", stats.overlapping_hidden_rows),
                        ));
                    }
                    bytes
                } else {
                    let sheet = if let Some(id) = sheet_id {
                        let mut matches = book.sheets.iter().filter(|s| s.id == id);
                        let sheet = matches.next().ok_or_else(|| {
                            Diagnostic::new(
                                MissingSheet,
                                "workbook",
                                id.to_string(),
                                "CSV worksheet not found",
                            )
                        })?;
                        if matches.next().is_some() {
                            return Err(Diagnostic::new(
                                AmbiguousSheet,
                                "workbook",
                                id.to_string(),
                                "Ambiguous CSV worksheet ID",
                            ));
                        }
                        sheet
                    } else {
                        warnings.insert(
                            0,
                            Diagnostic::new(FirstWorksheet, "workbook", "sheets", FIRST_SHEET),
                        );
                        book.sheets
                            .iter()
                            .find(|sheet| sheet.is_visible())
                            .ok_or_else(|| {
                                Diagnostic::new(
                                    MissingSheet,
                                    "workbook",
                                    "sheets",
                                    "CSV requires a visible worksheet",
                                )
                            })?
                    };
                    syntra_export::csv::sheet_to_csv(sheet)
                        .map_err(|e| {
                            let category = match e {
                                syntra_export::csv::CsvError::DenseOutput { .. } => ResourceLimit,
                                syntra_export::csv::CsvError::Syntax { .. } => Encoding,
                            };
                            Diagnostic::new(
                                category,
                                "workbook",
                                sheet.id.to_string(),
                                e.to_string(),
                            )
                        })?
                        .into_bytes()
                }
            }
            (DocumentType::Slides, Pptx) => {
                let slides: syntra_doc_engine::Presentation =
                    serde_json::from_str(&content).map_err(invalid)?;
                warnings = import_notices(kind, &slides.metadata.import_warnings);
                syntra_export::pptx::presentation_to_pptx(&slides).map_err(encode)?
            }
            _ => return Err(unsupported()),
        };
        Ok(Output {
            data,
            diagnostics: report(warnings),
        })
    })
    .await
    .map_err(worker)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pdf_deadline_includes_queue_and_never_abandons_worker_capacity() {
        use std::time::Duration;
        static POOL: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let (ready, started) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let deadline = Instant::now() + Duration::from_millis(250);
        let task = tokio::spawn(until_print_deadline("pdf", deadline, async move {
            run_export_worker(&POOL, move || {
                ready.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
                "late"
            })
            .await
            .map_err(worker)
        }));
        started.await.unwrap();
        let result = task.await.unwrap().unwrap_err();
        assert_eq!(result.category, Rendering);
        assert!(Instant::now() >= deadline);
        assert_eq!(POOL.available_permits(), 0);

        let queued =
            until_print_deadline("html", Instant::now() + Duration::from_millis(50), async {
                run_export_worker(&POOL, || panic!("queued print started after timeout"))
                    .await
                    .map_err(worker)
            })
            .await;
        assert_eq!(queued.unwrap_err().category, Rendering);
        release.send(()).unwrap();
        let restored =
            tokio::time::timeout(Duration::from_secs(5), run_export_worker(&POOL, || 42))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(restored, 42);
        let expired: Result<(), _> = until_print_deadline("html", Instant::now(), async {
            panic!("expired print was polled")
        })
        .await;
        assert_eq!(expired.unwrap_err().category, Rendering);
    }

    #[tokio::test]
    async fn xlsx_reports_only_rows_hidden_both_manually_and_by_filter() {
        let mut book = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
            "../../../../export/tests/fixtures/filtered.xlsx"
        ))
        .unwrap();
        for overlap in [false, true] {
            if overlap {
                book.sheets[0].hidden_rows.extend([3, 8]);
            }
            let output = export_content(
                serde_json::to_string(&book).unwrap(),
                DocumentType::Calc,
                ExportFormat::Xlsx,
                None,
            )
            .await
            .unwrap();
            assert_eq!(output.diagnostics.len(), usize::from(overlap));
            if let Some(warning) = output.diagnostics.first() {
                assert_eq!(warning.category, Approximation);
                assert_eq!(warning.part, "xl/worksheets/sheet1.xml");
                assert_eq!(warning.location, "row[4]");
                assert!(warning.message.starts_with("2 manually hidden"));
            }
            // Both source states must produce the same initial visibility.
            // Only the native document can remember both reasons for a row.
            let mut reopened = syntra_export::xlsx::xlsx_to_workbook(&output.data).unwrap();
            let sheet = &mut reopened.sheets[0];
            let mask = sheet.filter_mask(false);
            assert!(mask.hidden_rows().eq([3, 4, 8]));
            assert!(
                (0..11)
                    .filter(|r| mask.hidden(*r) || sheet.hidden_rows.contains(r))
                    .eq([3, 4, 5, 8, 10])
            );
            sheet.auto_filter = None;
            assert!(sheet.hidden_rows.iter().copied().eq([5, 10]));
            let revealed = book.sheets[0]
                .hidden_rows
                .difference(&sheet.hidden_rows)
                .copied()
                .collect::<Vec<_>>();
            assert_eq!(revealed, if overlap { vec![3, 8] } else { vec![] });
        }
    }

    #[test]
    fn reports_are_bounded_and_preserve_unicode_without_raw_header_text() {
        let warnings = (0..50)
            .map(|i| {
                Diagnostic::new(
                    Omission,
                    "word/document.xml",
                    format!("p[{i}]"),
                    "中文\r\n".repeat(35),
                )
            })
            .collect();
        let report = report(warnings);
        assert_eq!(report.last().unwrap().location, "diagnostics");
        let mut response = Response::new();
        headers(&mut response, &report);
        let value = &response.headers()["x-syntra-diagnostics"];
        assert!(value.len() < 4096);
        let decoded: Vec<Diagnostic> =
            serde_json::from_slice(&STANDARD.decode(value.as_bytes()).unwrap()).unwrap();
        assert_eq!(decoded, report);
    }
}
