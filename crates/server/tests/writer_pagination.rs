//! Render with the production sandbox and verify independently with PyMuPDF.
use std::{fs, path::PathBuf};
use syntra_export::docx::{docx_to_writer, docx_to_writer_with_defaults, writer_to_docx};

#[tokio::test]
#[ignore = "needs Chrome and writer_pagination.py fixtures in SYNTRA_OFFICE_OUTPUT"]
async fn writer_natural_pagination_and_mixed_anchors() {
    let subscriber = tracing_subscriber::fmt()
        .with_test_writer()
        .with_ansi(false)
        .finish();
    // Match the server's bounded cleanup path. The runtime joins pending
    // browser waits on shutdown, including their process timing logs.
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let dir = PathBuf::from(std::env::var_os("SYNTRA_OFFICE_OUTPUT").unwrap());
    fs::write(dir.join("pagination.pid"), std::process::id().to_string()).unwrap();
    let render = |name: &str, document: &syntra_doc_engine::WriterDocument| {
        let _span = tracing::info_span!("pagination", fixture = name).entered();
        let bytes =
            syntra_server::services::pdf_renderer::render(&serde_json::json!(document), "writer")
                .unwrap();
        fs::write(dir.join(format!("{name}.pdf")), bytes).unwrap();
    };
    let manual = include_bytes!("../../export/tests/fixtures/writer-anchors.docx");
    render("manual", &docx_to_writer(manual).unwrap());
    let cases: std::collections::BTreeMap<String, usize> =
        serde_json::from_str(include_str!("../../../tests/office/writer-pagination.json")).unwrap();
    let pairs = cases.iter().filter_map(|(name, &remove)| {
        let source = name.strip_suffix("-edited")?;
        assert_eq!(cases[source], 0);
        assert!(remove > 0);
        Some((source, name.as_str(), remove))
    });
    for (source, edited, remove) in pairs.chain([
        ("page-notes", "moved-notes", cases["moved-notes"]),
        ("flow", "reflow", 12),
    ]) {
        let bytes = fs::read(dir.join(format!("{source}.docx"))).unwrap();
        let mut doc = if source == "folio-fallback" {
            docx_to_writer_with_defaults(
                &bytes,
                syntra_doc_engine::writer::FieldSymbols {
                    decimal: Some(','),
                    list: Some(';'),
                },
            )
        } else {
            docx_to_writer(&bytes)
        }
        .unwrap();
        if source == "flow" {
            assert_eq!(doc.body.len(), 34);
        }
        render(source, &doc);
        for _ in 0..remove {
            doc.remove_block(0).unwrap();
        }
        if source == "folios" {
            assert_eq!(doc.professional.sections.len(), 2);
            doc.professional.sections[0].layout.page_number_start = Some(31);
        }
        if source == "mixed" {
            doc.insert_block(35, syntra_doc_engine::writer::Block::PageBreak);
        }
        let bytes = writer_to_docx(&doc).unwrap();
        fs::write(dir.join(format!("{edited}.docx")), &bytes).unwrap();
        render(edited, &docx_to_writer(&bytes).unwrap());
        if source == "continued" {
            // Move the short note beside the long one, retaining its ID.
            use syntra_doc_engine::writer::{Block, TextRun};
            let [Block::Paragraph(second), Block::Paragraph(last)] = &mut doc.body[12..14] else {
                panic!("missing reference paragraphs")
            };
            let pos = last.runs.iter().position(|r| r.note.is_some()).unwrap();
            second.runs.push(TextRun::plain(" and "));
            second.runs.push(last.runs.remove(pos));
            render("adjacent", &doc);
        }
    }
    for name in ["chain", "crowded", "stress", "wrapped", "note-grid-last"] {
        let doc = docx_to_writer(&fs::read(dir.join(format!("{name}.docx"))).unwrap()).unwrap();
        render(name, &doc);
    }
}
