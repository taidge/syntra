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
    assert!(doc.metadata.import_diagnostics.is_empty());
}

#[test]
fn consecutive_page_breaks_keep_section_ownership_and_text_revisions() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        WriterDocument, review_changes,
    };
    let properties = r#"<w:pPr><w:sectPr><w:pgNumType w:start="7"/></w:sectPr></w:pPr>"#;
    let page = r#"<w:r><w:br w:type="page"/></w:r>"#;
    let left = run("Before") + &change("ins", 1, &run("X"));
    let right = change("del", 2, "<w:r><w:delText>Y</w:delText></w:r>") + &run("After");
    for boundary in 1..=3 {
        let blocks = [&left, page, page, &right];
        let body = blocks
            .iter()
            .enumerate()
            .map(|(index, runs)| {
                let props = if index + 1 == boundary {
                    properties
                } else {
                    ""
                };
                format!("<w:p>{props}{runs}</w:p>")
            })
            .collect::<String>();
        let mut doc = docx_to_writer(&standard_docx(&body)).unwrap();
        let check = |doc: &WriterDocument, first: &str, last: &str| {
            assert_eq!(doc.professional.first_section.page_number_start, Some(7));
            let [section] = doc.professional.sections.as_slice() else {
                panic!()
            };
            assert_eq!(section.start_block, boundary);
            let [a, Block::PageBreak, Block::PageBreak, b] = doc.body.as_slice() else {
                panic!()
            };
            assert_eq!(text(paragraph(a)), first);
            assert_eq!(text(paragraph(b)), last);
        };
        check(&doc, "BeforeX", "After");
        assert_eq!(doc.find_replace("After", "After!"), 1);
        for _ in 0..2 {
            doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
            check(&doc, "BeforeX", "After!");
            let [ins, del] = doc.professional.revisions.as_slice() else {
                panic!()
            };
            assert_eq!(
                (ins.block_index, ins.offset, ins.text.as_str()),
                (0, Some(6), "X")
            );
            assert_eq!(
                (del.block_index, del.offset, del.text.as_str()),
                (3, Some(0), "Y")
            );
        }
        let edited = serde_json::to_value(&doc).unwrap();
        for (decision, first, last) in
            [(Accept, "BeforeX", "After!"), (Reject, "Before", "YAfter!")]
        {
            let resolved: WriterDocument =
                serde_json::from_value(review_changes(&edited, None, decision).unwrap()).unwrap();
            let saved = docx_to_writer(&writer_to_docx(&resolved).unwrap()).unwrap();
            assert!(saved.professional.revisions.is_empty());
            check(&saved, first, last);
        }
    }
}

fn review_copy(
    doc: &syntra_doc_engine::writer::WriterDocument,
    id: Option<uuid::Uuid>,
    decision: syntra_doc_engine::writer::ReviewDecision,
) -> syntra_doc_engine::writer::WriterDocument {
    use syntra_doc_engine::writer::review_changes;
    let value = review_changes(&serde_json::json!(doc), id, decision).unwrap();
    serde_json::from_value(value).unwrap()
}

#[test]
fn tracked_page_break_is_atomic_with_inserted_and_deleted_text() {
    use syntra_doc_engine::writer::ReviewDecision::{Accept, Reject};
    for (kind, tag, keep, remove) in [
        ("ins", "t", Accept, Reject),
        ("del", "delText", Reject, Accept),
    ] {
        let changed = change(
            kind,
            1,
            &format!(
                r#"<w:r><w:rPr><w:b/></w:rPr><w:{tag}>A</w:{tag}><w:br w:type="page"/><w:{tag}>B</w:{tag}></w:r>"#
            ),
        );
        let data = standard_docx(&format!(
            r#"<w:p><w:pPr><w:spacing w:after="180"/><w:sectPr><w:pgNumType w:start="8"/></w:sectPr></w:pPr>{}{changed}{}</w:p><w:p>{}</w:p>"#,
            run("界🙂"),
            run("余"),
            run("Next")
        ));
        let mut doc = docx_to_writer(&data).unwrap();
        for _ in 0..2 {
            let marks = &doc.professional.revisions;
            assert_eq!(marks.len(), 1);
            assert_eq!(marks[0].offset, Some(2));
            assert_eq!(marks[0].text, "A\u{c}B");
            assert_eq!(
                text(paragraph(&doc.body[0])),
                if kind == "ins" {
                    "界🙂A\u{c}B余"
                } else {
                    "界🙂余"
                }
            );
            let saved = writer_to_docx(&doc).unwrap();
            let mut xml = String::new();
            zip::ZipArchive::new(Cursor::new(&saved))
                .unwrap()
                .by_name("word/document.xml")
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            assert!(!xml.contains('\u{c}'));
            let scope = xml
                .split_once(&format!("<w:{kind} "))
                .unwrap()
                .1
                .split_once(&format!("</w:{kind}>"))
                .unwrap()
                .0;
            assert_eq!(scope.matches(r#"<w:br w:type="page"/>"#).count(), 1);
            doc = docx_to_writer(&saved).unwrap();
        }
        let mark = doc.professional.revisions[0].id;
        let mut columns = doc.clone();
        columns.professional.sections[0].layout.columns =
            Some(syntra_doc_engine::writer::TextColumns::Equal {
                count: 2,
                gap: 480,
                separator: false,
            });
        let html = syntra_export::writer_to_text(columns, syntra_export::ExportFormat::Html, keep)
            .unwrap();
        let (before, after) = html.split_once("column-count:2;").unwrap();
        assert!(before.contains("page-break-after: always") && before.contains("余"));
        assert!(!after.contains("余") && after.contains("Next"));
        let accepted_html =
            syntra_export::pdf::document_to_print_html(&serde_json::json!(doc), "writer")
                .unwrap()
                .html;
        assert_eq!(
            accepted_html.matches("class=\"writer-page-break\"").count(),
            usize::from(kind == "ins")
        );
        let split = review_copy(&doc, Some(mark), keep);
        let joined = review_copy(&doc, None, remove);
        for split in [
            split.clone(),
            docx_to_writer(&writer_to_docx(&split).unwrap()).unwrap(),
        ] {
            assert!(split.professional.revisions.is_empty());
            assert_eq!(split.professional.sections[0].start_block, 3);
            assert_eq!(split.body.len(), 4);
            assert!(matches!(split.body[1], Block::PageBreak));
            assert_eq!(text(paragraph(&split.body[0])), "界🙂A");
            assert_eq!(text(paragraph(&split.body[2])), "B余");
            assert!(paragraph(&split.body[0]).last().unwrap().bold);
            assert!(paragraph(&split.body[2])[0].bold);
        }
        for joined in [
            joined.clone(),
            docx_to_writer(&writer_to_docx(&joined).unwrap()).unwrap(),
        ] {
            assert!(joined.professional.revisions.is_empty());
            assert_eq!(joined.professional.sections[0].start_block, 1);
            assert_eq!(joined.body.len(), 2);
            assert_eq!(text(paragraph(&joined.body[0])), "界🙂余");
        }
    }
}

#[test]
fn reviewed_break_relocates_comments_and_copies_paragraph_formats() {
    use syntra_doc_engine::writer::{
        CommentAnchor, DocumentComment,
        ReviewDecision::{Accept, Reject},
    };
    let mut doc = docx_to_writer(&standard_docx(&format!(
        r#"<w:p><w:pPr><w:keepNext/></w:pPr>{}{}{}</w:p>"#,
        run("甲🙂"),
        change("del", 1, r#"<w:r><w:br w:type="page"/></w:r>"#),
        run("Beta")
    )))
    .unwrap();
    let Block::Paragraph(p) = &doc.body[0] else {
        panic!()
    };
    doc.professional.comments.push(DocumentComment {
        id: 9,
        author: "A".into(),
        timestamp: None,
        text: "right".into(),
        start: CommentAnchor {
            block_id: p.id,
            offset: 4,
        },
        end: CommentAnchor {
            block_id: p.id,
            offset: 6,
        },
    });
    let pending = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    for (choice, index, start) in [(Accept, 0, 3), (Reject, 2, 1)] {
        let copy = review_copy(&pending, None, choice);
        for doc in [
            copy.clone(),
            docx_to_writer(&writer_to_docx(&copy).unwrap()).unwrap(),
        ] {
            let Block::Paragraph(target) = &doc.body[index] else {
                panic!()
            };
            let [comment] = doc.professional.comments.as_slice() else {
                panic!()
            };
            assert_eq!(comment.start.block_id, target.id);
            assert_eq!(comment.end.block_id, target.id);
            assert_eq!(
                (comment.start.offset, comment.end.offset),
                (start, start + 2)
            );
            assert!(
                doc.professional
                    .paragraph_formats
                    .iter()
                    .any(|f| f.block_id == target.id && f.keep_next == Some(true))
            );
        }
    }
}

#[test]
fn tracked_break_decisions_keep_other_offsets_and_nested_cell_addresses() {
    use syntra_doc_engine::writer::ReviewDecision::{Accept, Reject};
    let br = r#"<w:r><w:br w:type="page"/></w:r>"#;
    let body = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2400"/></w:tblGrid><w:tr><w:tc><w:p>{}{}{}{}{}</w:p></w:tc></w:tr></w:tbl>"#,
        run("甲"),
        change("ins", 1, br),
        run("乙"),
        change("del", 2, br),
        run("丙")
    );
    let doc = docx_to_writer(&standard_docx(&body)).unwrap();
    assert_eq!(doc.professional.revisions.len(), 2);
    let partial = review_copy(&doc, Some(doc.professional.revisions[0].id), Reject);
    let partial = docx_to_writer(&writer_to_docx(&partial).unwrap()).unwrap();
    let [pending] = partial.professional.revisions.as_slice() else {
        panic!()
    };
    assert_eq!(pending.offset, Some(2));
    assert_eq!(pending.kind, RevisionKind::Delete);
    for (choice, expected) in [(Accept, 1), (Reject, 3)] {
        let resolved = review_copy(&partial, Some(pending.id), choice);
        let copy = docx_to_writer(&writer_to_docx(&resolved).unwrap()).unwrap();
        let Block::Table(table) = &copy.body[0] else {
            panic!()
        };
        let blocks = &table.rows[0].cells[0].blocks;
        assert_eq!(blocks.len(), expected);
        if expected == 1 {
            assert_eq!(text(paragraph(&blocks[0])), "甲乙丙");
        } else {
            assert!(matches!(blocks[1], Block::PageBreak));
            assert_eq!(text(paragraph(&blocks[0])), "甲乙");
            assert_eq!(text(paragraph(&blocks[2])), "丙");
        }
    }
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
    assert!(doc.metadata.import_diagnostics.is_empty());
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
    assert!(doc.metadata.import_diagnostics.is_empty());
}

#[test]
fn reviews_mixed_docx_and_reopens_remaining_ranges() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        review_changes,
    };
    let doc = docx_to_writer(include_bytes!("fixtures/review-mixed.docx")).unwrap();
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 5);
    let id = |token| marks.iter().find(|m| m.text == token).unwrap().id;
    let base = serde_json::to_value(&doc).unwrap();
    let stage = review_changes(&base, Some(id("+")), Reject).unwrap();
    let partial = review_changes(&stage, Some(id("!")), Accept).unwrap();
    let reopen = |value| {
        let bytes = writer_to_docx(&serde_json::from_value(value).unwrap()).unwrap();
        docx_to_writer(&bytes).unwrap()
    };
    let pending = reopen(partial);
    assert_eq!(pending.professional.revisions.len(), 3);
    for m in &pending.professional.revisions {
        let prior = marks.iter().find(|p| p.text == m.text).unwrap();
        assert!(matches!(m.text.as_str(), "draft" | "final" | "X"));
        assert_eq!(
            (&m.author, m.timestamp, &m.path, m.block_index, m.offset),
            (
                &prior.author,
                prior.timestamp,
                &prior.path,
                prior.block_index,
                prior.offset
            )
        );
    }
    for (decision, expected) in [(Accept, "Review final"), (Reject, "Review draft")] {
        let final_doc = reopen(review_changes(&base, None, decision).unwrap());
        assert_eq!(text(paragraph(&final_doc.body[0])), expected);
        assert!(final_doc.professional.revisions.is_empty());
    }
}

#[test]
fn paragraph_marks_join_physical_neighbors_inside_cells_and_across_list_levels() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        review_changes,
    };
    let doc = docx_to_writer(include_bytes!("fixtures/review-boundaries.docx")).unwrap();
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 6);
    assert_eq!(doc.professional.comments.len(), 4);
    let base = serde_json::to_value(&doc).unwrap();
    let read = |v: serde_json::Value| {
        let bytes = writer_to_docx(&serde_json::from_value(v).unwrap()).unwrap();
        docx_to_writer(&bytes).unwrap()
    };
    let partial = review_changes(&base, Some(marks[4].id), Accept).unwrap();
    let reopened = read(partial.clone());
    assert_eq!(reopened.professional.revisions.len(), 5);
    let remaining = &reopened.professional.revisions[4];
    assert_eq!(
        remaining.path,
        vec![
            RevisionPathStep::ListItem { index: 0 },
            RevisionPathStep::ListItem { index: 0 }
        ]
    );
    assert_eq!(remaining.offset, Some(7));
    for (action, body, north, south, items) in [
        (
            Accept,
            ["AlphaBeta", "Gamma"],
            vec!["NorthEast"],
            vec!["South", "West"],
            vec![
                ("ParentChild", vec!["Sibling"]),
                ("Next", vec!["Leaf"]),
                ("Last", vec![]),
            ],
        ),
        (
            Reject,
            ["Alpha", "BetaGamma"],
            vec!["North", "East"],
            vec!["SouthWest"],
            vec![
                ("Parent", vec!["Child", "SiblingNext", "Leaf"]),
                ("Last", vec![]),
            ],
        ),
    ] {
        let result = read(review_changes(&base, None, action).unwrap());
        assert!(result.professional.revisions.is_empty());
        assert_eq!(result.body.len(), 5);
        let comments = &result.professional.comments;
        assert_eq!(comments.len(), 4);
        let comment = |id| comments.iter().find(|c| c.id == id).unwrap();
        let c = comment(10);
        assert_eq!(c.author, "Alex");
        assert_eq!(
            (c.start.offset, c.end.offset),
            if action == Accept { (2, 7) } else { (2, 2) }
        );
        assert_eq!(c.start.block_id == c.end.block_id, action == Accept);
        let cells = comment(12);
        assert_eq!((cells.start.offset, cells.end.offset), (2, 3));
        assert_ne!(cells.start.block_id, cells.end.block_id);
        let levels = comment(19);
        assert_eq!(
            (levels.start.offset, levels.end.offset),
            if action == Reject { (3, 9) } else { (3, 2) }
        );
        assert_eq!(
            levels.start.block_id == levels.end.block_id,
            action == Reject
        );
        let child = comment(25);
        assert_eq!(
            (child.start.offset, child.end.offset),
            if action == Accept { (9, 10) } else { (3, 4) }
        );
        assert_eq!(
            result.body[..2]
                .iter()
                .map(|b| text(paragraph(b)))
                .collect::<Vec<_>>(),
            body
        );
        let Block::Table(table) = &result.body[2] else {
            panic!()
        };
        for (cell, expected) in table.rows[0].cells.iter().zip([north, south]) {
            assert_eq!(
                cell.blocks
                    .iter()
                    .map(|b| text(paragraph(b)))
                    .collect::<Vec<_>>(),
                expected
            );
        }
        let Block::List(list) = &result.body[3] else {
            panic!()
        };
        assert_eq!(list.items.len(), items.len());
        for (item, (parent, children)) in list.items.iter().zip(items) {
            assert_eq!(text(&item.runs), parent);
            assert_eq!(
                item.children
                    .iter()
                    .map(|c| text(&c.runs))
                    .collect::<Vec<_>>(),
                children
            );
        }
        assert_eq!(text(paragraph(&result.body[4])), "End");
    }
}

#[test]
fn comment_endpoints_follow_ordinary_edits_and_reviewed_unicode_replacements() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        WriterDocument, review_changes, track_text_changes,
    };
    let mut doc = docx_to_writer(include_bytes!("fixtures/review-boundaries.docx")).unwrap();
    doc.professional.revisions.clear();
    let base = serde_json::to_value(&doc).unwrap();
    let mut next = base.clone();
    next["body"][0]["runs"][0]["text"] = serde_json::json!("\u{1f600}\u{4e2d}Al");
    track_text_changes(&base, &mut next, None);
    assert_eq!(next["professional"]["comments"][0]["start"]["offset"], 4);
    let mut draft = next.clone();
    draft["body"][0]["runs"][0]["text"] = serde_json::json!("A");
    track_text_changes(&next, &mut draft, Some("Dev"));
    for (choice, offset) in [(Accept, 1), (Reject, 4)] {
        let resolved: WriterDocument =
            serde_json::from_value(review_changes(&draft, None, choice).unwrap()).unwrap();
        let reloaded = docx_to_writer(&writer_to_docx(&resolved).unwrap()).unwrap();
        assert_eq!(reloaded.professional.comments[0].start.offset, offset);
    }
    doc.professional.comments[0].start.offset = 99;
    assert!(writer_to_docx(&doc).is_err());
}

#[test]
fn review_across_plain_and_numbered_paragraphs_retains_left_layout_and_anchors() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        WriterDocument, review_changes,
    };
    let doc = docx_to_writer(include_bytes!("fixtures/review-transitions.docx")).unwrap();
    let base = serde_json::to_value(&doc).unwrap();
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 4);
    let reopen = |v| {
        let reviewed: WriterDocument = serde_json::from_value(v).unwrap();
        docx_to_writer(&writer_to_docx(&reviewed).unwrap()).unwrap()
    };
    let partial = review_changes(&base, Some(marks[0].id), Accept).unwrap();
    let saved = reopen(partial.clone());
    assert_eq!(saved.professional.revisions.len(), 3);
    assert_eq!(
        saved.professional.revisions[0].path,
        [
            RevisionPathStep::ListItem { index: 0 },
            RevisionPathStep::ListItem { index: 0 }
        ]
    );
    for input in [&base, &partial] {
        let accepted = reopen(review_changes(input, None, Accept).unwrap());
        assert!(accepted.professional.revisions.is_empty());
        assert_eq!(text(paragraph(&accepted.body[0])), "IntroFirst");
        let Block::List(first) = &accepted.body[1] else {
            panic!()
        };
        assert_eq!(text(&first.items[0].runs), "Second");
        assert_eq!(text(&first.items[0].children[0].runs), "Child");
        let Block::List(last) = &accepted.body[6] else {
            panic!()
        };
        assert_eq!(text(&last.items[0].runs), "LastAfter");
        let comments = &accepted.professional.comments;
        assert_eq!(comments.len(), 4);
        assert_eq!(comments[0].start.block_id, comments[0].end.block_id);
        assert_eq!(comments[0].end.offset, 7);
        assert_eq!(comments[3].end.offset, 6);
    }
    let rejected = reopen(review_changes(&base, None, Reject).unwrap());
    assert!(rejected.professional.revisions.is_empty());
    let Block::List(first) = &rejected.body[1] else {
        panic!()
    };
    assert_eq!(text(&first.items[1].children[0].runs), "ChildTail");
    assert_eq!(text(paragraph(&rejected.body[2])), "LeadSolo");
    assert_eq!(text(paragraph(&rejected.body[3])), "Middle");
    assert_eq!(rejected.professional.comments[1].end.offset, 7);
    assert_eq!(rejected.professional.comments[2].end.offset, 6);
}

#[test]
fn reviewing_table_terminators_never_joins_cells_or_consumes_surrounding_paragraphs() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        WriterDocument, review_changes,
    };
    let doc = docx_to_writer(include_bytes!("fixtures/review-edges.docx")).unwrap();
    let base = serde_json::to_value(&doc).unwrap();
    let marks = &doc.professional.revisions;
    assert_eq!(marks.len(), 4);
    for action in [Accept, Reject] {
        let mut individual = base.clone();
        for (i, mark) in marks.iter().enumerate() {
            individual = review_changes(&individual, Some(mark.id), action).unwrap();
            assert_eq!(
                individual["professional"]["revisions"]
                    .as_array()
                    .unwrap()
                    .len(),
                3 - i
            );
        }
        let bulk = review_changes(&base, None, action).unwrap();
        assert_eq!(individual, bulk);
        let result: WriterDocument = serde_json::from_value(bulk).unwrap();
        let saved = docx_to_writer(&writer_to_docx(&result).unwrap()).unwrap();
        assert_eq!(text(paragraph(&saved.body[0])), "Before");
        let Block::Table(table) = &saved.body[1] else {
            panic!()
        };
        let cells = &table.rows[0].cells;
        assert_eq!(text(paragraph(&cells[0].blocks[0])), "East");
        assert_eq!(text(paragraph(&cells[1].blocks[0])), "West");
        assert_eq!(
            text(paragraph(&saved.body[2])),
            if action == Reject {
                "AfterEnd"
            } else {
                "After"
            }
        );
        assert_eq!(saved.professional.comments.len(), 2);
        assert_eq!(
            saved.professional.comments[1].end.offset,
            if action == Reject { 7 } else { 2 }
        );
    }
}
