use syntra_doc_engine::writer::ReviewDecision::{Accept, Reject};
use syntra_export::{
    ExportFormat::{Html, Markdown, PlainText},
    docx::docx_to_writer,
    writer_to_text,
};

#[test]
fn inline_changes_and_breaks_are_resolved_before_text_rendering() {
    let mixed = docx_to_writer(include_bytes!("fixtures/review-mixed.docx")).unwrap();
    let transitions = docx_to_writer(include_bytes!("fixtures/review-transitions.docx")).unwrap();
    for format in [PlainText, Html, Markdown] {
        for (view, visible, hidden, joined, separate) in [
            (Accept, "final", "draft", "IntroFirst", "LeadSolo"),
            (Reject, "draft", "final", "LeadSolo", "IntroFirst"),
        ] {
            let text = writer_to_text(mixed.clone(), format, view).unwrap();
            assert!(text.contains(visible) && !text.contains(hidden), "{text}");
            let text = writer_to_text(transitions.clone(), format, view).unwrap();
            assert!(text.contains(joined) && !text.contains(separate), "{text}");
        }
    }
}

#[test]
fn table_and_list_boundaries_follow_the_selected_view() {
    let doc = docx_to_writer(include_bytes!("fixtures/review-boundaries.docx")).unwrap();
    let text = writer_to_text(doc.clone(), PlainText, Accept).unwrap();
    assert_eq!(
        text,
        "AlphaBeta\nGamma\nNorthEast\tSouth\nWest\n1.\tParentChild\n  1.\tSibling\n2.\tNext\n  1.\tLeaf\n3.\tLast\nEnd"
    );
    let text = writer_to_text(doc, PlainText, Reject).unwrap();
    assert_eq!(
        text,
        "Alpha\nBetaGamma\nNorth\nEast\tSouthWest\n1.\tParent\n  1.\tChild\n  2.\tSiblingNext\n  3.\tLeaf\n2.\tLast\nEnd"
    );
}

#[test]
fn a_stale_revision_must_not_export_a_guess() {
    let mut doc = docx_to_writer(include_bytes!("fixtures/review-mixed.docx")).unwrap();
    doc.professional.revisions[0].block_index = doc.body.len() + 1;
    for format in [PlainText, Html, Markdown] {
        assert!(writer_to_text(doc.clone(), format, Accept).is_err());
        assert!(writer_to_text(doc.clone(), format, Reject).is_err());
    }
}

#[test]
fn html_page_containers_only_wrap_pages_with_paper_relative_drawings() {
    let export =
        |source: &[u8]| writer_to_text(docx_to_writer(source).unwrap(), Html, Accept).unwrap();
    let normal = export(include_bytes!("fixtures/writer-pictures.docx"));
    let body = normal.split_once("<body>").unwrap().1.trim_start();
    // Imported paragraph spacing may require inline styles. The paragraph
    // itself must remain the first node, without a synthetic page wrapper.
    let (tag, text) = body.split_once('>').unwrap();
    assert!(tag.starts_with("<p style=") && tag.contains("line-height:"));
    assert!(text.starts_with("LeftText"));
    assert!(!body.contains("class=\"writer-sheet\""));
    let mixed = export(include_bytes!("fixtures/writer-anchors.docx"));
    assert_eq!(mixed.matches("class=\"writer-sheet\"").count(), 12);
    let before_title = mixed.split_once(">SquareTitle</p>").unwrap().0;
    assert!(
        before_title
            .rsplit_once("</div>")
            .unwrap()
            .1
            .starts_with("<p ")
    );
    assert_eq!(mixed.matches(" data-page-anchor ").count(), 13);
}

#[test]
fn html_requires_measurement_only_when_fields_depend_on_physical_pages() {
    use syntra_doc_engine::writer::{Block, FieldRun, PageField, WriterDocument};
    let mut doc = WriterDocument::default();
    doc.add_paragraph("Before");
    doc.professional.first_section.page_number_start = Some(7);
    let html =
        syntra_export::writer_to_html(doc.clone(), Accept, |_| panic!("unneeded print")).unwrap();
    assert!(html.contains("Before"));
    doc.add_paragraph(syntra_doc_engine::writer::OBJECT);
    let Block::Paragraph(p) = &mut doc.body[1] else {
        unreachable!()
    };
    p.runs[0].field = Some(Box::new(FieldRun::Field {
        kind: PageField::Page,
        format: None,
    }));
    assert!(
        writer_to_text(doc.clone(), Html, Accept)
            .unwrap_err()
            .contains("layout renderer")
    );
    let error = syntra_export::writer_to_html(doc, Accept, |_| Err("measurement failed".into()));
    assert_eq!(error.unwrap_err(), "measurement failed");
}
