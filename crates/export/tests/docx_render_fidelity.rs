use std::io::{Cursor, Read, Write};
use syntra_doc_engine::writer::{Alignment, Block, WriterDocument};
use syntra_export::{
    docx::{docx_to_writer, writer_to_docx},
    pdf::document_to_print_html,
};

mod support;

#[test]
fn preferred_width_is_independent_of_the_grid_and_historical_properties() {
    use syntra_doc_engine::writer::table::{Layout, Sizing, Width};
    let source = include_bytes!("fixtures/render-audit.docx");
    let old = r#"<w:tblW w:type="auto" w:w="0"/>"#;
    for (kind, value, expected, css) in [
        ("dxa", "3in", Width::Twips(4320), "216pt"),
        ("pct", "62.5%", Width::Percent50(3125), "62.5%"),
        ("pct", "2450", Width::Percent50(2450), "49%"),
        ("nil", "0", Width::Nil, "630."),
        ("auto", "0", Width::Auto, "630."),
    ] {
        let bytes = support::change(
            source,
            old,
            &format!(r#"<w:tblW w:type="{kind}" w:w="{value}"/>"#),
        );
        let bytes = support::change(
            &bytes,
            r#"<w:tblLayout w:type="fixed"/>"#,
            r#"<w:tblLayout w:type="autofit"/><w:tblPrChange w:id="7" w:author="A"><w:tblPr><w:tblW w:w="1200" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr></w:tblPrChange>"#,
        );
        let document = docx_to_writer(&bytes).unwrap();
        let reopened = docx_to_writer(&writer_to_docx(&document).unwrap()).unwrap();
        for doc in [&document, &reopened] {
            let table = doc
                .body
                .iter()
                .find_map(|block| match block {
                    Block::Table(table) => Some(table),
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                table.sizing,
                Sizing {
                    width: Some(expected),
                    layout: Some(Layout::Autofit)
                }
            );
            assert_eq!(table.column_widths, [3154. / 15.; 3]);
            let mut html = String::new();
            syntra_print::writer_table_html(table, &mut html, |_, _| Ok::<_, ()>(())).unwrap();
            assert!(html.contains(&format!("width:{css}")), "{kind}: {html}");
            assert!(html.contains("table-layout:auto"));
        }
    }
    for (kind, value) in [
        ("pct", "3e5%"),
        ("pct", "-1"),
        ("dxa", "-4pt"),
        ("dxa", "NaN"),
        ("px", "99"),
    ] {
        let bytes = support::change(
            source,
            old,
            &format!(r#"<w:tblW w:type="{kind}" w:w="{value}"/>"#),
        );
        assert!(docx_to_writer(&bytes).is_err(), "{value}");
    }
}

fn fixture() -> WriterDocument {
    docx_to_writer(include_bytes!("fixtures/render-audit.docx")).unwrap()
}

fn check_layout(document: &WriterDocument) {
    let table = document
        .body
        .iter()
        .find_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        table.sizing.layout,
        Some(syntra_doc_engine::writer::table::Layout::Fixed)
    );
    assert_eq!(table.column_widths.len(), 3);
    assert!(table.column_widths.iter().all(|width| *width > 0.));
    assert_eq!(table.rows[0].cells.len(), 1);
    assert_eq!(table.rows[0].cells[0].col_span, 3);
    assert_eq!(
        table.rows[0].cells[0].background_color.as_deref(),
        Some("#1E3A5F")
    );
    assert_eq!(table.rows[2].cells[0].row_span, 2);
    assert_eq!(
        table.rows[3].cells.len(),
        2,
        "vertical continuation must not create a phantom cell"
    );
    assert!(
        document
            .body
            .iter()
            .any(|block| matches!(block, Block::PageBreak))
    );
    let image = document
        .body
        .iter()
        .find_map(|block| match block {
            Block::Paragraph(p) => p
                .runs
                .iter()
                .find_map(|r| r.picture.as_ref().map(|p| &p.image)),
            _ => None,
        })
        .unwrap();
    assert_eq!(image.alignment, Alignment::Center);
    assert!((image.width.unwrap() - 460.8).abs() < 0.1);
    use syntra_doc_engine::writer::{FieldRun, PageField};
    let first = &document.professional.first_section;
    let header = first.header.as_ref().unwrap();
    let footer = first.footer.as_ref().unwrap();
    let literal = |line: &syntra_doc_engine::writer::RunningText| {
        line.paragraphs[0]
            .runs
            .iter()
            .filter_map(|r| match &r.value {
                FieldRun::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<String>()
    };
    assert!(literal(header).contains("Office rendering audit"));
    assert!(literal(footer).contains("Synthetic fixture"));
    assert_eq!(header.paragraphs[0].format.alignment, Some(Alignment::Left));
    assert_eq!(
        footer.paragraphs[0].format.alignment,
        Some(Alignment::Right)
    );
    assert!(footer.paragraphs[0].runs.iter().any(|r| matches!(
        &r.value,
        FieldRun::Field {
            kind: PageField::Page,
            ..
        }
    )));
    let list = document
        .body
        .iter()
        .find_map(|block| match block {
            Block::List(list) => Some(list),
            _ => None,
        })
        .unwrap();
    let layout = list.items[0]
        .layout
        .as_ref()
        .expect("list paragraph layout");
    assert_eq!(layout.spacing.after, 6.);
    assert!((layout.spacing.line_height - 1.2).abs() < 0.001);
    assert_eq!(layout.format.contextual_spacing, Some(true));
    assert_eq!(layout.format.start_indent_pt, Some(18.));
    assert_eq!(layout.format.first_line_indent_pt, Some(-18.));
    assert_eq!(layout.format.numbering_label.as_deref(), Some("1."));
    assert_eq!(layout.label_font_family.as_deref(), Some("Times New Roman"));
    assert_eq!(layout.label_font_size, Some(12.));
    assert!(document.professional.font_metrics.contains_key("simsun"));
    let body = document
        .body
        .iter()
        .find_map(|block| match block {
            Block::Paragraph(p) if p.runs.iter().any(|run| run.text.starts_with("本文用于")) => {
                Some(p)
            }
            _ => None,
        })
        .unwrap();
    let format = document
        .professional
        .paragraph_formats
        .iter()
        .find(|format| format.block_id == body.id);
    assert_eq!(
        syntra_doc_engine::writer::office_line_box(
            &body.runs,
            body.spacing,
            format,
            &document.professional.font_metrics
        )
        .unwrap()
        .line_height_pt,
        20.25
    );
    let mixed = document
        .body
        .iter()
        .find_map(|block| match block {
            Block::Paragraph(p) if p.runs.iter().any(|r| r.text.contains("Times New Roman")) => {
                Some(p)
            }
            _ => None,
        })
        .unwrap();
    assert!(
        mixed
            .runs
            .iter()
            .any(|run| run.text.contains("Times New Roman")
                && run.font_family.as_deref() == Some("Times New Roman"))
    );
    assert!(
        mixed.runs.iter().any(
            |run| run.text.contains("普通宋体") && run.font_family.as_deref() == Some("SimSun")
        )
    );
}

#[test]
fn independent_docx_retains_tables_page_breaks_pictures_fields_and_script_fonts() {
    check_layout(&fixture());
}

#[test]
fn imported_layout_survives_an_office_download_round_trip() {
    let bytes = writer_to_docx(&fixture()).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let marker_properties = xml
        .split("</w:pPr>")
        .find(|properties| properties.contains("<w:numPr>"))
        .unwrap()
        .rsplit("<w:pPr>")
        .next()
        .unwrap();
    assert!(
        marker_properties
            .contains("<w:rFonts w:ascii=\"Times New Roman\" w:hAnsi=\"Times New Roman\"/>")
    );
    assert!(marker_properties.contains("<w:sz w:val=\"24\"/>"));
    check_layout(&docx_to_writer(&bytes).unwrap());
}

#[test]
fn printable_html_contains_the_imported_layout_including_page_furniture() {
    let printable =
        document_to_print_html(&serde_json::to_value(fixture()).unwrap(), "writer").unwrap();
    assert!(printable.html.contains("colspan=\"3\""));
    assert!(printable.html.contains("rowspan=\"2\""));
    assert!(printable.html.contains("background:#1E3A5F"));
    assert!(
        printable
            .html
            .contains("<div class=\"writer-page-break\"></div>")
    );
    let paragraph = printable
        .html
        .split("</p>")
        .find(|p| p.contains("<img "))
        .unwrap();
    assert!(paragraph.contains("text-align:center"));
    assert!(paragraph.contains("width:460.8px;"));
    assert!(paragraph.contains("vertical-align:baseline"));
    assert!(
        printable
            .html
            .contains("@top-left{content:'Office rendering audit")
    );
    assert!(printable.html.contains("@bottom-right{content:"));
    assert!(printable.html.contains("Synthetic fixture"));
    assert!(printable.html.contains("counter(page)"));
    assert!(printable.html.contains("Times New Roman"));
    assert!(printable.html.contains("padding-left:0;margin:0"));
    assert!(printable.html.contains("text-indent:-18pt"));
    assert!(printable.html.contains("--advance:max(18pt,"));
    assert!(
        printable
            .html
            .contains(".writer-page-break+*{margin-top:0!important}")
    );
}

#[test]
fn older_native_list_items_without_layout_keep_their_default_behavior() {
    let item: syntra_doc_engine::writer::ListItem =
        serde_json::from_value(serde_json::json!({"runs":[{"text":"Old list"}],"children":[]}))
            .unwrap();
    assert!(item.layout.is_none());
}

#[test]
fn office_line_boxes_keep_superscript_and_subscript_run_semantics() {
    let mut document = fixture();
    document.body = vec![Block::Paragraph(syntra_doc_engine::writer::Paragraph {
        id: uuid::Uuid::new_v4(),
        alignment: Alignment::Left,
        spacing: Default::default(),
        runs: vec![
            syntra_doc_engine::writer::TextRun {
                text: "SUP".into(),
                font_family: Some("SimSun".into()),
                font_size: Some(12.),
                superscript: true,
                ..Default::default()
            },
            syntra_doc_engine::writer::TextRun {
                text: "SUB".into(),
                font_family: Some("SimSun".into()),
                font_size: Some(12.),
                subscript: true,
                ..Default::default()
            },
        ],
    })];
    let html = document_to_print_html(&serde_json::to_value(document).unwrap(), "writer")
        .unwrap()
        .html;
    for (text, alignment) in [("SUP", "super"), ("SUB", "sub")] {
        let end = html.find(&format!(">{text}</span>")).unwrap();
        let start = html[..end].rfind("<span ").unwrap();
        assert!(html[start..end].contains(&format!("vertical-align:{alignment}")));
        assert!(!html[start..end].contains("position:relative"));
    }
}

#[test]
fn default_header_and_footer_follow_relationships_after_part_rename() {
    let mut source =
        zip::ZipArchive::new(Cursor::new(include_bytes!("fixtures/render-audit.docx"))).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..source.len() {
        let mut file = source.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut data = Vec::new();
        file.read_to_end(&mut data).unwrap();
        let rename = |name: &str| {
            name.replace("header1.xml", "furniture/letterhead.xml")
                .replace("footer1.xml", "furniture/folio.xml")
        };
        if name == "word/_rels/document.xml.rels" || name == "[Content_Types].xml" {
            data = rename(std::str::from_utf8(&data).unwrap()).into_bytes();
        }
        if name == "word/document.xml" {
            let xml = std::str::from_utf8(&data).unwrap();
            let start = xml.find("<w:headerReference ").unwrap();
            let end = start + xml[start..].find("/>").unwrap() + 2;
            let first = xml[start..end].replace("\"default\"", "\"first\"");
            data = format!("{}{first}{}", &xml[..start], &xml[start..]).into_bytes();
        }
        out.start_file(rename(&name), zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&data).unwrap();
    }
    let document = docx_to_writer(&out.finish().unwrap().into_inner()).unwrap();
    let reopened = docx_to_writer(&writer_to_docx(&document).unwrap()).unwrap();
    for copy in [&document, &reopened] {
        assert!(copy.metadata.import_diagnostics.is_empty());
        let first = &copy.professional.first_section;
        assert_eq!(first.first_header, first.header);
        check_layout(copy);
    }
}

#[test]
fn a_page_break_inside_a_run_keeps_text_on_each_side() {
    let mut input =
        zip::ZipArchive::new(Cursor::new(include_bytes!("fixtures/render-audit.docx"))).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..input.len() {
        let mut file = input.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        if name == "word/document.xml" {
            let text = String::from_utf8(bytes).unwrap();
            assert!(text.contains("<w:br w:type=\"page\"/>"));
            bytes = text
                .replace(
                    "<w:br w:type=\"page\"/>",
                    "<w:t>BeforeBreak</w:t><w:br w:type=\"page\"/><w:t>AfterBreak</w:t>",
                )
                .into_bytes();
        }
        output
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        output.write_all(&bytes).unwrap();
    }
    let bytes = output.finish().unwrap().into_inner();
    let document = docx_to_writer(&bytes).unwrap();
    let index = document
        .body
        .iter()
        .position(|block| matches!(block, Block::PageBreak))
        .unwrap();
    let text = |block: &Block| match block {
        Block::Paragraph(p) => p
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        _ => String::new(),
    };
    assert_eq!(text(&document.body[index - 1]), "BeforeBreak");
    assert_eq!(text(&document.body[index + 1]), "AfterBreak");
}
