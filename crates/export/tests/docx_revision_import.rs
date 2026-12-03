use std::io::{Cursor, Read, Write};
use syntra_doc_engine::writer::{
    Block, DocumentRevision, ParagraphRevision, RevisionKind, RevisionPathStep, TextRun,
    revision_text_parts,
};
use syntra_export::docx::{docx_to_writer, writer_to_docx};
use zip::write::{SimpleFileOptions, ZipWriter};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006";

// Build a standard package independently of the Writer exporter. Every change
// in the tests originates in word/document.xml, as it would in an Office file.
fn standard_docx(body: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/numbering" Target="numbering.xml"/><Relationship Id="rIdLink" Type="{REL}/hyperlink" TargetMode="External" Target="https://example.com/review"/></Relationships>"#
            ),
        ),
        (
            "word/numbering.xml",
            format!(
                r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}" xmlns:r="{REL}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
            ),
        ),
    ];
    for (name, xml) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn run(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}
fn change(kind: &str, id: u32, runs: &str) -> String {
    format!(
        r#"<w:{kind} w:id="{id}" w:author="Kim &amp; Co" w:date="2026-01-02T11:04:05+08:00">{runs}</w:{kind}>"#
    )
}
fn separator(kind: &str, id: u32) -> String {
    format!(
        r#"<w:pPr><w:rPr><w:{kind} w:id="{id}" w:author="Kim &amp; Co" w:date="2026-01-02T03:04:05Z"/></w:rPr></w:pPr>"#
    )
}
fn numbered(level: u32, text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr></w:pPr>{text}</w:p>"#
    )
}
fn text(runs: &[TextRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}
fn paragraph(block: &Block) -> &[TextRun] {
    let Block::Paragraph(p) = block else {
        panic!("expected paragraph")
    };
    &p.runs
}
fn original(runs: &[TextRun], marks: &[&DocumentRevision]) -> String {
    revision_text_parts(&text(runs), marks)
        .into_iter()
        .filter(|(_, mark)| mark.is_none_or(|m| m.kind == RevisionKind::Delete))
        .map(|(part, _)| part)
        .collect()
}

#[test]
fn reads_standard_insertions_and_deletions_in_unicode_text_across_runs() {
    let deleted = change(
        "del",
        4,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:delText>昨</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>日</w:delText></w:r>"#,
    );
    let deleted = format!(r#"<w:hyperlink r:id="rIdLink">{deleted}</w:hyperlink>"#);
    let inserted = change(
        "ins",
        8,
        "<w:r><w:rPr><w:b/></w:rPr><w:t>今</w:t></w:r><w:r><w:t>日</w:t></w:r>",
    );
    let bytes = standard_docx(&format!(
        "<w:p>{}{}{inserted}{}</w:p>",
        run("😀甲"),
        deleted,
        run("。")
    ));
    let doc = docx_to_writer(&bytes).unwrap();
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 2);
    assert_eq!(
        (marks[0].kind, marks[0].text.as_str()),
        (RevisionKind::Delete, "昨日")
    );
    assert_eq!(
        (marks[1].kind, marks[1].text.as_str()),
        (RevisionKind::Insert, "今日")
    );
    let deleted_runs = &marks[0].deleted_runs;
    assert_eq!(deleted_runs.len(), 2);
    assert!(deleted_runs[0].italic);
    assert!(deleted_runs[1].bold);
    assert_eq!(
        deleted_runs[1].link.as_deref(),
        Some("https://example.com/review")
    );
    for m in marks {
        assert_eq!(m.block_index, 0);
        assert!(m.path.is_empty());
        assert_eq!(m.offset, Some(2));
        assert_eq!(m.author, "Kim & Co");
        assert_eq!(
            m.timestamp.map(|date| date.to_rfc3339()).as_deref(),
            Some("2026-01-02T03:04:05+00:00")
        );
        assert!(m.paragraph.is_none());
    }
    let runs = paragraph(&doc.body[0]);
    assert_eq!(text(runs), "😀甲今日。");
    assert!(runs.iter().any(|r| r.text == "今" && r.bold));
    assert_eq!(
        original(runs, &marks.iter().collect::<Vec<_>>()),
        "😀甲昨日。"
    );
    let again = docx_to_writer(&bytes).unwrap();
    assert_ne!(marks[0].id, marks[1].id);
    assert!(
        marks
            .iter()
            .zip(&again.professional.revisions)
            .all(|(a, b)| a.id == b.id)
    );
    let reexport = writer_to_docx(&doc).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&reexport)).unwrap();
    let mut xml = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let deletion = xml
        .split_once("<w:del ")
        .unwrap()
        .1
        .split_once("</w:del>")
        .unwrap()
        .0;
    assert!(deletion.contains("<w:i/>") && deletion.contains(">昨</w:delText>"));
    assert!(deletion.contains("<w:b/>") && deletion.contains(">日</w:delText>"));
    let hyperlink = xml
        .split_once("<w:hyperlink ")
        .unwrap()
        .1
        .split_once("</w:hyperlink>")
        .unwrap()
        .0;
    assert!(!deletion.contains("<w:hyperlink ") && hyperlink.contains("<w:del "));
    let reloaded = docx_to_writer(&reexport).unwrap();
    let styles = &reloaded.professional.revisions[0].deleted_runs;
    assert_eq!(serde_json::json!(styles), serde_json::json!(deleted_runs));
}

#[test]
fn missing_and_invalid_revision_dates_stay_absent_in_standard_xml() {
    let body = r#"<w:p><w:del w:id="1" w:author="Chris"><w:r><w:delText>Old</w:delText></w:r></w:del><w:ins w:id="2" w:author="Kim" w:date="unknown"><w:r><w:t>New</w:t></w:r></w:ins></w:p>"#;
    let imported = docx_to_writer(&standard_docx(body)).unwrap();
    let marks = &imported.professional.revisions;
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().all(|m| m.timestamp.is_none()));
    let bytes = writer_to_docx(&imported).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("<w:del ") && xml.contains("<w:ins "));
    assert!(!xml.contains("w:date="));
    let reloaded = docx_to_writer(&bytes).unwrap();
    assert_eq!(reloaded.professional.revisions.len(), 2);
    assert!(
        reloaded
            .professional
            .revisions
            .iter()
            .all(|m| m.timestamp.is_none())
    );
}

#[test]
fn resolves_nested_table_and_multilevel_list_item_addresses() {
    use RevisionPathStep::{ListItem, TableCell};
    let edit = |id| format!("{}{}", run("甲"), change("ins", id, &run("增")));
    let table = format!(
        "<w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc><w:tc>{}{}<w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl>",
        edit(1),
        numbered(0, &run("甲")),
        numbered(1, &edit(2)),
        edit(3)
    );
    let doc = docx_to_writer(&standard_docx(&format!("<w:p/>{table}"))).unwrap();
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 3);
    assert!(
        marks
            .iter()
            .all(|m| m.block_index == 1 && m.offset == Some(1))
    );
    assert_eq!(
        marks[0].path,
        vec![TableCell {
            row: 0,
            cell: 0,
            block: 0
        }]
    );
    assert_eq!(
        marks[1].path,
        vec![
            TableCell {
                row: 0,
                cell: 1,
                block: 0
            },
            ListItem { index: 0 },
            ListItem { index: 0 }
        ]
    );
    assert_eq!(
        marks[2].path,
        vec![
            TableCell {
                row: 0,
                cell: 1,
                block: 1
            },
            TableCell {
                row: 0,
                cell: 0,
                block: 0
            }
        ]
    );
}

#[test]
fn restores_whole_deleted_paragraph_format_and_matches_trailing_added_separator() {
    let deleted = change(
        "del",
        2,
        "<w:r><w:rPr><w:i/></w:rPr><w:delText>Gone</w:delText></w:r>",
    );
    let body = format!(
        "<w:p>{}{deleted}</w:p><w:p>{}{}</w:p><w:p>{}</w:p>",
        separator("del", 1),
        separator("ins", 3),
        run("Keep"),
        change("ins", 4, &run("New"))
    );
    let doc = docx_to_writer(&standard_docx(&body)).unwrap();
    assert_eq!(doc.body.len(), 2);
    assert_eq!(text(paragraph(&doc.body[0])), "Keep");
    assert_eq!(text(paragraph(&doc.body[1])), "New");
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 3);
    let Some(ParagraphRevision::Deleted(snapshot)) = &marks[0].paragraph else {
        panic!("missing deleted paragraph")
    };
    let restored: Block = serde_json::from_value(snapshot.clone()).unwrap();
    assert_eq!(text(paragraph(&restored)), "Gone");
    assert!(paragraph(&restored)[0].italic);
    assert_eq!(marks[0].block_index, 0);
    assert_eq!(marks[1].block_index, 1);
    assert!(matches!(
        &marks[1].paragraph,
        Some(ParagraphRevision::Inserted)
    ));
    assert_eq!(
        (
            marks[2].block_index,
            marks[2].offset,
            marks[2].text.as_str()
        ),
        (1, Some(0), "New")
    );
    assert!(doc.metadata.import_warnings.is_empty());
}

#[test]
fn splits_inserted_text_offsets_at_an_inline_page_break() {
    let inserted = change(
        "ins",
        1,
        "<w:r><w:t>A</w:t><w:br w:type=\"page\"/><w:t>B</w:t></w:r>",
    );
    let doc = docx_to_writer(&standard_docx(&format!(
        "<w:p>{}{inserted}{}</w:p>",
        run("界"),
        run("余")
    )))
    .unwrap();
    assert!(matches!(doc.body[1], Block::PageBreak));
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 2);
    assert_eq!(
        (
            marks[0].block_index,
            marks[0].offset,
            marks[0].text.as_str()
        ),
        (0, Some(1), "A")
    );
    assert_eq!(
        (
            marks[1].block_index,
            marks[1].offset,
            marks[1].text.as_str()
        ),
        (2, Some(0), "B")
    );
}

#[test]
fn keeps_standalone_separators_in_paragraph_mark_properties_with_both_paragraphs_intact() {
    let doc = docx_to_writer(&standard_docx(&format!(
        "<w:p>{}{}</w:p><w:p>{}{}</w:p><w:p>{}</w:p>",
        separator("del", 1).replace("<w:rPr>", r#"<w:jc w:val="center"/><w:rPr>"#),
        run("😀First"),
        separator("ins", 2).replace("<w:rPr>", r#"<w:jc w:val="right"/><w:rPr>"#),
        run("Second"),
        run("Last")
    )))
    .unwrap();
    assert_eq!(
        doc.body
            .iter()
            .map(|b| text(paragraph(b)))
            .collect::<Vec<_>>(),
        ["😀First", "Second", "Last"]
    );
    assert!(doc.metadata.import_warnings.is_empty());
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 2);
    for (i, m) in marks.iter().enumerate() {
        assert_eq!((m.block_index, m.offset), (i, Some(6)));
        assert!(m.path.is_empty() && m.text.is_empty());
        assert_eq!(m.author, "Kim & Co");
        assert_eq!(
            m.timestamp.unwrap().to_rfc3339(),
            "2026-01-02T03:04:05+00:00"
        );
        assert!(matches!(m.paragraph, Some(ParagraphRevision::Separator)));
    }
    assert_eq!(
        (marks[0].kind, marks[1].kind),
        (RevisionKind::Delete, RevisionKind::Insert)
    );
    let bytes = writer_to_docx(&doc).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut xml = String::new();
    archive
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut ancestors = Vec::new();
    let mut serialized = Vec::new();
    loop {
        use quick_xml::events::Event;
        match reader.read_event().unwrap() {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_vec();
                assert!(
                    !matches!(name.as_slice(), b"del" | b"ins"),
                    "unexpected text revision"
                );
                ancestors.push(name);
            }
            Event::End(_) => {
                ancestors.pop();
            }
            Event::Empty(e) if matches!(e.local_name().as_ref(), b"del" | b"ins") => {
                let path: Vec<_> = ancestors.iter().map(Vec::as_slice).collect();
                assert!(path.ends_with(&[b"p", b"pPr", b"rPr"]));
                serialized.push(e.local_name().as_ref().to_vec());
            }
            Event::Eof => break,
            _ => {}
        }
    }
    assert_eq!(serialized, [b"del".to_vec(), b"ins".to_vec()]);
    let reopened = docx_to_writer(&bytes).unwrap();
    let Block::Paragraph(first) = &reopened.body[0] else {
        panic!("first paragraph")
    };
    let Block::Paragraph(second) = &reopened.body[1] else {
        panic!("second paragraph")
    };
    assert!(matches!(
        first.alignment,
        syntra_doc_engine::writer::Alignment::Center
    ));
    assert!(matches!(
        second.alignment,
        syntra_doc_engine::writer::Alignment::Right
    ));
    assert_eq!(reopened.professional.revisions.len(), 2);
    assert!(
        reopened
            .professional
            .revisions
            .iter()
            .all(|m| matches!(m.paragraph, Some(ParagraphRevision::Separator)))
    );
}

#[test]
fn independent_separators_flanking_a_deleted_span_retain_both_sources() {
    let deleted = change("del", 2, "<w:r><w:delText>Gone</w:delText></w:r>");
    let body = format!(
        "<w:p>{}{}</w:p><w:p>{}{deleted}</w:p><w:p>{}</w:p>",
        separator("del", 1),
        run("First"),
        separator("ins", 3),
        run("Last")
    );
    let imported = docx_to_writer(&standard_docx(&body)).unwrap();
    let reopened = docx_to_writer(&writer_to_docx(&imported).unwrap()).unwrap();
    for doc in [&imported, &reopened] {
        let paragraphs: Vec<_> = doc.body.iter().map(|p| text(paragraph(p))).collect();
        assert_eq!(paragraphs, ["First", "", "Last"]);
        assert_eq!(doc.professional.revisions.len(), 3);
        let mut sources = doc
            .professional
            .revisions
            .iter()
            .filter(|m| matches!(m.paragraph, Some(ParagraphRevision::Separator)));
        assert_eq!(
            sources.next().map(|m| (m.block_index, m.offset, m.kind)),
            Some((0, Some(5), RevisionKind::Delete))
        );
        assert_eq!(
            sources.next().map(|m| (m.block_index, m.offset, m.kind)),
            Some((1, Some(0), RevisionKind::Insert))
        );
        assert!(
            doc.professional
                .revisions
                .iter()
                .any(|m| m.block_index == 1 && m.paragraph.is_none() && m.text == "Gone")
        );
    }
}

#[test]
fn anchors_removed_cell_and_trailing_child_list_paragraph_at_the_surviving_boundary() {
    use RevisionPathStep::{ListItem, TableCell};
    let removed = |id| change("del", id, "<w:r><w:delText>Gone</w:delText></w:r>");
    let cell = format!(
        "<w:tbl><w:tr><w:tc><w:p>{}{}</w:p><w:p>{}</w:p></w:tc></w:tr></w:tbl>",
        separator("del", 1),
        removed(2),
        run("Keep")
    );
    let parent = numbered(0, &run("Parent")).replace(
        "</w:pPr>",
        &format!(
            "{}</w:pPr>",
            separator("del", 3)
                .trim_start_matches("<w:pPr>")
                .trim_end_matches("</w:pPr>")
        ),
    );
    let child = numbered(1, &removed(4));
    let doc = docx_to_writer(&standard_docx(&format!("{cell}{parent}{child}"))).unwrap();
    let Block::Table(table) = &doc.body[0] else {
        panic!("expected table")
    };
    assert_eq!(table.rows[0].cells[0].blocks.len(), 1);
    assert_eq!(text(paragraph(&table.rows[0].cells[0].blocks[0])), "Keep");
    let Block::List(list) = &doc.body[1] else {
        panic!("expected list")
    };
    assert_eq!(list.items.len(), 1);
    assert!(list.items[0].children.is_empty());
    assert_eq!(doc.professional.revisions.len(), 2);
    let marks = &doc.professional.revisions;
    assert_eq!(
        marks[0].path,
        vec![TableCell {
            row: 0,
            cell: 0,
            block: 0
        }]
    );
    assert_eq!(
        marks[1].path,
        vec![ListItem { index: 0 }, ListItem { index: 0 }]
    );
    let Some(ParagraphRevision::Deleted(snapshot)) = &marks[1].paragraph else {
        panic!("deleted list item")
    };
    assert_eq!(snapshot["runs"][0]["text"], "Gone");
    assert!(doc.metadata.import_warnings.is_empty());
}
