mod support;

use syntra_doc_engine::writer::{
    Block, TextColumns, writer_content_with_text, writer_editable_text,
};
use syntra_export::{
    ExportFormat,
    docx::{docx_to_writer, writer_to_docx},
    pdf::document_to_print_html,
    writer_to_text,
};

const SOURCE: &[u8] = include_bytes!("fixtures/writer-columns.docx");

#[test]
fn section_columns_and_inline_breaks_survive_edits_and_repeated_saves() {
    let mut doc = docx_to_writer(SOURCE).unwrap();
    let Some(TextColumns::Equal {
        count,
        gap,
        separator,
    }) = &mut doc.professional.first_section.columns
    else {
        panic!()
    };
    assert_eq!((*count, *gap, *separator), (2, 480, true));
    *gap = 720;
    assert_eq!(doc.find_replace("West", "West!"), 1);
    let sections: Vec<_> = doc
        .professional
        .sections
        .iter()
        .map(|s| s.start_block)
        .collect();
    assert_eq!(sections.len(), 2);
    for _ in 0..2 {
        let saved = writer_to_docx(&doc).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
        let xml = std::io::read_to_string(zip.by_name("word/document.xml").unwrap()).unwrap();
        assert_eq!(
            xml.matches(r#"<w:p><w:r><w:br w:type="column"/></w:r></w:p>"#)
                .count(),
            0
        );
        doc = docx_to_writer(&saved).unwrap();
        assert_eq!(
            doc.body
                .iter()
                .filter(|b| matches!(b, Block::ColumnBreak { standalone: false }))
                .count(),
            4
        );
        assert!(
            !doc.metadata
                .import_diagnostics
                .iter()
                .any(|d| d.location == "sectPr[3]/cols")
        );
        let [second, third] = doc.professional.sections.as_slice() else {
            panic!()
        };
        assert_eq!(sections, [second.start_block, third.start_block]);
        assert_eq!(
            second.layout.columns,
            Some(TextColumns::Equal {
                count: 3,
                gap: 240,
                separator: false
            })
        );
        let Some(TextColumns::Explicit { columns, .. }) = &third.layout.columns else {
            panic!()
        };
        assert_eq!(
            columns.iter().map(|c| (c.width, c.gap)).collect::<Vec<_>>(),
            [(3600, 360), (6600, 0)]
        );
        let model = serde_json::to_value(&doc).unwrap();
        for html in [
            writer_to_text(
                doc.clone(),
                ExportFormat::Html,
                syntra_doc_engine::writer::ReviewDecision::Accept,
            )
            .unwrap(),
            document_to_print_html(&model, "writer").unwrap().html,
        ] {
            assert!(html.contains("minmax(0,1fr) 36pt minmax(0,1fr);--writer-rule:"));
            assert!(html.contains("minmax(0,1fr) 12pt minmax(0,1fr) 12pt minmax(0,1fr);"));
            assert!(html.contains("minmax(0,3600fr) 18pt minmax(0,6600fr);"));
            assert_eq!(html.matches("class=\"writer-column-break\"").count(), 4);
        }
    }
}

#[test]
fn mixed_column_break_paragraphs_survive_text_edits_and_two_saves() {
    let mut doc = docx_to_writer(SOURCE).unwrap();
    let first = doc
        .body
        .iter_mut()
        .find(|b| matches!(b, Block::ColumnBreak { .. }))
        .unwrap();
    *first = Block::ColumnBreak { standalone: true };
    let content = serde_json::to_value(&doc).unwrap();
    let text = writer_editable_text(&content).replace("West", "West!");
    assert_ne!(text, writer_editable_text(&content));
    let edited = writer_content_with_text(&content, &text);
    assert_eq!(
        edited["body"].as_array().unwrap()[1..],
        content["body"].as_array().unwrap()[1..]
    );
    doc = serde_json::from_value(edited).unwrap();
    for _ in 0..2 {
        let saved = writer_to_docx(&doc).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
        let xml = std::io::read_to_string(zip.by_name("word/document.xml").unwrap()).unwrap();
        assert_eq!(
            xml.matches(r#"<w:p><w:r><w:br w:type="column"/></w:r></w:p>"#)
                .count(),
            1
        );
        doc = docx_to_writer(&saved).unwrap();
        let breaks: Vec<_> = doc
            .body
            .iter()
            .filter_map(|block| match block {
                Block::ColumnBreak { standalone } => Some(*standalone),
                _ => None,
            })
            .collect();
        assert_eq!(breaks, [true, false, false, false]);
        assert!(writer_editable_text(&serde_json::to_value(&doc).unwrap()).contains("West!"));
    }
}

#[test]
fn next_column_shares_only_the_remaining_tracks_of_the_current_page() {
    use syntra_doc_engine::writer::{DocumentSection, SectionLayout, WriterDocument};
    let mut doc = WriterDocument {
        body: vec![Block::HorizontalRule; 7],
        ..Default::default()
    };
    doc.body[1] = Block::ColumnBreak { standalone: true };
    doc.body[4] = Block::ColumnBreak { standalone: true };
    let columns = TextColumns::Equal {
        count: 3,
        gap: 360,
        separator: true,
    };
    doc.professional.first_section.columns = Some(columns.clone());
    doc.professional.sections = [3, 6]
        .map(|start_block| DocumentSection {
            start_block,
            page_settings: doc.page_settings.clone(),
            layout: SectionLayout {
                columns: Some(columns.clone()),
                break_kind: Some("nextColumn".into()),
                ..Default::default()
            },
        })
        .to_vec();
    let plan = |doc: &WriterDocument| doc.column_plan(&doc.ordered_sections());
    let mixed = plan(&doc);
    assert_eq!(mixed.joins, [3, 6].into());
    assert_eq!(mixed.starts, [(0, 0)].into());
    assert_eq!(mixed.flowing, [0].into());
    assert!(mixed.wraps.is_empty());
    doc.body[4] = Block::PageBreak;
    assert_eq!(plan(&doc).starts, [(0, 0), (5, 0)].into());
    assert_eq!(plan(&doc).flowing, [0, 5].into());
    assert!(plan(&doc).wraps.is_empty());
    doc.professional.sections[1].start_block = 5;
    assert_eq!(plan(&doc).joins, [3].into());
    doc.professional.sections[0].page_settings.width_mm += 12.;
    assert!(plan(&doc).joins.is_empty());
    doc.professional.sections[0].page_settings = doc.page_settings.clone();
    doc.professional.sections[0].layout.columns = Some(TextColumns::Equal {
        count: 3,
        gap: 180,
        separator: true,
    });
    assert!(plan(&doc).joins.is_empty());
}

#[test]
fn next_column_compares_proportions_and_interior_gaps() {
    use syntra_doc_engine::writer::{ColumnPlan, TextColumn};
    let grid = |a, b, gap, separator| TextColumns::Explicit {
        columns: vec![
            TextColumn { width: a, gap },
            TextColumn { width: b, gap: a },
        ],
        separator,
    };
    let first = grid(100, 200, 360, true);
    let joins = |second: TextColumns| {
        let plan = ColumnPlan::build([(0, Some(&first), false, []), (1, Some(&second), true, [])]);
        plan.joins.contains(&1)
    };
    assert!(joins(grid(1, 2, 360, true)));
    let next = grid(1, 2, 360, true);
    let plan = ColumnPlan::build([
        (0, Some(&first), false, [(1, false)]),
        (2, Some(&next), true, [(3, false)]),
    ]);
    assert_eq!(plan.starts, [(0, 0)].into());
    assert_eq!(plan.joins, [2].into());
    assert_eq!(plan.flowing, [0].into());
    assert!(plan.wraps.is_empty());
    assert!(!joins(grid(1, 3, 360, true)));
    assert!(!joins(grid(1, 2, 361, true)));
    assert!(!joins(grid(1, 2, 360, false)));
}

#[test]
fn continuous_columns_use_the_same_physical_sheet_until_a_page_boundary() {
    let mut doc = docx_to_writer(SOURCE).unwrap();
    let sheet = doc.page_settings.clone();
    for section in &mut doc.professional.sections {
        section.page_settings = sheet.clone();
        section.layout.break_kind = Some("continuous".into());
    }
    let sides = |doc| {
        let print = document_to_print_html(&serde_json::json!(doc), "writer").unwrap();
        let shared = print
            .html
            .matches(r#"class="writer-section" data-writer-continuous"#)
            .count();
        let html = writer_to_text(
            doc,
            ExportFormat::Html,
            syntra_doc_engine::writer::ReviewDecision::Accept,
        )
        .unwrap();
        let parity = html
            .split("--writer-even:")
            .skip(1)
            .map(|part| part.as_bytes()[0] as char)
            .collect::<String>();
        (parity, shared)
    };
    assert_eq!(sides(doc.clone()), ("000".into(), 2));
    let end = doc.professional.sections[1].start_block;
    doc.body.insert(end, Block::PageBreak);
    doc.professional.sections[1].start_block += 1;
    assert_eq!(sides(doc.clone()), ("001".into(), 2));
    doc.professional.sections[0].page_settings.width_mm += 10.0;
    assert_eq!(sides(doc), ("010".into(), 0));
}

#[test]
fn mixed_column_turns_wait_for_wrapping_but_hard_page_breaks_stay_fixed() {
    use syntra_doc_engine::writer::{DocumentSection, SectionLayout, TextColumn, WriterDocument};
    let mut doc = WriterDocument {
        body: vec![Block::HorizontalRule; 8],
        ..Default::default()
    };
    doc.body[1] = Block::ColumnBreak { standalone: true };
    doc.body[3] = Block::ColumnBreak { standalone: true };
    doc.body[5] = Block::PageBreak;
    doc.professional.first_section.columns = Some(TextColumns::Equal {
        count: 2,
        gap: 400,
        separator: true,
    });
    doc.professional.sections.push(DocumentSection {
        start_block: 7,
        page_settings: doc.page_settings.clone(),
        layout: SectionLayout {
            break_kind: Some("continuous".into()),
            columns: Some(TextColumns::Explicit {
                columns: vec![
                    TextColumn {
                        width: 1320,
                        gap: 400,
                    },
                    TextColumn {
                        width: 2160,
                        gap: 0,
                    },
                ],
                separator: true,
            }),
            ..Default::default()
        },
    });
    let counts = |doc: &WriterDocument| {
        let html = document_to_print_html(&serde_json::json!(doc), "writer")
            .unwrap()
            .html;
        (
            html.matches(r#"data-writer-balance="2""#).count(),
            html.matches(r#"class="writer-column-break""#).count(),
            html.matches(r#"class="writer-page-break""#).count(),
        )
    };
    assert_eq!(counts(&doc), (3, 2, 1));
    doc.professional.sections[0].layout.columns = doc.professional.first_section.columns.clone();
    assert_eq!(counts(&doc), (0, 1, 2));
}

#[test]
fn continuous_single_columns_use_the_same_cursor_as_adjacent_multi_columns() {
    use syntra_doc_engine::writer::{DocumentSection, SectionLayout, WriterDocument};
    let mut doc = WriterDocument {
        body: vec![Block::HorizontalRule; 3],
        ..Default::default()
    };
    let triple = Some(TextColumns::Equal {
        count: 3,
        gap: 400,
        separator: true,
    });
    doc.professional.sections = [triple.clone(), Some(TextColumns::SINGLE)]
        .into_iter()
        .enumerate()
        .map(|(i, columns)| DocumentSection {
            start_block: i + 1,
            page_settings: doc.page_settings.clone(),
            layout: SectionLayout {
                columns,
                break_kind: Some("continuous".into()),
                ..Default::default()
            },
        })
        .collect();
    let tracks = |doc: &WriterDocument| {
        let html = document_to_print_html(&serde_json::json!(doc), "writer")
            .unwrap()
            .html;
        html.split(r#"data-writer-balance=""#)
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse::<usize>().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(tracks(&doc), [1, 3, 1]);
    doc.professional.first_section.columns = triple.clone();
    assert_eq!(tracks(&doc), [3, 3, 1]);
    doc.professional.sections[1].layout.columns = triple;
    assert!(tracks(&doc).is_empty());
    doc.professional.sections[1].layout.columns = None;
    doc.professional.sections[1].layout.break_kind = Some("nextPage".into());
    assert!(tracks(&doc).is_empty());
}

#[test]
fn plain_writer_preserves_distinct_page_and_column_breaks() {
    let text = "One\n\u{b}\nTwo\n\u{c}\nThree";
    let model = writer_content_with_text(&serde_json::json!({}), text);
    assert_eq!(writer_editable_text(&model), text);
    let edited = writer_content_with_text(&model, &text.replace("Two", "Two!"));
    assert_eq!(edited["body"][1]["type"], "ColumnBreak");
    assert_eq!(edited["body"][3]["type"], "PageBreak");
    assert_eq!(writer_editable_text(&edited), text.replace("Two", "Two!"));
}

#[test]
fn unequal_automatic_flow_uses_measured_tracks_and_keeps_widths() {
    let data = support::change(
        SOURCE,
        r#"<w:t>Narrow</w:t><w:br w:type="column"/>"#,
        "<w:t>Narrow</w:t>",
    );
    let doc = docx_to_writer(&data).unwrap();
    assert!(
        !doc.metadata
            .import_diagnostics
            .iter()
            .any(|d| d.location == "sectPr[3]/cols")
    );
    let printed = document_to_print_html(&serde_json::json!(doc), "writer").unwrap();
    for html in [
        printed.html,
        writer_to_text(
            doc.clone(),
            ExportFormat::Html,
            syntra_doc_engine::writer::ReviewDecision::Accept,
        )
        .unwrap(),
    ] {
        assert!(html.contains(r#"data-writer-balance="2""#));
        assert!(html.contains("minmax(0,3600fr) 18pt minmax(0,6600fr)"));
        assert!(html.contains("function writerColumns()"));
    }
    let reopened = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    assert_eq!(
        reopened.professional.sections[1].layout.columns,
        doc.professional.sections[1].layout.columns
    );
}

#[test]
fn forced_breaks_use_the_whole_grid_when_widths_or_gaps_vary() {
    use syntra_doc_engine::writer::TextColumn;
    let layout = TextColumns::Explicit {
        columns: [(2400, 360), (3600, 600), (3600, 0)]
            .map(|(width, gap)| TextColumn { width, gap })
            .to_vec(),
        separator: true,
    };
    let mixed = layout.flow(1).unwrap();
    assert_eq!(mixed.forced, 1);
    assert_eq!(mixed.balance, 3);
    assert!(
        mixed
            .css
            .contains("minmax(0,2400fr) 18pt minmax(0,3600fr) 30pt minmax(0,3600fr)")
    );
    assert!(mixed.tail.is_empty());
    assert_eq!(layout.flow(0).unwrap().balance, 3);
    assert!(layout.flow(2).unwrap().tail.is_empty());
    let mut unequal = layout.clone();
    let TextColumns::Explicit { columns, .. } = &mut unequal else {
        unreachable!()
    };
    columns[2].width = 4200;
    for n in [1, 2, 3, 5] {
        let flow = unequal.flow(n).unwrap();
        assert_eq!((flow.forced, flow.balance), (n, 3));
    }
    let breaks = [(2, false), (4, false), (8, false), (12, true)];
    let plan = syntra_doc_engine::writer::ColumnPlan::build([(0, Some(&unequal), false, breaks)]);
    assert_eq!(plan.starts, [(0, 3), (13, 0)].into());
    assert!(plan.wraps.is_empty());
    let equal = TextColumns::Equal {
        count: 4,
        gap: 240,
        separator: false,
    };
    let tail = equal.flow(1).unwrap();
    assert!(
        tail.tail
            .contains("span 5;display:block;column-count:3;column-gap:12pt;")
    );
    assert_eq!(tail.balance, 0);
}

#[test]
fn invalid_section_columns_are_located_and_never_serialized() {
    for (old, new, section) in [
        ("w:num=\"2\"", "w:num=\"0\"", 1),
        ("w:num=\"2\"", "w:num=\"46\"", 1),
        ("w:space=\"240\"", "w:space=\"-1\"", 2),
        ("w:sep=\"1\"", "w:sep=\"wrong\"", 1),
        ("w:w=\"6600\"", "w:w=\"0\"", 3),
    ] {
        let err = docx_to_writer(&support::change(SOURCE, old, new)).unwrap_err();
        assert_eq!(err.location, format!("sectPr[{section}]/cols"));
    }
    let mut doc = docx_to_writer(SOURCE).unwrap();
    doc.professional.first_section.columns = Some(TextColumns::Explicit {
        columns: Vec::new(),
        separator: false,
    });
    assert!(writer_to_docx(&doc).is_err());
}
