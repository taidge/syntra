//! Print each isolated DOCX probe before and after a native round trip.
//! The Python caller checks both PDFs and the saved package independently.
use std::{fs, path::PathBuf};
use syntra_export::docx::{docx_to_writer, writer_to_docx};
use syntra_server::services::pdf_renderer::render;

#[tokio::test]
#[ignore = "requires Chrome and DOCX probes in SYNTRA_OFFICE_OUTPUT"]
async fn print_docx_probes() {
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_test_writer()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .finish(),
    )
    .unwrap();
    let root = PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap());
    let dir = root.join("syntra");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("probe.pid"), std::process::id().to_string()).unwrap();
    let mut names = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".docx"))
        .collect::<Vec<_>>();
    names.sort();
    assert!(!names.is_empty());
    for name in names {
        let doc = docx_to_writer(&fs::read(root.join(&name)).unwrap()).unwrap();
        let saved = writer_to_docx(&doc).unwrap();
        let reopened = docx_to_writer(&saved).unwrap();
        fs::write(dir.join(&name), saved).unwrap();
        let stem = name.trim_end_matches(".docx");
        for (phase, model) in [("original", doc), ("reopened", reopened)] {
            let _span = tracing::info_span!("print_probe", fixture = stem, phase).entered();
            let content = serde_json::json!(model);
            let start = std::time::Instant::now();
            let result = render(&content, "writer");
            tracing::info!(
                elapsed_ms = start.elapsed().as_millis() as u64,
                "PDF render finished"
            );
            let pdf = result.unwrap();
            fs::write(dir.join(format!("{stem}-{phase}.pdf")), pdf).unwrap();
        }
    }
}
