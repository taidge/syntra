mod support;
use syntra_doc_engine::writer::{Block, OBJECT, PicturePosition, replace_writer_runs};
use syntra_export::docx::{docx_to_writer, writer_to_docx};

const SOURCE: &[u8] = include_bytes!("fixtures/writer-pictures.docx");

#[test]
fn drawings_stay_in_runs_across_edits_and_page_breaks() {
    let mut doc = docx_to_writer(SOURCE).unwrap();
    assert_eq!(doc.find_replace("RightText", "RightText!"), 1);
    assert_eq!(doc.find_replace(OBJECT, "X"), 0);
    for _ in 0..2 {
        let [
            Block::Paragraph(first),
            Block::PageBreak,
            Block::Paragraph(second),
        ] = doc.body.as_slice()
        else {
            panic!("wrong structure")
        };
        let [left, inline, right] = first.runs.as_slice() else {
            panic!("wrong order")
        };
        assert_eq!(
            (&*left.text, &*inline.text, &*right.text),
            ("LeftText", OBJECT, "RightText!")
        );
        assert!(left.link.is_none() && right.link.is_none());
        assert_eq!(
            inline.link.as_deref(),
            Some("https://example.org/Inline?a=1&b=2")
        );
        let pic = inline.picture.as_ref().unwrap();
        assert!(pic.anchor.is_none());
        assert_eq!(pic.crop, [20000, 10000, 30000, 20000]);
        let floating = &second.runs[1];
        assert_eq!(
            floating.link.as_deref(),
            Some("https://example.org/Floating?a=1&b=2")
        );
        let pic = floating.picture.as_ref().unwrap();
        assert_eq!(pic.crop, [30000, 20000, 20000, 10000]);
        let a = pic.anchor.as_ref().unwrap();
        assert!(matches!(
            a.horizontal.position,
            PicturePosition::Offset(1371600)
        ));
        assert!(matches!(
            a.vertical.position,
            PicturePosition::Offset(457200)
        ));
        assert_eq!(a.distances, [9525, 19050, 28575, 38100]);
        let runs = serde_json::to_value(&first.runs).unwrap();
        let runs = runs.as_array().unwrap();
        for (text, index) in [
            (format!("LeftText{OBJECT}NewRight"), 1),
            (format!("NewLeft{OBJECT}RightText!"), 1),
        ] {
            let changed = replace_writer_runs(runs, &text);
            assert_eq!(changed[index], runs[1]);
            assert_eq!(
                changed.iter().filter(|r| !r["picture"].is_null()).count(),
                1
            );
        }
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    }
}

#[test]
fn linked_images_are_diagnosed_without_discarding_embedded_previews() {
    let source = support::change_part(
        SOURCE,
        "word/_rels/document.xml.rels",
        r#"Target="media/Inline.png""#,
        r#"Target="http://127.0.0.1:9/linked.png" TargetMode="External""#,
    );
    let embedded = r#"r:embed="imgInline""#;
    for (reference, warning) in [
        (r#"r:link="imgInline""#, "External image was not fetched."),
        (embedded, "External image was not fetched."),
        (r#"r:link="missing""#, "Missing image relationship missing"),
        (
            r#"r:link="imgFloating""#,
            "Linked image does not target an external resource.",
        ),
    ] {
        let doc = docx_to_writer(&support::change(&source, embedded, reference)).unwrap();
        let warnings = &doc.metadata.import_diagnostics;
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].message, warning);
        assert_eq!(warnings[0].part, "word/document.xml");
        let Block::Paragraph(first) = &doc.body[0] else {
            panic!()
        };
        assert!(first.runs.iter().all(|r| r.picture.is_none()));
    }
    let preview = support::change(
        &source,
        embedded,
        r#"r:link="imgInline" r:embed="imgFloating""#,
    );
    let doc = docx_to_writer(&preview).unwrap();
    assert!(doc.metadata.import_diagnostics.is_empty());
    let Block::Paragraph(first) = &doc.body[0] else {
        panic!()
    };
    assert!(first.runs[1].picture.is_some());
}

#[test]
fn picture_crop_and_anchor_errors_are_explicit() {
    for (old, new) in [
        ("l=\"20000\"", "l=\"70000\""),
        ("t=\"10000\"", "t=\"NaN%\""),
        ("1371600", "overflow"),
        ("relativeFrom=\"column\"", "relativeFrom=\"paragraph\""),
        ("cx=\"952500\"", "cx=\"0\""),
    ] {
        let error = docx_to_writer(&support::change(SOURCE, old, new)).unwrap_err();
        assert!(error.message.contains("picture"), "{error:?}");
    }
    let mut doc = docx_to_writer(&support::change(SOURCE, "l=\"20000\"", "l=\"20%\"")).unwrap();
    let Block::Paragraph(p) = &mut doc.body[0] else {
        panic!()
    };
    let pic = p.runs[1].picture.as_mut().unwrap();
    assert_eq!(pic.crop[0], 20000);
    pic.crop[0] = i32::MAX;
    assert!(writer_to_docx(&doc).is_err());
}
