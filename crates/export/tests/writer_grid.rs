mod support;
use syntra_doc_engine::writer::{Block, CellVerticalAlignment, Table};
use syntra_export::{
    docx::{docx_to_writer, writer_to_docx},
    pdf::document_to_print_html,
};

const SOURCE: &[u8] = include_bytes!("fixtures/writer-grid.docx");

fn check_table(table: &Table) {
    assert_eq!(table.grid().unwrap().columns, 4);
    assert_eq!(table.repeating_rows(), 1);
    assert_eq!(table.rows.len(), 6);
    assert_eq!(
        table.rows.iter().map(|r| r.cells.len()).collect::<Vec<_>>(),
        [1, 1, 2, 1, 1, 1]
    );
    assert_eq!(
        table
            .rows
            .iter()
            .map(|r| r.keep_together)
            .collect::<Vec<_>>(),
        [true, false, false, false, true, false]
    );
    let owner = &table.rows[1].cells[0];
    assert_eq!(
        (table.rows[1].grid_before, table.rows[1].grid_after),
        (1, 1)
    );
    assert_eq!((owner.col_span, owner.row_span), (2, 2));
    let layout = owner.layout.as_ref().unwrap();
    assert!(matches!(
        layout.vertical_alignment,
        CellVerticalAlignment::Center
    ));
    assert_eq!(layout.padding, [Some(3.), Some(5.), Some(4.), Some(0.)]);
    assert_eq!(
        table.rows[2].cells[0].layout.as_ref().unwrap().padding,
        [Some(3.), Some(5.), Some(4.), Some(7.)]
    );
    let Block::Table(nested) = &owner.blocks[1] else {
        panic!("lost nested table")
    };
    let Block::Paragraph(p) = &nested.rows[0].cells[1].blocks[0] else {
        panic!("lost link")
    };
    assert_eq!(
        p.runs[0].link.as_deref(),
        Some("https://example.org/grid?a=1&b=2")
    );
}

#[test]
fn edited_nested_grid_retains_logical_addresses_and_pagination() {
    let mut doc = docx_to_writer(SOURCE).unwrap();
    let Block::Table(table) = &mut doc.body[0] else {
        panic!("table")
    };
    check_table(table);
    table.rows[1].cells[0].background_color = Some("#99CCFF".into());
    let Block::Paragraph(p) = &mut table.rows[3].cells[0].blocks[0] else {
        panic!("edit")
    };
    p.runs[0].text.push('!');
    for _ in 0..2 {
        let bytes = writer_to_docx(&doc).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let xml = std::io::read_to_string(zip.by_name("word/document.xml").unwrap()).unwrap();
        assert!(!xml.contains(r#"<w:gridSpan w:val="1"/>"#));
        assert_eq!(
            xml.matches(r#"<w:gridSpan w:val="2"/><w:vMerge"#).count(),
            2
        );
        let fill = r#"<w:shd w:val="clear" w:fill="99CCFF"/>"#;
        assert_eq!(xml.matches(fill).count(), 2);
        let margins = xml
            .split_once(&format!("<w:vMerge/>{fill}<w:tcMar>"))
            .unwrap()
            .1;
        let margins = margins.split_once("</w:tcMar>").unwrap().0;
        assert!(margins.contains(r#"<w:left w:w="0" w:type="dxa"/>"#));
        assert!(margins.contains(r#"<w:right w:w="100" w:type="dxa"/>"#));
        doc = docx_to_writer(&bytes).unwrap();
        let Block::Table(table) = &doc.body[0] else {
            panic!("table")
        };
        check_table(table);
        assert!(doc.to_plain_text().contains("EditHere!"));
        let html = document_to_print_html(&serde_json::to_value(&doc).unwrap(), "writer")
            .unwrap()
            .html;
        assert_eq!(html.matches("<thead>").count(), 1);
        assert_eq!(html.matches("aria-hidden=\"true\"").count(), 3);
        assert_eq!(html.matches("<tr style=\"break-inside:avoid\">").count(), 2);
    }
}

#[test]
fn invalid_docx_merges_cannot_hide_content_or_change_ownership() {
    for (old, new, reason) in [
        ("<w:vMerge w:val=\"restart\"/>", "", "orphan"),
        (
            "<w:gridSpan w:val=\"2\"/><w:vMerge/>",
            "<w:vMerge/>",
            "inconsistent",
        ),
        (
            "<w:vMerge/></w:tcPr><w:p/>",
            "<w:vMerge/></w:tcPr><w:p><w:r><w:t>lost</w:t></w:r></w:p>",
            "contains content",
        ),
        (
            "<w:gridAfter w:val=\"1\"/>",
            "<w:gridAfter w:val=\"10001\"/>",
            "gridAfter",
        ),
        (
            "<w:gridSpan w:val=\"3\"/></w:tcPr><w:p>",
            "<w:gridSpan w:val=\"0\"/></w:tcPr><w:p>",
            "gridSpan",
        ),
    ] {
        let error = docx_to_writer(&support::change(SOURCE, old, new)).unwrap_err();
        assert!(error.message.contains(reason), "{error:?}");
        assert_eq!(error.part, "word/document.xml");
    }
}

#[test]
fn native_grid_rejects_overlaps_gaps_and_rows_past_the_end() {
    for defect in 0..3 {
        let mut doc = docx_to_writer(SOURCE).unwrap();
        let Block::Table(table) = &mut doc.body[0] else {
            panic!("table")
        };
        match defect {
            0 => table.rows[2].cells[0].col_span = 2,
            1 => table.rows[2].cells.clear(),
            _ => table.rows[1].cells[0].row_span = 7,
        }
        assert!(table.grid().is_err());
        assert!(writer_to_docx(&doc).is_err());
    }
}
