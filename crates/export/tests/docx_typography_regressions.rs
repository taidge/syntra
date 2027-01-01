use std::io::{Cursor, Read, Write};

use syntra_doc_engine::writer::{Alignment, Block, Paragraph, WriterDocument};
use syntra_export::docx::{docx_to_writer, writer_to_docx};
use zip::{
    ZipArchive,
    write::{SimpleFileOptions, ZipWriter},
};

const TYPOGRAPHY: &[u8] = include_bytes!("fixtures/writer-typography.docx");

fn paragraph(block: &Block) -> &Paragraph {
    match block {
        Block::Paragraph(paragraph) => paragraph,
        _ => panic!("expected the original paragraph to stay in place"),
    }
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut content = String::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_string(&mut content)
        .unwrap();
    content
}

fn replace_parts(parts: &[(&str, &str)]) -> Vec<u8> {
    rewrite(TYPOGRAPHY, parts)
}

fn rewrite(bytes: &[u8], parts: &[(&str, &str)]) -> Vec<u8> {
    let mut input = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..input.len() {
        let mut file = input.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        if parts.iter().any(|(replacement, _)| *replacement == name) {
            continue;
        }
        output
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        std::io::copy(&mut file, &mut output).unwrap();
    }
    for (name, content) in parts {
        output
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        output.write_all(content.as_bytes()).unwrap();
    }
    output.finish().unwrap().into_inner()
}

#[test]
fn docx_typography_defaults_layout_and_chinese_numbering_stay_in_document_order() {
    let imported = docx_to_writer(TYPOGRAPHY).unwrap();
    assert_eq!(imported.body.len(), 4);
    let title = paragraph(&imported.body[0]);
    assert_eq!(title.alignment, Alignment::Center);
    assert!(title.runs[0].bold);
    assert_eq!(title.runs[0].font_size, Some(16.0));
    assert_eq!(title.runs[0].font_family.as_deref(), Some("SimSun"));

    let body = paragraph(&imported.body[1]);
    assert_eq!(body.alignment, Alignment::Justify);
    assert_eq!(body.spacing.line_height, 1.5);
    assert_eq!(body.runs[0].font_size, Some(12.0));
    assert!(!body.runs[0].bold);
    let format = imported
        .professional
        .paragraph_formats
        .iter()
        .find(|format| format.block_id == body.id)
        .unwrap();
    assert_eq!(format.first_line_indent_pt, Some(24.0));
    assert_eq!(format.first_line_indent_chars, Some(2.0));
    let print =
        syntra_export::pdf::document_to_print_html(&serde_json::json!(imported), "writer").unwrap();
    let html = syntra_export::writer_to_text(
        imported.clone(),
        syntra_export::ExportFormat::Html,
        syntra_doc_engine::writer::ReviewDecision::Accept,
    )
    .unwrap();
    for markup in [html, print.html] {
        let tag = markup
            .split('<')
            .find(|tag| tag.contains("text-indent:2em"))
            .unwrap();
        assert!(tag.contains("font-size:12pt;"), "{tag}");
    }

    let Block::List(numbered) = &imported.body[2] else {
        panic!("lost editable Chinese numbering")
    };
    assert_eq!(numbered.items[0].runs[0].text, "特殊说明");
    assert_eq!(list_labels(&imported), ["二、"]);
    let cancelled = paragraph(&imported.body[3]);
    assert_eq!(
        cancelled
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        "1. 自愿原则"
    );
    assert!(
        imported
            .professional
            .paragraph_formats
            .iter()
            .find(|format| format.block_id == cancelled.id)
            .unwrap()
            .numbering_label
            .is_none()
    );
}

#[test]
fn docx_style_inheritance_direct_false_character_styles_and_exact_layout_are_resolved() {
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:eastAsia="SimSun"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults>
      <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:b/></w:rPr></w:style>
      <w:style w:type="paragraph" w:styleId="Base"><w:basedOn w:val="Normal"/><w:pPr><w:jc w:val="right"/><w:spacing w:before="120" w:after="180"/></w:pPr><w:rPr><w:i/><w:sz w:val="28"/></w:rPr></w:style>
      <w:style w:type="paragraph" w:styleId="Derived"><w:basedOn w:val="Base"/><w:pPr><w:ind w:left="180" w:right="240" w:firstLine="420"/><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:rPr><w:rFonts w:eastAsia="FangSong"/></w:rPr></w:style>
      <w:style w:type="character" w:styleId="Emphasis"><w:rPr><w:u/><w:color w:val="123456"/></w:rPr></w:style>
    </w:styles>"#;
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:pStyle w:val="Derived"/></w:pPr>
      <w:r><w:t>Inherited继承中文</w:t></w:r>
      <w:r><w:rPr><w:rStyle w:val="Emphasis"/><w:b w:val="0"/><w:i w:val="false"/><w:sz w:val="36"/></w:rPr><w:t>Direct override直接覆盖</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let imported = docx_to_writer(&replace_parts(&[
        ("word/styles.xml", styles),
        ("word/document.xml", document),
    ]))
    .unwrap();
    let paragraph = paragraph(&imported.body[0]);
    assert_eq!(paragraph.alignment, Alignment::Right);
    assert_eq!(paragraph.spacing.before, 6.0);
    assert_eq!(paragraph.spacing.after, 9.0);
    assert!(paragraph.runs[0].bold && paragraph.runs[0].italic);
    assert_eq!(paragraph.runs[0].font_size, Some(14.0));
    assert_eq!(paragraph.runs[0].text, "Inherited");
    assert_eq!(
        paragraph.runs[0].font_family.as_deref(),
        Some("Times New Roman")
    );
    assert_eq!(paragraph.runs[1].text, "继承中文");
    assert_eq!(paragraph.runs[1].font_family.as_deref(), Some("FangSong"));
    assert!(paragraph.runs[1].bold && paragraph.runs[1].italic);
    assert_eq!(paragraph.runs[1].font_size, Some(14.0));
    assert_eq!(paragraph.runs[2].text, "Direct override");
    assert_eq!(
        paragraph.runs[2].font_family.as_deref(),
        Some("Times New Roman")
    );
    assert_eq!(paragraph.runs[3].text, "直接覆盖");
    assert_eq!(paragraph.runs[3].font_family.as_deref(), Some("FangSong"));
    for run in &paragraph.runs[2..] {
        assert!(!run.bold && !run.italic);
        assert!(run.underline);
        assert_eq!(run.color.as_deref(), Some("#123456"));
        assert_eq!(run.font_size, Some(18.0));
    }
    let format = &imported.professional.paragraph_formats[0];
    assert_eq!(format.start_indent_pt, Some(9.0));
    assert_eq!(format.end_indent_pt, Some(12.0));
    assert_eq!(format.first_line_indent_pt, Some(21.0));
    assert_eq!(format.line_height_pt, Some(20.0));

    let exported = writer_to_docx(&imported).unwrap();
    let xml = part(&exported, "word/document.xml");
    assert!(xml.contains("w:firstLine=\"420\""));
    assert!(xml.contains("w:left=\"180\""));
    assert!(xml.contains("w:right=\"240\""));
    assert!(xml.contains("w:line=\"400\" w:lineRule=\"exact\""));
    let again = docx_to_writer(&exported).unwrap();
    let format = &again.professional.paragraph_formats[0];
    assert_eq!(format.line_height_pt, Some(20.0));
    assert_eq!(format.first_line_indent_pt, Some(21.0));
}

#[test]
fn heading_fallback_preserves_weight_and_sizes_across_saves() {
    let mut doc = WriterDocument::default();
    for level in 1..=6 {
        doc.add_heading("Plain", level);
    }
    let mut bytes = writer_to_docx(&doc).unwrap();
    for _ in 0..2 {
        let reopened = docx_to_writer(&bytes).unwrap();
        assert_eq!(reopened.body.len(), 6);
        for (block, size) in reopened.body.iter().zip([24., 20., 18., 16., 14., 12.]) {
            let Block::Heading(h) = block else {
                panic!("missing heading")
            };
            assert_eq!(h.runs[0].font_size, Some(size));
            assert!(!h.runs[0].bold);
        }
        bytes = writer_to_docx(&reopened).unwrap();
    }
}

#[test]
fn missing_heading_style_preserves_defaults_and_defined_heading_keeps_overrides() {
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="23"/></w:rPr></w:rPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="Heading2"><w:rPr><w:b/><w:sz w:val="33"/></w:rPr></w:style>
        </w:styles>"#;
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Fallback</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Custom</w:t></w:r>
        <w:r><w:rPr><w:b w:val="0"/><w:sz w:val="28"/></w:rPr><w:t>Override</w:t></w:r></w:p>
        </w:body></w:document>"#;
    let mut bytes = replace_parts(&[("word/document.xml", document), ("word/styles.xml", styles)]);
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        let [Block::Heading(first), Block::Heading(second)] = doc.body.as_slice() else {
            panic!("expected two headings");
        };
        let runs = first
            .runs
            .iter()
            .chain(&second.runs)
            .map(|r| (r.text.as_str(), r.bold, r.font_size))
            .collect::<Vec<_>>();
        assert_eq!(
            runs,
            [
                ("Fallback", false, Some(11.5)),
                ("Custom", true, Some(16.5)),
                ("Override", false, Some(14.))
            ]
        );
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn keep_next_inherits_and_direct_false_survives_resave() {
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:style w:type="paragraph" w:styleId="Base"><w:pPr><w:keepNext/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Caption"><w:basedOn w:val="Base"/></w:style>
        <w:style w:type="paragraph" w:styleId="Heading2"><w:basedOn w:val="Base"/></w:style>
        </w:styles>"#;
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:pPr><w:pStyle w:val="Caption"/></w:pPr><w:r><w:t>Caption</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/><w:keepNext w:val="off"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>
        <w:p><w:r><w:t>Body</w:t></w:r></w:p>
        </w:body></w:document>"#;
    let mut bytes = replace_parts(&[("word/document.xml", document), ("word/styles.xml", styles)]);
    for _ in 0..2 {
        let model = docx_to_writer(&bytes).unwrap();
        assert!(matches!(model.body[1], Block::Heading(_)));
        let formats = &model.professional.paragraph_formats;
        assert_eq!(formats[0].keep_next, Some(true));
        assert_eq!(formats[1].keep_next, Some(false));
        assert_eq!(formats[2].keep_next, None);
        let preview = syntra_export::pdf::document_to_reader_html(
            &serde_json::to_value(&model).unwrap(),
            "writer",
        )
        .unwrap();
        assert!(preview.html.contains(r#";break-after:avoid">"#));
        assert!(preview.html.contains(r#";break-after:auto">"#));
        bytes = writer_to_docx(&model).unwrap();
        let xml = part(&bytes, "word/document.xml");
        assert_eq!(xml.matches("<w:keepNext/>").count(), 1);
        assert!(xml.contains(r#"<w:pStyle w:val="Heading2"/><w:keepNext w:val="0"/>"#));
    }
}

#[test]
fn minimum_line_spacing_survives_rendering_and_docx_round_trip() {
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:pPr><w:spacing w:line="17" w:lineRule="atLeast"/></w:pPr>
        <w:r><w:rPr><w:sz w:val="27"/></w:rPr><w:t>Title</w:t></w:r></w:p>
        <w:p><w:r><w:t>First paragraph</w:t></w:r></w:p>
        </w:body></w:document>"#;
    let model = docx_to_writer(&replace_parts(&[("word/document.xml", document)])).unwrap();
    let format = &model.professional.paragraph_formats[0];
    assert!(format.line_height_at_least);
    assert_eq!(format.line_height_pt, Some(0.85));
    let preview = syntra_export::pdf::document_to_reader_html(
        &serde_json::to_value(&model).unwrap(),
        "writer",
    )
    .unwrap();
    assert!(preview.html.contains(r#"class="writer-minimum-line""#));
    let xml = part(&writer_to_docx(&model).unwrap(), "word/document.xml");
    assert!(xml.contains(r#"w:line="17" w:lineRule="atLeast""#));
}

#[test]
fn docx_theme_east_asia_font_and_continued_chinese_start_are_preserved() {
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:eastAsia="SimSun"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:styleId="Normal" w:default="1"><w:rPr><w:rFonts w:eastAsiaTheme="minorEastAsia"/></w:rPr></w:style></w:styles>"#;
    let theme = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Test"><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:font script="Hans" typeface="宋体"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;
    let document = part(TYPOGRAPHY, "word/document.xml").replace("</w:body>", "<w:p><w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t>Continued</w:t></w:r></w:p></w:body>");
    let relationships = part(TYPOGRAPHY, "word/_rels/document.xml.rels").replace(
        "</Relationships>",
        r#"<Relationship Id="theme" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/></Relationships>"#,
    );
    let imported = docx_to_writer(&replace_parts(&[
        ("word/_rels/document.xml.rels", &relationships),
        ("word/styles.xml", styles),
        ("word/theme/theme1.xml", theme),
        ("word/document.xml", &document),
    ]))
    .unwrap();
    assert_eq!(
        paragraph(&imported.body[1]).runs[0].font_family.as_deref(),
        Some("宋体")
    );
    assert_eq!(list_labels(&imported), ["二、", "三、"]);
    let again = docx_to_writer(&writer_to_docx(&imported).unwrap()).unwrap();
    assert_eq!(list_labels(&again), ["二、", "三、"]);
}

#[test]
fn body_num_pages_keeps_one_offset_and_replaces_only_recognized_caches() {
    use syntra_doc_engine::writer::{OBJECT, replace_writer_runs};
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
    <w:body><w:p>
      <w:r><w:t>Before</w:t></w:r>
      <w:fldSimple w:instr=" NUMPAGES \# &quot;000&quot; "><w:r><w:rPr><w:b/></w:rPr><w:t>994</w:t></w:r><w:r><w:t>995</w:t></w:r></w:fldSimple>
      <w:r><w:t>Middle</w:t><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText> NUM</w:instrText></w:r><w:r><w:instrText>PAGES \* ROMAN </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:rPr><w:i/></w:rPr><w:t>996</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/><w:t>After</w:t></w:r>
      <w:fldSimple w:instr="numpages"/>
      <w:fldSimple w:instr="AUTHOR"><w:r><w:t>Author</w:t></w:r></w:fldSimple>
      <w:r><w:fldChar w:fldCharType="begin"/><w:instrText>NUMPAGES</w:instrText><w:fldChar w:fldCharType="end"/></w:r>
    </w:p></w:body></w:document>"#;
    let mut bytes = replace_parts(&[("word/document.xml", xml)]);
    for _ in 0..3 {
        let mut doc = docx_to_writer(&bytes).unwrap();
        assert_eq!(doc.find_replace(OBJECT, "lost"), 0);
        let runs = &paragraph(&doc.body[0]).runs;
        assert_eq!(
            runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            [
                "Before", OBJECT, "Middle", OBJECT, "After", OBJECT, "Author", OBJECT
            ]
        );
        assert!(runs[1].bold && runs[3].italic);
        let mut state = syntra_doc_engine::writer::SequenceState::default();
        let counts = runs
            .iter()
            .filter_map(|r| r.field.as_deref())
            .map(|f| {
                state
                    .render(
                        f,
                        syntra_doc_engine::writer::PageCounters {
                            total: 12,
                            ..Default::default()
                        },
                    )
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(counts, ["012", "XII", "12", "12"]);
        let value = serde_json::to_value(runs).unwrap();
        let edited = replace_writer_runs(
            value.as_array().unwrap(),
            &format!("Before{OBJECT}!Middle{OBJECT}After{OBJECT}Author{OBJECT}"),
        );
        assert_eq!(edited.iter().filter(|r| !r["field"].is_null()).count(), 4);
        assert!(
            edited
                .iter()
                .all(|r| r["field"].is_null() || r["text"] == OBJECT)
        );
        bytes = writer_to_docx(&doc).unwrap();
        let saved = part(&bytes, "word/document.xml");
        assert_eq!(saved.matches("NUMPAGES").count(), 4);
        assert!(!saved.contains("994") && !saved.contains("995") && !saved.contains("996"));
    }
}

#[test]
fn list_spelling_uses_level_language_then_paragraph_mark_then_defaults() {
    let numbering = part(TYPOGRAPHY, "word/numbering.xml");
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:lang w:val="es-ES"/></w:rPr></w:rPrDefault></w:docDefaults></w:styles>"#;
    for (format, level, mark, expected) in [
        ("cardinalText", "", "", "Dos、"),
        ("cardinalText", "", "fr-FR", "Deux、"),
        ("cardinalText", "zh-CN", "fr-FR", "二、"),
        ("ordinalText", "", "uk-UA", "Другий、"),
        ("ordinal", "uk-UA", "fr-FR", "2-ий、"),
        ("ordinalText", "ko-KP", "tr-TR", "둘째、"),
        ("cardinalText", "", "ko-KR", "이、"),
        ("ordinal", "ko-KR", "", "2번째、"),
        ("ordinalText", "tr-CY", "vi-VN", "İkinci、"),
        ("cardinalText", "tr-TR", "", "İki、"),
        ("ordinal", "", "tr-CY", "2.、"),
        ("ordinalText", "vi-VN", "ko-KR", "Thứ nhì、"),
        ("cardinalText", "vi-VN", "tr-TR", "Hai、"),
        ("ordinal", "", "vi-VN", "thứ 2、"),
        ("ordinal", "ar-EG", "hi-IN", "٢、"),
        ("ordinalText", "ff-Adlm-GN", "ff-Latn-GN", "𞤍𞤭𞤯𞤢𞤩𞤮、"),
        ("cardinalText", "", "ff-Adlm-SN", "𞤍𞤭𞤯𞤭、"),
        ("ordinal", "ff-Adlm", "ff-Latn", "𞥒.、"),
        ("ordinalText", "ff-Latn-GN", "ff-Adlm", "Ɗiɗaɓo、"),
        ("ordinalText", "hi-Latn-IN", "hi-Deva-IN", "Dūsarā、"),
        ("cardinalText", "", "hi-Latn-IN", "Dō、"),
        ("ordinal", "hi-Latn", "hi-IN", "2rā、"),
        ("ordinalText", "hi-Deva-IN", "hi-Latn-IN", "दूसरा、"),
        ("ordinalText", "", "sr-Latn-RS", "Drugi、"),
        ("ordinalText", "sr-ME", "sr-Cyrl-ME", "Drugi、"),
        ("ordinalText", "sr-Cyrl-ME", "sr-ME", "Други、"),
        ("ordinalText", "chr-Cher-US", "en-US", "Ꮤꮅꮑ、"),
        ("ordinalText", "", "chr-US", "Ꮤꮅꮑ、"),
        ("ordinalText", "chr-Latn-US", "chr-US", "2、"),
        ("ordinalText", "", "zh-Latn-TW", "2、"),
        ("ordinalText", "id-ID", "fi-FI", "Kedua、"),
        ("cardinalText", "", "az-Latn-AZ", "İki、"),
        ("ordinalText", "az-Cyrl-AZ", "az-Latn-AZ", "Икинҹи、"),
        ("cardinalText", "", "az-RU", "Ики、"),
        ("ordinal", "az-Cyrl", "az-Latn", "2-ҹи、"),
        ("ordinalText", "az-Arab-IQ", "az-Latn-IR", "ایکینجی、"),
        ("cardinalText", "", "az-IR", "ایکی、"),
        ("ordinal", "az-IQ", "az-Latn", "۲-جی、"),
        ("ordinalText", "az-Latn-IR", "az-Arab", "İkinci、"),
        ("ordinalText", "ms-Arab-MY", "ms-Latn-MY", "کدوا、"),
        ("ordinalText", "kk-Arab-KZ", "kk-KZ", "ەكىنشى、"),
        ("cardinalText", "", "kk-CN", "ەكى、"),
        ("ordinalText", "kk-Cyrl-CN", "kk-CN", "Екінші、"),
        ("ordinal", "kk-MN", "kk-KZ", "2-ءشى、"),
        ("ordinalText", "ky-Arab-TR", "ky-TR", "ەكىنچى、"),
        ("cardinalText", "", "ky-CN", "ەكى、"),
        ("ordinalText", "ky-Cyrl-CN", "ky-CN", "Экинчи、"),
        ("ordinalText", "ky-Latn-KG", "ky-KG", "Ekinchi、"),
        ("cardinalText", "", "ky-TR", "Eki、"),
        ("ordinal", "ky-Latn", "ky-KG", "2-、"),
        ("ordinalText", "ky-Cyrl-TR", "ky-TR", "Экинчи、"),
        ("cardinalText", "", "ms-CC", "دوا、"),
        ("ordinal", "ms-Arab", "ms-MY", "ک-2、"),
        ("ordinalText", "ms-Latn-CC", "ms-CC", "Kedua、"),
        ("ordinal", "az-Latn-RU", "az-RU", "2-ci、"),
        ("cardinalText", "cs-CZ", "el-GR", "Dva、"),
        ("ordinalText", "cs-CZ", "ro-MD", "Druhý、"),
        ("ordinalText", "", "ro-MD", "Al doilea、"),
        ("ordinalText", "sl-SI", "sk-SK", "Drugi、"),
        ("ordinalText", "", "sk-SK", "Druhý、"),
        ("ordinalText", "mt-MT", "cs-CZ", "Tieni、"),
        ("ordinalText", "", "ba-RU", "Икенсе、"),
        ("ordinalText", "cv-RU", "ru-RU", "Иккӗмӗш、"),
        ("ordinalText", "bn-IN", "hi-IN", "দ্বিতীয়、"),
        ("ordinalText", "", "kn-IN", "ಎರಡನೇ、"),
        ("ordinalText", "ml-IN", "kn-IN", "രണ്ടാം、"),
        ("ordinalText", "", "mr-IN", "दुसरा、"),
        ("ordinalText", "or-IN", "hi-IN", "ଦ୍ୱିତୀୟ、"),
        ("ordinalText", "kl-GL", "en-US", "Aappaa、"),
        ("ordinalText", "pa-Arab-IN", "pa-IN", "دوجا、"),
        ("cardinalText", "", "pa-PK", "دو、"),
        ("ordinalText", "pa-Guru-PK", "pa-PK", "ਦੂਜਾ、"),
        ("ordinal", "pa-PK", "pa-IN", "۲واں、"),
        ("ordinalText", "pa-Guru-IN", "ur-PK", "ਦੂਜਾ、"),
        ("ordinalText", "", "te-IN", "రెండవ、"),
        ("ordinalText", "ur-PK", "ar-EG", "دوسرا、"),
        ("ordinal", "bn-BD", "hi-IN", "২য়、"),
        ("ordinalText", "fa-IR", "et-EE", "دوم、"),
        ("ordinalText", "", "hy-AM", "Երկրորդ、"),
        ("ordinalText", "ka-GE", "nn-NO", "Მეორე、"),
        ("ordinalText", "", "lv-LV", "Otrais、"),
        ("ordinalText", "mk-MK", "lv-LV", "Втор、"),
        ("ordinalText", "nn-NO", "ka-GE", "Andre、"),
        ("ordinalText", "et-EE", "hy-AM", "Teine、"),
    ] {
        let numbering = numbering.replace("chineseCounting", format);
        let lang = |tag: &str| {
            if tag.is_empty() {
                String::new()
            } else {
                format!(r#"<w:rPr><w:lang w:val="{tag}"/></w:rPr>"#)
            }
        };
        let num = numbering.replace("</w:lvl>", &format!("{}</w:lvl>", lang(level)));
        let body = part(TYPOGRAPHY, "word/document.xml")
            .replace("</w:numPr>", &format!("</w:numPr>{}", lang(mark)));
        let doc = docx_to_writer(&replace_parts(&[
            ("word/numbering.xml", &num),
            ("word/document.xml", &body),
            ("word/styles.xml", styles),
        ]))
        .unwrap();
        let saved = writer_to_docx(&doc).unwrap();
        let again = docx_to_writer(&saved).unwrap();
        let saved_body = part(&saved, "word/document.xml");
        for (current, xml) in [(&doc, &body), (&again, &saved_body)] {
            assert_eq!(list_labels(current), [expected]);
            let mut warnings = current
                .metadata
                .import_diagnostics
                .iter()
                .filter(|entry| entry.location.ends_with("/numFmt"));
            let language = if level.is_empty() { mark } else { level };
            if matches!(language, "chr-Latn-US" | "zh-Latn-TW") {
                let warning = warnings.next().expect("missing script fallback diagnostic");
                assert_eq!(warning.part, "word/numbering.xml");
                let (_, rest) = xml.split_once(r#"<w:numId w:val=""#).unwrap();
                let (id, _) = rest.split_once('"').unwrap();
                assert_eq!(warning.location, format!("num[{id}]/lvl[0]/numFmt"));
                assert!(warning.message.contains(language));
            }
            assert!(warnings.next().is_none(), "{language}");
        }
    }
}

#[test]
fn custom_list_levels_expand_the_template_once() {
    let numbering = part(TYPOGRAPHY, "word/numbering.xml")
        .replace(r#"w:val="chineseCounting""#, r#"w:val="custom" w:format="%1""#)
        .replace("</w:abstractNum>", r#"<w:lvl w:ilvl="1"><w:start w:val="28"/><w:numFmt w:val="custom" w:format="[A]"/><w:lvlText w:val="%1.%2"/></w:lvl></w:abstractNum>"#);
    let document = part(TYPOGRAPHY, "word/document.xml").replace(
        "<w:sectPr>",
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Nested</w:t></w:r></w:p><w:sectPr>"#);
    let imported = docx_to_writer(&replace_parts(&[
        ("word/numbering.xml", &numbering),
        ("word/document.xml", &document),
    ]))
    .unwrap();
    assert_eq!(list_labels(&imported), ["%2、", "%2.[AB]"]);
    let bytes = writer_to_docx(&imported).unwrap();
    assert!(!part(&bytes, "word/document.xml").contains("%2.[AB]"));
    assert!(part(&bytes, "word/numbering.xml").contains(r#"w:val="custom" w:format="[A]""#));
    assert_eq!(
        list_labels(&docx_to_writer(&bytes).unwrap()),
        ["%2、", "%2.[AB]"]
    );
}

#[test]
fn docx_export_keeps_chinese_numbering_separate_from_the_editable_text() {
    let imported = docx_to_writer(TYPOGRAPHY).unwrap();
    let exported = writer_to_docx(&imported).unwrap();
    let xml = part(&exported, "word/document.xml");
    assert!(xml.contains("w:firstLineChars=\"200\""));
    assert!(xml.contains("w:firstLine=\"480\""));
    assert!(part(&exported, "word/styles.xml").contains("w:eastAsia=\"SimSun\""));
    let again = docx_to_writer(&exported).unwrap();
    assert!(xml.contains("<w:numPr>"));
    assert!(!xml.contains("二、"));
    assert_eq!(list_labels(&again), ["二、"]);
    let txt = again.project_text(syntra_doc_engine::writer::TextProjection {
        standalone: true,
        ..Default::default()
    });
    assert!(txt.contains("二、\t特殊说明"));
    let preview = syntra_export::pdf::document_to_reader_html(
        &serde_json::to_value(again).unwrap(),
        "writer",
    )
    .unwrap();
    assert_eq!(preview.html.matches("二、").count(), 1);
}

#[test]
fn writer_old_professional_layout_without_paragraph_formats_remains_readable() {
    let mut value = serde_json::to_value(WriterDocument::new("Old document".into())).unwrap();
    value["professional"]
        .as_object_mut()
        .unwrap()
        .remove("paragraph_formats");
    let document: WriterDocument = serde_json::from_value(value).unwrap();
    assert!(document.professional.paragraph_formats.is_empty());
}

#[test]
fn docx_document_grid_scales_auto_spacing_but_respects_overrides_and_table_cells() {
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:rPr><w:snapToGrid w:val="0"/></w:rPr></w:pPr><w:r><w:t>Grid default</w:t></w:r></w:p>
      <w:p><w:pPr><w:snapToGrid w:val="0"/></w:pPr><w:r><w:t>Grid disabled</w:t></w:r></w:p>
      <w:p><w:pPr><w:snapToGrid/><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>Exact wins</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Heading1"/><w:snapToGrid/></w:pPr><w:r><w:t>Grid heading</w:t></w:r></w:p>
      <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Table excludes grid</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
      <w:p><w:r><w:t>After table</w:t></w:r></w:p>
      <w:sectPr><w:docGrid w:type="lines" w:linePitch="312" w:charSpace="0"/></w:sectPr>
    </w:body></w:document>"#;
    let imported = docx_to_writer(&replace_parts(&[("word/document.xml", document)])).unwrap();
    let format_for = |block_id| {
        imported
            .professional
            .paragraph_formats
            .iter()
            .find(|format| format.block_id == block_id)
            .unwrap()
    };
    let automatic = paragraph(&imported.body[0]);
    assert_eq!(automatic.spacing.line_height, 1.5);
    assert!((format_for(automatic.id).line_height_pt.unwrap() - 23.4).abs() < 0.0001);
    assert!(
        format_for(paragraph(&imported.body[1]).id)
            .line_height_pt
            .is_none()
    );
    assert_eq!(
        format_for(paragraph(&imported.body[2]).id).line_height_pt,
        Some(20.0)
    );
    let Block::Heading(heading) = &imported.body[3] else {
        panic!("expected heading");
    };
    assert!((format_for(heading.id).line_height_pt.unwrap() - 23.4).abs() < 0.0001);
    let Block::Table(table) = &imported.body[4] else {
        panic!("expected table");
    };
    assert!(
        format_for(paragraph(&table.rows[0].cells[0].blocks[0]).id)
            .line_height_pt
            .is_none()
    );
    assert!(
        (format_for(paragraph(&imported.body[5]).id)
            .line_height_pt
            .unwrap()
            - 23.4)
            .abs()
            < 0.0001
    );
}

#[test]
fn standard_table_grid_preserves_measured_and_automatic_columns() {
    let grid = r#"<w:tblGrid><w:gridCol w:w="1500"/><w:gridCol/><w:tblGridChange w:id="1"><w:tblGrid><w:gridCol w:w="750"/></w:tblGrid></w:tblGridChange></w:tblGrid>"#;
    for imported_grid in [grid, ""] {
        let source = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>{imported_grid}<w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl></w:body></w:document>"#
        );
        let bytes = replace_parts(&[("word/document.xml", &source)]);
        let writer = docx_to_writer(&bytes).unwrap();
        let exported = writer_to_docx(&writer).unwrap();
        let xml = part(&exported, "word/document.xml");
        let grid = xml
            .split_once("<w:tblGrid>")
            .unwrap()
            .1
            .split_once("</w:tblGrid>")
            .unwrap()
            .0;
        assert_eq!(grid.matches("<w:gridCol").count(), 2);
        assert_eq!(grid.contains(r#"w:w="1500""#), source.contains("1500"));
    }
}

#[test]
fn script_fonts_follow_their_own_style_chain_and_survive_one_edit() {
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorAscii" w:hAnsiTheme="majorHAnsi" w:eastAsiaTheme="minorEastAsia" w:cstheme="minorBidi"/><w:sz w:val="24"/><w:szCs w:val="32"/></w:rPr></w:rPrDefault></w:docDefaults>
      <w:style w:type="paragraph" w:styleId="Parent"><w:rPr><w:rFonts w:ascii="A"/></w:rPr></w:style>
      <w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Parent"/><w:rPr><w:sz w:val="28"/></w:rPr></w:style>
      <w:style w:type="character" w:styleId="Accent"><w:rPr><w:rFonts w:hAnsi="B"/><w:i/></w:rPr></w:style>
    </w:styles>"#;
    let theme = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Test"><a:majorFont><a:latin typeface="High"/></a:majorFont><a:minorFont><a:latin typeface="Latin"/><a:ea typeface=""/><a:cs typeface=""/><a:font script="Hant" typeface="Traditional"/><a:font script="Hans" typeface="Simplified"/><a:font script="Hebr" typeface="Hebrew"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;
    let settings = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:themeFontLang w:eastAsia="zh-Hant" w:bidi="he-IL"/></w:settings>"#;
    let rels = part(TYPOGRAPHY, "word/_rels/document.xml.rels").replace("</Relationships>",
        r#"<Relationship Id="theme" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/><Relationship Id="settings" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/></Relationships>"#);
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:t>AéΩ中𠀀가👩‍💻</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Child"/></w:pPr><w:r><w:rPr><w:rStyle w:val="Accent"/></w:rPr><w:t>Xé中</w:t></w:r><w:r><w:rPr><w:rStyle w:val="Accent"/><w:rFonts w:ascii="Direct"/></w:rPr><w:t>Yé</w:t></w:r></w:p>
      <w:p><w:r><w:rPr><w:bCs/><w:rtl/></w:rPr><w:t>שלום</w:t></w:r><w:r><w:rPr><w:rFonts w:cs="CS"/><w:iCs/><w:szCs w:val="36"/><w:cs/></w:rPr><w:t>CS42</w:t></w:r></w:p>
      <w:p><w:r><w:rPr><w:rFonts w:hint="eastAsia"/><w:lang w:eastAsia="zh-CN"/></w:rPr><w:t>Ωé→</w:t></w:r><w:r><w:rPr><w:rFonts w:hint="default"/></w:rPr><w:t>Ωé→</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let package = |theme: &str| {
        replace_parts(&[
            ("word/styles.xml", styles),
            ("word/theme/theme1.xml", theme),
            ("word/settings.xml", settings),
            ("word/_rels/document.xml.rels", &rels),
            ("word/document.xml", xml),
        ])
    };
    let check = |doc: &WriterDocument, edited: bool| {
        let fonts = |i: usize| {
            paragraph(&doc.body[i])
                .runs
                .iter()
                .map(|r| (r.text.as_str(), r.font_family.as_deref().unwrap()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            fonts(0),
            [("Aé", "Latin"), ("Ω", "High"), ("中𠀀가👩‍💻", "Traditional")]
        );
        assert_eq!(
            fonts(1),
            [
                ("X", "A"),
                ("é", "B"),
                ("中", "Traditional"),
                (if edited { "YZ" } else { "Y" }, "Direct"),
                ("é", "B")
            ]
        );
        assert!(
            paragraph(&doc.body[1])
                .runs
                .iter()
                .all(|r| r.font_size == Some(14.) && r.italic)
        );
        assert_eq!(fonts(2), [("שלום", "Hebrew"), ("CS42", "CS")]);
        let rtl = &paragraph(&doc.body[2]).runs[0];
        assert!(rtl.rtl && rtl.bold && !rtl.italic && rtl.font_size == Some(16.));
        let cs = &paragraph(&doc.body[2]).runs[1];
        assert!(cs.complex_script && !cs.rtl && !cs.bold && cs.italic && cs.font_size == Some(18.));
        assert_eq!(fonts(3), [("Ωé→", "Traditional"), ("Ωé→", "High")]);
    };
    let mut doc = docx_to_writer(&package(theme)).unwrap();
    check(&doc, false);
    let Block::Paragraph(p) = &mut doc.body[1] else {
        unreachable!()
    };
    p.runs[3].text.push('Z');
    let exported = writer_to_docx(&doc).unwrap();
    let main = part(&exported, "word/document.xml");
    assert!(main.contains(r#"<w:sz w:val="36"/><w:szCs w:val="36"/>"#));
    assert!(main.contains("<w:b/><w:bCs/>"));
    assert!(main.contains("<w:i/><w:iCs/>"));
    check(&docx_to_writer(&exported).unwrap(), true);
    let json = serde_json::to_vec(&docx_to_writer(&exported).unwrap()).unwrap();
    let mut persisted: WriterDocument = serde_json::from_slice(&json).unwrap();
    let again = writer_to_docx(&persisted).unwrap();
    check(&docx_to_writer(&again).unwrap(), true);
    for file in [
        "word/styles.xml",
        "word/theme/theme1.xml",
        "word/settings.xml",
        "word/document.xml",
    ] {
        assert_eq!(part(&exported, file), part(&again, file), "{file}");
    }
    // Edit only the emitted style and theme parts, leaving document.xml alone.
    let switched = part(&again, "word/theme/theme1.xml")
        .replace("Traditional", "Replacement")
        .replace("Latin", "New Latin")
        .replace("High", "New High")
        .replace("Hebrew", "New Hebrew");
    let changed = part(&again, "word/styles.xml")
        .replace(r#"w:ascii="A""#, r#"w:ascii="Parent2""#)
        .replace(r#"w:hAnsi="B""#, r#"w:hAnsi="Accent2""#)
        .replace(r#"w:val="28""#, r#"w:val="30""#);
    let restyled = docx_to_writer(&rewrite(
        &again,
        &[
            ("word/styles.xml", &changed),
            ("word/theme/theme1.xml", &switched),
        ],
    ))
    .unwrap();
    let faces = |i: usize| {
        paragraph(&restyled.body[i])
            .runs
            .iter()
            .map(|r| r.font_family.as_deref().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(faces(0), ["New Latin", "New High", "Replacement"]);
    assert_eq!(
        faces(1),
        ["Parent2", "Accent2", "Replacement", "Direct", "Accent2"]
    );
    assert!(
        paragraph(&restyled.body[1])
            .runs
            .iter()
            .all(|r| r.font_size == Some(15.))
    );
    assert_eq!(faces(2), ["New Hebrew", "CS"]);
    assert_eq!(faces(3), ["Replacement", "New High"]);
    let Block::Paragraph(p) = &mut persisted.body[1] else {
        unreachable!()
    };
    p.runs[0].font_family = Some("Local".into());
    p.runs[0].italic = false;
    p.runs[0].font_size = Some(21.);
    let local = writer_to_docx(&persisted).unwrap();
    let local = docx_to_writer(&rewrite(&local, &[("word/styles.xml", &changed)])).unwrap();
    let runs = &paragraph(&local.body[1]).runs;
    assert_eq!(runs[0].font_family.as_deref(), Some("Local"));
    assert!(!runs[0].italic && runs[0].font_size == Some(21.));
    assert!(runs[1].italic && runs[1].font_size == Some(15.));
    persisted
        .professional
        .styles
        .as_mut()
        .unwrap()
        .named
        .get_mut("Parent")
        .unwrap()
        .parent = Some("Child".into());
    assert!(writer_to_docx(&persisted).unwrap_err().contains("cycle"));
    let altered = docx_to_writer(&package(&theme.replace("Hant", "Jpan"))).unwrap();
    assert_ne!(
        paragraph(&altered.body[0])
            .runs
            .last()
            .unwrap()
            .font_family
            .as_deref(),
        Some("Traditional")
    );
}

#[test]
fn cross_run_clusters_keep_base_style_and_scalar_revision_offsets() {
    use syntra_doc_engine::writer::{ReviewDecision, reviewed_document};
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Latin" w:hAnsi="West" w:eastAsia="East"/></w:rPr></w:rPrDefault></w:docDefaults>
    </w:styles>"#;
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>e</w:t></w:r>
      <w:r><w:rPr><w:i/><w:rFonts w:hAnsi="Other"/></w:rPr><w:t>́Ω</w:t></w:r>
      <w:r><w:t>👩</w:t></w:r><w:r><w:t>🏽</w:t></w:r><w:r><w:t>‍</w:t></w:r><w:r><w:t>💻</w:t></w:r>
      <w:ins w:id="5" w:author="Pat"><w:r><w:t>Z</w:t></w:r></w:ins></w:p>
      <w:p><w:r><w:t>a</w:t></w:r><w:del w:id="6" w:author="Eli"><w:r><w:delText>̈</w:delText></w:r></w:del><w:r><w:t>B</w:t></w:r></w:p>
      <w:p><w:del w:id="7" w:author="Kim"><w:r><w:delText>e</w:delText></w:r><w:r><w:delText>́</w:delText></w:r></w:del></w:p>
    </w:body></w:document>"#;
    let mut doc = docx_to_writer(&replace_parts(&[
        ("word/styles.xml", styles),
        ("word/document.xml", xml),
    ]))
    .unwrap();
    for _ in 0..2 {
        let runs = &paragraph(&doc.body[0]).runs;
        assert_eq!(
            runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["é", "Ω", "👩🏽‍💻", "Z"]
        );
        assert!(runs[0].bold && !runs[0].italic);
        assert!(!runs[1].bold && runs[1].italic);
        assert_eq!(
            runs.iter()
                .map(|r| r.font_family.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["Latin", "Other", "East", "Latin"]
        );
        let marks = &doc.professional.revisions;
        assert_eq!(marks.len(), 3);
        assert_eq!((marks[0].offset, marks[0].text.as_str()), (Some(7), "Z"));
        assert_eq!(marks[1].offset, Some(1));
        assert_eq!(marks[2].deleted_runs.len(), 1);
        assert_eq!(marks[2].deleted_runs[0].text, "é");
        let restored = reviewed_document(doc.clone(), ReviewDecision::Reject).unwrap();
        assert_eq!(paragraph(&restored.body[0]).runs.last().unwrap().text, "👩🏽‍💻");
        let restored = &paragraph(&restored.body[1]).runs;
        assert_eq!(restored[0].text, "ä");
        assert_eq!(restored[0].font_family.as_deref(), Some("Latin"));
        assert_eq!(restored[1].text, "B");
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    }
}

#[test]
fn all_run_partitions_of_marks_flags_and_emoji_preserve_cluster_ownership() {
    use syntra_doc_engine::writer::{TextRun, join_run_graphemes};
    // Independent expected cluster boundaries. A flag pair can change when
    // the preceding run ends on an odd regional indicator.
    let clusters = ["é", "🇨🇳", "🇯🇵", "👩🏽‍💻", "X"];
    let text = clusters.concat();
    for mask in 0..(1 << (text.chars().count() - 1)) {
        let mut runs = Vec::<TextRun>::new();
        let mut owners = Vec::new();
        for (i, c) in text.chars().enumerate() {
            if i == 0 || mask & (1 << (i - 1)) != 0 {
                let mut r = TextRun::plain("");
                r.font_size = Some(10. + i as f32);
                runs.push(r);
            }
            let r = runs.last_mut().unwrap();
            owners.push(r.font_size);
            r.text.push(c);
        }
        join_run_graphemes(&mut runs);
        let mut i = 0;
        let mut words = clusters.iter();
        for r in &runs {
            assert!(!r.text.is_empty());
            let mut part = r.text.as_str();
            while !part.is_empty() {
                let cluster = words.next().unwrap();
                assert_eq!(r.font_size, owners[i], "mask {mask}");
                part = part.strip_prefix(cluster).unwrap();
                i += cluster.chars().count();
            }
        }
        assert_eq!(i, owners.len());
    }
}

#[test]
fn grapheme_repair_preserves_hyperlinks_objects_and_paragraph_review() {
    use serde_json::json;
    use syntra_doc_engine::writer::{
        ReviewDecision, TextRun, join_run_graphemes, replace_writer_runs, review_changes,
    };
    let mut runs = vec![TextRun::plain("a"), TextRun::plain("́b"), TextRun::plain("̈")];
    for run in &mut runs[1..] {
        run.link = Some("https://example.org".into());
    }
    join_run_graphemes(&mut runs);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].text, "a");
    assert_eq!(runs[1].text, "́b̈");
    assert!(runs[1].link.is_some());
    let value = json!({"body":[{"type":"Paragraph","runs":[{"text":"A","bold":true}]},
        {"type":"Paragraph","runs":[{"text":"́B","italic":true}]}],"professional":{"revisions":[
        {"id":uuid::Uuid::new_v4(),"block_index":0,"offset":1,"paragraph":"Separator","kind":"Delete","author":"Pat","text":""}]}});
    let merged = review_changes(&value, None, ReviewDecision::Accept).unwrap();
    assert_eq!(
        merged["body"][0]["runs"],
        json!([{"text":"Á","bold":true},{"text":"B","italic":true}])
    );
    for field in ["note", "picture"] {
        let source = json!([{"text":"A"},{"text":"￼",field:{"id":42}},{"text":"́B"}]);
        let edited = replace_writer_runs(source.as_array().unwrap(), "A￼́B!");
        assert_eq!(edited[1], source[1]);
        assert_eq!(edited[2]["text"], "́B!");
    }
}

// The font table deliberately lives outside word/fontTable.xml. Its relationship,
// not an unreferenced part at the usual path, identifies the effective declaration.
fn charset_package(declaration: &str) -> Vec<u8> {
    let rels = part(TYPOGRAPHY,"word/_rels/document.xml.rels").replace("</Relationships>",
        r#"<Relationship Id="typefaces" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable" Target="metadata/faces.xml"/></Relationships>"#);
    let content=part(TYPOGRAPHY,"[Content_Types].xml").replace("</Types>",
        r#"<Override PartName="/word/metadata/faces.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml"/></Types>"#);
    let fonts = format!(
        r#"<f:fonts xmlns:f="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <f:font f:name="Other"><f:charset f:val="86"/></f:font>
        <f:font f:name="East &amp; Asia"><f:charset {declaration}/></f:font>
        </f:fonts>"#
    );
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults><w:rPrDefault><w:rPr>
       <w:rFonts w:ascii="Latin" w:hAnsi="West" w:eastAsia="EAST &amp; Asia" w:hint="eastAsia"/>
       <w:lang w:val="en-US" w:eastAsia="ja-JP"/>
      </w:rPr></w:rPrDefault></w:docDefaults></w:styles>"#;
    let text = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:t>ÿĀſƀɏɐʯʰàḀ</w:t></w:r></w:p>
      <w:p><w:r><w:rPr><w:rFonts w:hint="default"/></w:rPr><w:t>āǎɑ</w:t></w:r></w:p>
      <w:p><w:r><w:rPr><w:lang w:eastAsia="zh-TW"/></w:rPr><w:t>āǎɑàḀ</w:t></w:r></w:p>
      <w:p><w:r><w:rPr><w:rFonts w:eastAsia="Unknown"/></w:rPr><w:t>āǎɑ</w:t></w:r></w:p>
    </w:body></w:document>"#;
    replace_parts(&[
        ("word/metadata/faces.xml", &fonts),
        (
            "word/fontTable.xml",
            &fonts.replace(declaration, r#"f:val="80""#),
        ),
        ("[Content_Types].xml", &content),
        ("word/_rels/document.xml.rels", &rels),
        ("word/styles.xml", styles),
        ("word/document.xml", text),
    ])
}

#[test]
fn charset_drives_only_hinted_latin_extended_and_ipa_before_and_after_an_edit() {
    for (decl, chinese) in [
        (r#"f:val="86""#, true),
        (r#"f:val="88""#, true),
        (r#"f:val="80""#, false),
        (r#"f:val="00""#, false),
        ("", false),
        (r#"f:characterSet="gBk""#, true),
        (r#"f:characterSet="csGB2312""#, true),
        (r#"f:characterSet="Big5" f:val="00""#, true),
        (r#"f:characterSet="windows-936""#, true),
        (r#"f:characterSet="ISO-8859-1" f:val="86""#, false),
    ] {
        let mut doc = docx_to_writer(&charset_package(decl)).unwrap();
        doc.title = "Unrelated edit".into();
        let saved = writer_to_docx(&doc).unwrap();
        assert!(
            part(&saved, "word/_rels/document.xml.rels")
                .contains(r#"fontTable" Target="fontTable.xml""#)
        );
        let table = part(&saved, "word/fontTable.xml");
        if !decl.is_empty() {
            assert!(table.contains("East &amp; Asia"));
            assert!(table.contains(&decl.split_whitespace().next().unwrap().replace("f:", "w:")));
        }
        for document in [&doc, &docx_to_writer(&saved).unwrap()] {
            let families = |i| {
                paragraph(&document.body[i])
                    .runs
                    .iter()
                    .flat_map(|r| r.text.chars().map(|_| r.font_family.as_deref().unwrap()))
                    .collect::<Vec<_>>()
            };
            let east = "EAST & Asia";
            let face = if chinese { east } else { "West" };
            assert_eq!(
                families(0),
                [
                    "West", face, face, face, face, face, face, east, "West", "West"
                ],
                "{decl}"
            );
            assert_eq!(families(1), ["West"; 3], "{decl}");
            assert_eq!(families(2), [east; 5], "{decl}");
            assert_eq!(families(3), ["West"; 3], "{decl}");
        }
    }
}

#[test]
fn changing_only_the_saved_charset_changes_the_selected_face() {
    let original = docx_to_writer(&charset_package(r#"f:val="88""#)).unwrap();
    let saved = writer_to_docx(&original).unwrap();
    let changed = part(&saved, "word/fontTable.xml").replace(r#"w:val="88""#, r#"w:val="80""#);
    let after = docx_to_writer(&rewrite(&saved, &[("word/fontTable.xml", &changed)])).unwrap();
    let before = &paragraph(&original.body[0]).runs[1];
    assert_eq!(before.font_family.as_deref(), Some("EAST & Asia"));
    assert_eq!(before.text, "Āſƀɏɐʯʰ");
    let runs = &paragraph(&after.body[0]).runs;
    assert_eq!(runs[1].text, "Āſƀɏɐʯ");
    assert_eq!(runs[1].font_family.as_deref(), Some("West"));
    assert_eq!(runs[2].text, "ʰ");
    assert_eq!(runs[2].font_family.as_deref(), Some("EAST & Asia"));
    let bad = docx_to_writer(&charset_package(r#"f:val="ZZ""#)).unwrap_err();
    assert_eq!(bad.part, "word/metadata/faces.xml");
    assert_eq!(bad.location, "/fonts");
    assert!(bad.message.contains("Invalid charset"), "{bad}");
}

#[test]
fn regional_fallback_precedes_parsing_and_survives_a_change_of_importer() {
    use syntra_doc_engine::writer::FieldSymbols;
    use syntra_export::docx::docx_to_writer_with_defaults;
    let pair = |decimal, list| FieldSymbols {
        decimal: Some(decimal),
        list: Some(list),
    };
    let de = pair(',', ';');
    let en = pair('.', ',');
    let original = body_field_sample(
        r#"<w:fldSimple w:instr="=SUM(2,5;10) \# 0,00"><w:r><w:t>999</w:t></w:r></w:fldSimple>
       <w:fldSimple w:instr='IF 9,5 &lt; 10,0 "Good" "Bad"'/></w:p><w:p>
       <w:fldSimple w:instr="=PRODUCT(2,5;4)"/>"#,
    );
    let mut doc = docx_to_writer_with_defaults(&original, de).unwrap();
    for _ in 0..3 {
        let p = &doc.professional;
        assert_eq!(p.field_symbols, de);
        assert!(doc.metadata.import_diagnostics.is_empty());
        let plain = doc.clone().bind_body_fields().unwrap();
        let mut text = String::new();
        WriterDocument::visit_paragraphs(&plain.body, &mut |_, _, runs| {
            for run in runs {
                text.push_str(&run.text)
            }
        });
        assert_eq!(text, "12,50Good10");
        let bytes = writer_to_docx(&doc).unwrap();
        doc = docx_to_writer_with_defaults(&bytes, en).unwrap();
    }
    let original = writer_to_docx(&doc).unwrap();
    for (settings, defaults, expected) in [
        ("", de, de),
        (r#"<w:decimalSymbol w:val=","/>"#, en, de),
        (r#"<w:listSeparator w:val=","/>"#, de, en),
        (r#"<w:decimalSymbol w:val="."/>"#, de, pair('.', ';')),
        (r#"<w:listSeparator w:val="|"/>"#, de, pair(',', '|')),
        (
            r#"<w:decimalSymbol w:val="٫"/><w:listSeparator w:val="؛"/>"#,
            de,
            pair('٫', '؛'),
        ),
    ] {
        let xml = format!(
            r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{settings}</w:settings>"#
        );
        let bytes = rewrite(&original, &[("word/settings.xml", &xml)]);
        let doc = docx_to_writer_with_defaults(&bytes, defaults).unwrap();
        assert_eq!(doc.professional.field_symbols, expected, "{settings}");
    }
    assert!(docx_to_writer_with_defaults(&original, pair(',', ',')).is_err());
}

#[test]
fn field_symbols_survive_reopen_and_do_not_change_quoted_text() {
    use syntra_doc_engine::writer::{
        FieldRun, FieldSymbols, PageCounters, PageFormat, RunningText,
    };
    let mut doc = WriterDocument::default();
    doc.add_paragraph("Field settings");
    let mut header = RunningText::from("A");
    header.paragraphs[0].runs.push(
        FieldRun::Formula {
            parts: vec![FieldRun::Text("=ROUND(9999,995;2)".into())],
            format: Some(PageFormat::Picture("0.000,00' net. 0,0'".into())),
        }
        .into(),
    );
    doc.professional.first_section.header = Some(header);
    let symbols = FieldSymbols {
        decimal: Some(','),
        list: Some(';'),
    };
    doc.professional.field_symbols = symbols;
    for _ in 0..3 {
        let bytes = writer_to_docx(&doc).unwrap();
        doc = docx_to_writer(&bytes).unwrap();
        let p = &doc.professional;
        assert_eq!(p.field_symbols, symbols);
        assert!(doc.metadata.import_diagnostics.is_empty());
        let header = p.first_section.header.as_ref().unwrap();
        let counters = PageCounters {
            symbols: p.field_symbols,
            page: 2,
            total: 5,
            section: 3,
            page_format: None,
            ..Default::default()
        };
        assert_eq!(header.render(counters), "A10.000,00 net. 0,0");
        assert_eq!(
            header.paragraphs[0].spans(&Default::default(), counters)[1].0,
            "10.000,00 net. 0,0"
        );
    }
    let count = PageFormat::Picture("0,00".into());
    assert_eq!(count.page_count(12, symbols), "12,00");
    assert_eq!(count.page_count(12, Default::default()), "012");
    let bytes = writer_to_docx(&doc).unwrap();
    for (invalid, location) in [
        (
            r#"<w:decimalSymbol w:val=",,"/>"#,
            "/settings/decimalSymbol",
        ),
        (r#"<w:listSeparator/>"#, "/settings/listSeparator"),
        (
            r#"<w:listSeparator w:val=";"/><w:listSeparator w:val=";"/>"#,
            "/settings/listSeparator",
        ),
        (
            r#"<w:decimalSymbol w:val=","/><w:listSeparator w:val=","/>"#,
            "/settings",
        ),
    ] {
        let xml = format!(
            r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{invalid}</w:settings>"#
        );
        let bad = rewrite(&bytes, &[("word/settings.xml", &xml)]);
        let err = docx_to_writer(&bad).unwrap_err();
        assert_eq!(err.part, "word/settings.xml");
        assert_eq!(err.location, location);
    }
}

#[test]
fn character_indents_inherit_per_side_and_reject_non_integer_hundredths() {
    use syntra_doc_engine::writer::ReviewDecision;
    use syntra_export::{ExportFormat, writer_to_text};
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:style w:type="paragraph" w:styleId="Base"><w:pPr><w:bidi/><w:ind w:leftChars="125" w:rightChars="-50"/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Base"/><w:pPr><w:ind w:rightChars="0"/></w:pPr></w:style>
    </w:styles>"#;
    let document = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:pPr><w:pStyle w:val="Child"/><w:ind w:left="720" w:right="240" w:firstLineChars="150"/></w:pPr><w:r><w:t>Child</w:t></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:pPr><w:pStyle w:val="Base"/><w:bidi w:val="false"/><w:ind w:leftChars="200"/></w:pPr><w:r><w:t>Nested</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:pPr><w:ind w:rightChars="225"/></w:pPr><w:r><w:t>Only end</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let mut bytes = replace_parts(&[("word/document.xml", document), ("word/styles.xml", styles)]);
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        let formats = &doc.professional.paragraph_formats;
        assert_eq!(formats[0].start_indent_pt, Some(36.));
        assert_eq!(formats[0].end_indent_pt, Some(12.));
        assert_eq!(formats[0].start_indent_chars, Some(1.25));
        assert_eq!(formats[0].end_indent_chars, Some(0.));
        let html = writer_to_text(doc.clone(), ExportFormat::Html, ReviewDecision::Accept).unwrap();
        for css in [
            "direction:rtl;margin-block:0pt 0pt;margin-inline:1.25em 0em",
            "text-indent:1.5em",
            "direction:ltr;margin-block:0pt 0pt;margin-inline:2em -0.5em",
            "margin-block:0pt 0pt;margin-inline:0pt 2.25em",
        ] {
            assert!(html.contains(css), "{css} in {html}");
        }
        bytes = writer_to_docx(&doc).unwrap();
    }
    for invalid in ["1.25", "0pt", "1e2", "2147483648"] {
        let broken = document.replace("225", invalid);
        assert!(
            docx_to_writer(&replace_parts(&[("word/document.xml", &broken)])).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn paragraph_direction_cascades_and_mirrors_logical_properties_without_forcing_run_rtl() {
    use syntra_doc_engine::writer::ReviewDecision;
    use syntra_export::{ExportFormat, writer_to_text};
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:docDefaults><w:pPrDefault><w:pPr><w:bidi w:val="0"/></w:pPr></w:pPrDefault></w:docDefaults>
      <w:style w:type="paragraph" w:styleId="Parent"><w:pPr><w:bidi/></w:pPr></w:style>
      <w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Parent"/></w:style>
    </w:styles>"#;
    let input = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:pStyle w:val="Child"/><w:ind w:start="720" w:end="240" w:firstLine="360"/><w:jc w:val="start"/></w:pPr><w:r><w:t>ABC</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Child"/><w:bidi w:val="off"/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>אב</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Heading2"/><w:bidi/><w:jc w:val="end"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>
      <w:tbl><w:tr><w:tc><w:p><w:pPr><w:bidi/><w:ind w:left="600" w:right="300" w:hanging="180"/><w:jc w:val="center"/></w:pPr><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
      <w:p><w:pPr><w:pPrChange><w:pPr><w:bidi/></w:pPr></w:pPrChange></w:pPr><w:r><w:t>LTR</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let mut bytes = replace_parts(&[("word/document.xml", input), ("word/styles.xml", styles)]);
    for _ in 0..2 {
        let model = docx_to_writer(&bytes).unwrap();
        let runs = |i: usize| &paragraph(&model.body[i]).runs[0];
        assert!(!runs(0).rtl && !runs(0).complex_script);
        assert!(runs(1).rtl);
        let formats = &model.professional.paragraph_formats;
        assert_eq!(
            formats
                .iter()
                .map(|f| {
                    let d = f.direction.unwrap();
                    (d.rtl, d.inherited)
                })
                .collect::<Vec<_>>(),
            [
                (true, true),
                (false, false),
                (true, false),
                (true, false),
                (false, true)
            ]
        );
        let print = syntra_export::pdf::document_to_print_html(&serde_json::json!(model), "writer")
            .unwrap()
            .html;
        let web =
            writer_to_text(model.clone(), ExportFormat::Html, ReviewDecision::Accept).unwrap();
        for html in [&print, &web] {
            assert!(
                html.contains("direction:rtl;margin-block:0pt 0pt;margin-inline:36pt 12pt"),
                "{html}"
            );
            for css in [
                "text-align:right;text-indent:18pt",
                "text-align:left;text-indent:0pt",
                "text-align:center;text-indent:-9pt",
                "direction:ltr;",
            ] {
                assert!(html.contains(css), "{css} in {html}");
            }
        }
        bytes = writer_to_docx(&model).unwrap();
        assert_eq!(
            part(&bytes, "word/document.xml").matches("<w:bidi").count(),
            3
        );
        assert_eq!(
            part(&bytes, "word/styles.xml").matches("<w:bidi").count(),
            2
        );
    }
    let flipped = part(&bytes, "word/styles.xml").replace("<w:bidi/>", r#"<w:bidi w:val="0"/>"#);
    let doc = docx_to_writer(&rewrite(&bytes, &[("word/styles.xml", &flipped)])).unwrap();
    assert!(!doc.professional.paragraph_formats[0].direction.unwrap().rtl);
    assert!(doc.professional.paragraph_formats[2].direction.unwrap().rtl);
}

#[test]
fn numbered_paragraphs_share_level_direction_for_decimal_and_chinese_lists() {
    let body = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
      <w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr><w:bidi w:val="0"/><w:ind w:firstLine="120"/></w:pPr><w:r><w:t>Last</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let styles =
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#;
    for numbering in ["decimal", "chineseCounting"] {
        let num = part(TYPOGRAPHY, "word/numbering.xml").replace("chineseCounting",numbering)
            .replace("</w:lvl>", r#"<w:pPr><w:bidi/><w:ind w:start="720" w:end="240" w:hanging="360"/></w:pPr></w:lvl>"#);
        let bytes = replace_parts(&[
            ("word/document.xml", body),
            ("word/styles.xml", styles),
            ("word/numbering.xml", &num),
        ]);
        let doc = docx_to_writer(&bytes).unwrap();
        let saved = writer_to_docx(&doc).unwrap();
        for document in [&doc, &docx_to_writer(&saved).unwrap()] {
            let Block::List(list) = &document.body[0] else {
                panic!("missing numbered group")
            };
            let formats: Vec<_> = list
                .items
                .iter()
                .map(|item| &item.layout.as_ref().unwrap().format)
                .collect();
            assert_eq!(formats.len(), 2);
            assert!(formats[0].direction.unwrap().rtl);
            assert!(!formats[1].direction.unwrap().rtl);
            assert_eq!(formats[0].first_line_indent_pt, Some(-18.));
            assert_eq!(formats[1].first_line_indent_pt, Some(6.));
            for f in formats {
                assert_eq!((f.start_indent_pt, f.end_indent_pt), (Some(36.), Some(12.)));
            }
        }
    }
}

fn collect_layouts<'a>(
    items: &'a [syntra_doc_engine::writer::ListItem],
    layouts: &mut Vec<&'a syntra_doc_engine::writer::ListItemLayout>,
) {
    for item in items {
        layouts.push(item.layout.as_ref().unwrap());
        collect_layouts(&item.children, layouts);
    }
}

#[test]
fn decimal_restart_keeps_independent_counters_and_grid_spacing_across_two_saves() {
    let mut bytes = include_bytes!("fixtures/writer-numbering.docx").to_vec();
    for generation in 0..=2 {
        let model = docx_to_writer(&bytes).unwrap();
        let mut layouts = vec![];
        for block in &model.body {
            let Block::List(list) = block else {
                panic!("lost editable list")
            };
            collect_layouts(&list.items, &mut layouts);
        }
        assert_eq!(
            layouts
                .iter()
                .map(|l| l.format.numbering_label.as_deref().unwrap())
                .collect::<Vec<_>>(),
            [
                "1.", "1.3", "<8>", "(1)", "(2)", "1.4", "<9>", "(1)", "1.", "1.3", "<2>", "<10>",
                "2.", "2.5", "<8>", "(1)", "<3>"
            ],
            "pass {generation}"
        );
        for (i, layout) in layouts.iter().enumerate() {
            assert_eq!(
                layout.format.line_height_pt,
                [Some(24.), Some(20.), Some(17.), None][i % 4]
            );
            assert_eq!(layout.format.line_height_at_least, i % 4 == 2);
        }
        if generation == 2 {
            break;
        }
        let mut edited: WriterDocument =
            serde_json::from_value(serde_json::to_value(model).unwrap()).unwrap();
        let Block::List(first) = &mut edited.body[0] else {
            unreachable!()
        };
        first.items[0].runs[0].text.push('!');
        bytes = writer_to_docx(&edited).unwrap();
        let xml = part(&bytes, "word/document.xml");
        assert_eq!(xml.matches("<w:numPr>").count(), 17);
        assert!(xml.contains(&format!("item0{}", "!".repeat(generation + 1))));
        let defs = part(&bytes, "word/numbering.xml");
        assert_eq!(defs.matches("<w:abstractNum ").count(), 4);
        assert_eq!(defs.matches(r#"<w:lvlRestart w:val="0"/>"#).count(), 2);
        assert_eq!(defs.matches(r#"<w:lvlRestart w:val="1"/>"#).count(), 2);
    }
}

#[test]
fn document_grids_are_scoped_to_sections_and_keep_proportional_lines() {
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:sectPr><w:docGrid w:type="linesAndChars" w:linePitch="280" w:charSpace="128"/></w:sectPr></w:pPr><w:r><w:t>First grid</w:t></w:r></w:p>
      <w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/></w:sectPr></w:pPr><w:r><w:t>Plain</w:t></w:r></w:p>
      <w:p><w:r><w:t>Last grid</w:t></w:r></w:p>
      <w:sectPr><w:docGrid w:type="lines" w:linePitch="380"/></w:sectPr>
    </w:body></w:document>"#;
    let mut bytes = replace_parts(&[("word/document.xml", xml)]);
    for _ in 0..2 {
        let doc = docx_to_writer(&bytes).unwrap();
        for (name, height) in [
            ("First grid", Some(21.)),
            ("Plain", None),
            ("Last grid", Some(28.5)),
        ] {
            let para = doc
                .body
                .iter()
                .filter_map(|b| {
                    if let Block::Paragraph(p) = b {
                        Some(p)
                    } else {
                        None
                    }
                })
                .find(|p| p.runs.iter().any(|r| r.text == name))
                .unwrap();
            let format = doc
                .professional
                .paragraph_formats
                .iter()
                .find(|f| f.block_id == para.id)
                .unwrap();
            assert_eq!(format.line_height_pt, height, "{name}");
            assert_eq!(para.spacing.line_height, 1.5);
        }
        bytes = writer_to_docx(&doc).unwrap();
        let saved = part(&bytes, "word/document.xml");
        assert_eq!(saved.matches("<w:docGrid ").count(), 2);
        assert!(saved.contains(r#"w:type="linesAndChars" w:linePitch="280" w:charSpace="128""#));
        assert_eq!(
            saved.matches(r#"w:line="360" w:lineRule="auto""#).count(),
            3
        );
    }
}

#[test]
fn decimal_restart_ignores_invalid_or_instance_local_rules_and_resets_on_higher_ancestors() {
    let source = include_bytes!("fixtures/writer-numbering.docx");
    let doc = part(source, "word/document.xml");
    let mut body = String::new();
    for level in [0, 1, 2, 3, 3, 1, 3, 2, 0, 3, 2] {
        body.push_str(&format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>test</w:t></w:r></w:p>"#));
    }
    let xml = format!(
        "{}<w:body>{body}</w:body></w:document>",
        doc.split_once("<w:body>").unwrap().0
    );
    for restart in ["2", "3", "8", "-1"] {
        let rules = part(source,"word/numbering.xml")
            .replace(r#"<w:lvlRestart w:val="1"/>"#,&format!(r#"<w:lvlRestart w:val="{restart}"/>"#))
            .replace("</w:lvlOverride>",r#"<w:lvl w:ilvl="2"><w:start w:val="4"/><w:numFmt w:val="decimal"/><w:lvlRestart w:val="0"/><w:lvlText w:val="&lt;%3&gt;"/></w:lvl></w:lvlOverride>"#);
        let bytes = rewrite(
            source,
            &[("word/numbering.xml", &rules), ("word/document.xml", &xml)],
        );
        let imported = docx_to_writer(&bytes).unwrap();
        let saved = writer_to_docx(&imported).unwrap();
        for doc in [imported, docx_to_writer(&saved).unwrap()] {
            let Block::List(list) = &doc.body[0] else {
                panic!("missing list")
            };
            let mut labels = vec![];
            collect_layouts(&list.items, &mut labels);
            assert_eq!(
                labels
                    .iter()
                    .map(|l| l.format.numbering_label.as_deref().unwrap())
                    .collect::<Vec<_>>(),
                [
                    "1.", "1.3", "<8>", "(1)", "(2)", "1.4", "(1)", "<8>", "2.", "(1)", "<8>"
                ],
                "rule {restart}"
            );
        }
    }
}

fn list_labels(doc: &WriterDocument) -> Vec<&str> {
    let mut layouts = vec![];
    for block in &doc.body {
        if let Block::List(list) = block {
            collect_layouts(&list.items, &mut layouts);
        }
    }
    layouts
        .into_iter()
        .map(|l| l.format.numbering_label.as_deref().unwrap_or(""))
        .collect()
}

#[test]
fn review_recounts_native_levels_across_interrupted_series_and_reopen() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        review_changes,
    };
    let source = include_bytes!("fixtures/writer-numbering.docx");
    let mut body = part(source, "word/document.xml");
    // Accepting the deletion removes item2's counter. Rejecting the
    // insertion removes item5's counter. Both have later uses in other blocks.
    for (i, kind) in [(1, "del"), (4, "ins")] {
        let before = format!("</w:pPr><w:r><w:t>item{i}</w:t>");
        body = body.replace(
            &before,
            &format!(r#"<w:rPr><w:{kind} w:id="{i}" w:author="Reviewer"/></w:rPr>{before}"#),
        );
    }
    let doc = docx_to_writer(&rewrite(source, &[("word/document.xml", &body)])).unwrap();
    assert_eq!(doc.professional.revisions.len(), 2);
    let raw = serde_json::to_value(&doc).unwrap();
    for (decision, expected) in [
        (
            Accept,
            vec![
                "1.", "1.3", "(1)", "(2)", "1.4", "<8>", "(1)", "1.", "1.3", "<2>", "<9>", "2.",
                "2.5", "<8>", "(1)", "<3>",
            ],
        ),
        (
            Reject,
            vec![
                "1.", "1.3", "<8>", "(1)", "(2)", "<9>", "(1)", "1.", "1.3", "<2>", "<10>", "2.",
                "2.4", "<8>", "(1)", "<3>",
            ],
        ),
    ] {
        let mut individual = raw.clone();
        for mark in doc.professional.revisions.iter().rev() {
            individual = review_changes(&individual, Some(mark.id), decision).unwrap();
        }
        let bulk = review_changes(&raw, None, decision).unwrap();
        assert_eq!(individual, bulk);
        let reviewed: WriterDocument = serde_json::from_value(bulk).unwrap();
        assert_eq!(list_labels(&reviewed), expected);
        let reopened = docx_to_writer(&writer_to_docx(&reviewed).unwrap()).unwrap();
        assert_eq!(list_labels(&reopened), expected);
    }
}

#[test]
fn mixed_numbering_overrides_survive_review_print_and_resave() {
    use syntra_doc_engine::writer::{
        ReviewDecision::{Accept, Reject},
        TextProjection, review_changes, reviewed_document,
    };
    let source = include_bytes!("fixtures/writer-list-overrides.docx");
    let doc = docx_to_writer(source).unwrap();
    let original = [
        "I.", "I-E", "1.5.8", "•", "•", "I-F", "1.6.9", "•", "I.", "I.c", "1.3.2", "1.6.10", "II.",
        "II-G", "2.7.8", "•", "1.3.3",
    ];
    let saved = writer_to_docx(&doc).unwrap();
    for doc in [doc, docx_to_writer(&saved).unwrap()] {
        assert_eq!(list_labels(&doc), original);
        assert_eq!(doc.professional.list_series.len(), 2);
        assert_eq!(doc.professional.revisions.len(), 2);
        let Block::List(first) = &doc.body[0] else {
            panic!("missing parent")
        };
        let lower = &first.items[0].children[0];
        assert_eq!(lower.children[0].children.len(), 2);
        let layout = lower.layout.as_ref().unwrap();
        assert_eq!(layout.label_font_family.as_deref(), Some("Arial"));
        assert_eq!(layout.label_font_size, Some(12.));
        assert_eq!(layout.format.start_indent_pt, Some(36.));
        assert_eq!(layout.format.first_line_indent_pt, Some(-18.));
        for (decision, expected) in [
            (
                Accept,
                [
                    "I.", "I-E", "•", "•", "I-F", "1.6.8", "•", "I.", "I.c", "1.3.2", "1.6.9",
                    "II.", "II-G", "2.7.8", "•", "1.3.3",
                ],
            ),
            (
                Reject,
                [
                    "I.", "I-E", "1.5.8", "•", "•", "1.5.9", "•", "I.", "I.c", "1.3.2", "1.5.10",
                    "II.", "II-F", "2.6.8", "•", "1.3.3",
                ],
            ),
        ] {
            let reviewed = reviewed_document(doc.clone(), decision).unwrap();
            assert_eq!(list_labels(&reviewed), expected);
            let mut single = serde_json::to_value(&doc).unwrap();
            for mark in &doc.professional.revisions {
                single = review_changes(&single, Some(mark.id), decision).unwrap();
            }
            assert_eq!(single, serde_json::to_value(&reviewed).unwrap());
            let print = syntra_export::pdf::document_to_print_html(&single, "writer").unwrap();
            assert!(print.html.contains("font-weight:bold;font-style:italic;"));
            assert!(print.html.contains("--advance:max(18pt,36pt *"));
            assert!(print.html.contains("--advance:max(18pt,54pt *"));
            assert!(
                print
                    .html
                    .contains("--advance:max(3pt,9pt * max(0,sign(var(--need) - 3pt)),48pt *")
            );
            let suffix = |label| match label {
                "•" => "",
                "I." | "II." => " ",
                _ => "\t",
            };
            let mut html = print.html.as_str();
            for label in expected {
                html = html
                    .split_once(&format!(
                        ">{label}{}</span>",
                        if suffix(label) == "\t" {
                            "</span>\t"
                        } else {
                            suffix(label)
                        }
                    ))
                    .unwrap_or_else(|| panic!("missing print label {label}"))
                    .1;
            }
            let bytes = writer_to_docx(&reviewed).unwrap();
            let reopened = docx_to_writer(&bytes).unwrap();
            assert_eq!(list_labels(&reopened), expected);
            let text = reopened.project_text(TextProjection {
                standalone: true,
                ..Default::default()
            });
            assert_eq!(text.lines().count(), expected.len());
            for (line, label) in text.lines().zip(expected) {
                assert!(
                    line.trim_start()
                        .starts_with(&format!("{label}{}item", suffix(label))),
                    "{line}"
                );
            }
        }
    }
}

#[test]
fn list_mark_inheritance_and_tab_settings_are_editable_after_resave() {
    let source = include_bytes!("fixtures/writer-list-overrides.docx");
    let xml = part(source, "word/document.xml").replace(
        r#"</w:pPr><w:r><w:t>item9"#,
        r#"<w:rPr><w:b/><w:i w:val="0"/></w:rPr></w:pPr><w:r><w:t>item9"#,
    );
    let mut doc = docx_to_writer(&rewrite(source, &[("word/document.xml", &xml)])).unwrap();
    doc.professional.default_tab_twips = Some(540);
    for _ in 0..2 {
        let bytes = writer_to_docx(&doc).unwrap();
        assert!(part(&bytes, "word/settings.xml").contains(r#"<w:defaultTabStop w:val="540"/>"#));
        doc = docx_to_writer(&bytes).unwrap();
        let p = &doc.professional;
        assert_eq!(p.default_tab_twips, Some(540));
        let mut items = Vec::new();
        for block in &doc.body {
            let Block::List(list) = block else {
                panic!("expected numbered paragraphs")
            };
            collect_layouts(&list.items, &mut items);
        }
        let style = |i: usize| items[i].label_style(p);
        assert_eq!(style(0).1, " ");
        assert!(style(1).0.contains("--advance:max(18pt,36pt *"));
        assert!(style(2).0.contains("round(up,var(--need) + 0pt,27pt)"));
        assert_eq!(style(3).1, "");
        let rtl = items[9];
        assert!(rtl.format.direction.unwrap().rtl);
        assert_eq!(
            (rtl.label_bold, rtl.label_italic),
            (Some(true), Some(false))
        );
        assert!(style(9).0.contains("font-weight:bold;"));
        assert!(!style(9).0.contains("font-style:italic;"));
        assert!(style(9).0.contains("48pt * max(0,sign(var(--need) - 9pt))"));
        assert!(style(13).0.contains("--advance:max(18pt,54pt *"));
        assert!(
            style(10)
                .0
                .contains("43.5pt * max(0,sign(var(--need) - 21pt))")
        );
        assert!(
            style(11)
                .0
                .contains("27pt) - 0pt) * max(0,sign(var(--need) - 26pt))")
        );
        assert!(
            style(16)
                .0
                .contains("round(up,var(--need) + 15pt,27pt) - 15pt")
        );
        // Clearing one level style must not change its sibling instance or a direct tab override.
        doc.professional.list_series[0][1].italic = Some(false);
        let p = &doc.professional;
        assert!(!items[1].label_style(p).0.contains("font-style:italic;"));
        assert_eq!(p.list_series[1][1].italic, None);
    }
    doc.professional.ignore_numbering_indent = true;
    let bytes = writer_to_docx(&doc).unwrap();
    let other = docx_to_writer(&bytes).unwrap();
    let p = &other.professional;
    assert!(p.ignore_numbering_indent);
    let Block::List(list) = &other.body[0] else {
        panic!("expected list")
    };
    let item = list.items[0].children[0].layout.as_ref().unwrap();
    assert!(
        item.label_style(p)
            .0
            .contains("--advance:max(36pt,calc(round(up,var(--need) + 18pt,27pt)")
    );
}

#[test]
fn splitting_moving_and_merging_lists_keeps_instances_independent() {
    let mut doc = docx_to_writer(include_bytes!("fixtures/writer-numbering.docx")).unwrap();
    assert_eq!(doc.body.len(), 4);
    let before = list_labels(&doc).join(" ");
    let (mut first, second) = doc.split_at(2);
    assert_eq!(
        list_labels(&second),
        ["<8>", "1.", "1.3", "<8>", "(1)", "<2>"]
    );
    first.merge(&second);
    assert_eq!(first.professional.list_series.len(), 4);
    let again = docx_to_writer(&writer_to_docx(&first).unwrap()).unwrap();
    assert_eq!(list_labels(&again), list_labels(&first));
    let removed = doc.remove_block(0).unwrap();
    assert_eq!(
        list_labels(&doc),
        ["1.", "1.3", "<2>", "<8>", "1.", "1.3", "<8>", "(1)", "<3>"]
    );
    doc.insert_block(0, removed);
    assert_eq!(list_labels(&doc).join(" "), before);
    doc.move_block(0, 2);
    assert_eq!(list_labels(&doc)[3], "<8>");
    doc.move_block(2, 0);
    assert_eq!(list_labels(&doc).join(" "), before);
}

#[test]
fn body_tabs_reopen_and_share_one_fixed_layout_module() {
    use syntra_doc_engine::writer::ReviewDecision::Accept;
    use syntra_export::{ExportFormat::Html, writer_to_text};

    let mut doc = docx_to_writer(include_bytes!("fixtures/writer-body-tabs.docx")).unwrap();
    let reopened = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    assert_eq!(reopened.professional.default_tab_twips, Some(600));
    let stops = |d: &WriterDocument| {
        d.professional
            .paragraph_formats
            .iter()
            .map(|f| serde_json::to_value(&f.tabs).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(stops(&doc), stops(&reopened));
    doc.professional.language = Some("de-DE".into());
    doc.professional.paragraph_formats[0].tabs[0].leader =
        Some(r#"dot"></script><script>bad()</script>"#.into());
    let print =
        syntra_print::document_to_print_html(&serde_json::to_value(&doc).unwrap(), "writer")
            .unwrap()
            .html;
    assert!(print.contains("script-src 'sha256-"));
    assert!(!print.contains("script-src 'unsafe-inline'"));
    let html = writer_to_text(doc, Html, Accept).unwrap();
    for content in [&print, &html] {
        assert_eq!(content.matches("<script").count(), 1);
        assert_eq!(content.matches("</script>").count(), 1);
        assert_eq!(content.matches(r#" data-writer-tabs=""#).count(), 13);
        assert!(content.contains(r#"data-writer-default-tab="600""#));
        let module = include_str!("../../print/src/writer_tabs.js").replace("\r\n", "\n");
        assert_eq!(content.matches(&module).count(), 1);
        assert!(!content.contains("export function writerWrap("));
        assert!(!content.contains("data-language="));
    }
    // The script must also be present if the entire document contains no
    // literal tab. Only keep the four implicit cells in this copy.
    let mut implicit = reopened;
    implicit
        .body
        .retain(|block| matches!(block, Block::Table(_)));
    let [Block::Table(table)] = implicit.body.as_mut_slice() else {
        panic!("expected the cell probe");
    };
    table.rows.truncate(4);
    let only_cells = writer_to_text(implicit.clone(), Html, Accept).unwrap();
    let printed =
        syntra_print::document_to_print_html(&serde_json::to_value(&implicit).unwrap(), "writer")
            .unwrap();
    for content in [&only_cells, &printed.html] {
        assert_eq!(content.matches("<script").count(), 1);
        assert_eq!(content.matches(r#" data-writer-tabs=""#).count(), 4);
        assert!(!content.contains('\t'));
    }
    assert!(!part(&writer_to_docx(&implicit).unwrap(), "word/document.xml").contains("<w:tab/>"));
    let plain = syntra_print::document_to_print_html(
        &serde_json::to_value(WriterDocument::default()).unwrap(),
        "writer",
    )
    .unwrap();
    assert!(!plain.html.contains("script-src"));
    assert!(!plain.html.contains("<script"));
}

#[test]
fn sequence_pictures_rebind_after_reordering_and_never_import_stale_numbers() {
    use syntra_doc_engine::writer::{FieldRun, OBJECT};
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
    <w:body><w:p><w:fldSimple w:instr=" seq &quot;Figure&quot; \r 9 \h "><w:r><w:t>994</w:t></w:r></w:fldSimple></w:p>
    <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>
    <w:r><w:instrText> SE</w:instrText></w:r><w:r><w:instrText>Q figure \n \* ROMAN \* MERGEFORMAT </w:instrText></w:r>
    <w:r><w:fldChar w:fldCharType="separate"/></w:r>
    <w:r><w:rPr><w:i/></w:rPr><w:t>995</w:t></w:r>
    <w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
    <w:p><w:fldSimple w:instr="=12/2 \# &quot;0' Fig '`Figure`&quot;"><w:r><w:t>996</w:t></w:r></w:fldSimple></w:p>
    <w:p><w:fldSimple w:instr="SEQ Figure BookMark Extra"><w:r><w:t>cached</w:t></w:r></w:fldSimple></w:p>
    </w:body></w:document>"#;
    let mut bytes = replace_parts(&[("word/document.xml", xml)]);
    let texts = |doc: &WriterDocument| {
        let bound = doc.clone().bind_body_fields().unwrap();
        bound
            .body
            .iter()
            .map(|b| {
                paragraph(b)
                    .runs
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
    };
    for round in 0..3 {
        let mut doc = docx_to_writer(&bytes).unwrap();
        if round == 0 {
            assert!(format!("{:?}", doc.metadata.import_diagnostics).contains("Unsupported SEQ"));
        }
        let run = &paragraph(&doc.body[1]).runs[0];
        assert!(run.italic && run.text == OBJECT);
        assert_eq!(texts(&doc), ["", "X", "6 Fig 10", "cached"]);
        bytes = writer_to_docx(&doc).unwrap();
        let saved = part(&bytes, "word/document.xml");
        assert_eq!(saved.matches("w:dirty=\"true\"").count(), 3);
        assert!(saved.contains(r"SEQ figure \n \* ROMAN"));
        for value in ["994", "995", "996"] {
            assert!(!saved.contains(value));
        }
        doc.move_block(1, 2);
        assert_eq!(texts(&doc), ["", "6 Fig 9", "X", "cached"]);
        doc.remove_block(0).unwrap();
        assert_eq!(texts(&doc), ["6 Fig !Undefined sequence", "I", "cached"]);
        let Block::Paragraph(p) = &mut doc.body[0] else {
            unreachable!()
        };
        let Some(FieldRun::Formula { parts, .. }) = p.runs[0].field.as_deref_mut() else {
            unreachable!()
        };
        *parts = vec![FieldRun::Text("=UNKNOWN(1)".into())];
        assert!(writer_to_docx(&doc).is_err());
    }
}

fn body_field_sample(body: &str) -> Vec<u8> {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>{body}</w:p></w:body></w:document>"#
    );
    replace_parts(&[("word/document.xml", &xml)])
}

fn complex_result(code: &str, cache: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>{code}
 <w:r><w:fldChar w:fldCharType="separate"/></w:r>
 <w:r><w:rPr><w:b/></w:rPr><w:t>{cache}</w:t></w:r>
 <w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

#[test]
fn if_references_recompute_bookmarked_text_fields_and_quoted_literals() {
    let nested = complex_result(
        &format!(
            r#"<w:r><w:instrText>IF "</w:instrText></w:r>{}
        <w:r><w:instrText>" = "月*" "Moon" "Wrong"</w:instrText></w:r>"#,
            complex_result("<w:r><w:instrText>REF Name</w:instrText></w:r>", "stale")
        ),
        "outer",
    );
    let mut bytes = body_field_sample(&format!(
        r#"
        <w:fldSimple w:instr='IF Order&gt;=100 "Big" "Small"'/>
        <w:fldSimple w:instr='IF 110 &gt; order "Less" "More"'/>
        <w:fldSimple w:instr='IF "Name" = "name" "Literal" "Wrong"'/>
        {nested}<w:fldSimple w:instr='REF Name'/>
        <w:fldSimple w:instr='IF Missing = 0 "Wrong" "Wrong"'/>
        <w:r><w:t>🌙</w:t></w:r><w:bookmarkStart w:id="2" w:name="Name"/>
        <w:r><w:t>月</w:t></w:r><w:r><w:t>亮</w:t></w:r><w:bookmarkEnd w:id="2"/>
        <w:bookmarkStart w:id="3" w:name="Order"/><w:fldSimple w:instr="SEQ Order \r 101"/>
        <w:bookmarkEnd w:id="3"/><w:fldSimple w:instr='=Order*2'/>"#
    ));
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let results = doc
            .evaluate_fields(false, |_| Default::default())
            .unwrap()
            .0;
        assert_eq!(
            results,
            [
                "Big",
                "Less",
                "Literal",
                "Moon",
                "月亮",
                "!Calculation Error",
                "101",
                "202"
            ]
        );
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn reference_cycles_and_unknown_page_counts_do_not_choose_a_branch() {
    use syntra_doc_engine::writer::{OBJECT, PageCounters};
    let sample = |code: &str| docx_to_writer(&body_field_sample(code)).unwrap();
    let counts = |total| PageCounters {
        total,
        ..Default::default()
    };
    let doc = sample(
        r#"<w:bookmarkStart w:id="1" w:name="Pages"/>
        <w:fldSimple w:instr="NUMPAGES"/><w:bookmarkEnd w:id="1"/>
        <w:fldSimple w:instr='IF Pages = 1 "Single" "Many"'/>"#,
    );
    for (total, expected) in [
        (0, [OBJECT, OBJECT]),
        (1, ["1", "Single"]),
        (2, ["2", "Many"]),
    ] {
        assert_eq!(
            doc.evaluate_fields(false, |_| counts(total)).unwrap().0,
            expected
        );
    }
    let doc = sample(
        r#"<w:bookmarkStart w:id="1" w:name="Direct"/>
        <w:fldSimple w:instr='IF Direct = "Yes" "No" "Yes"'/><w:bookmarkEnd w:id="1"/>"#,
    );
    assert_eq!(
        doc.evaluate_fields(false, |_| counts(1)).unwrap().0,
        ["!Calculation Error"]
    );
    let doc = sample(
        r#"<w:bookmarkStart w:id="1" w:name="One"/>
        <w:fldSimple w:instr="REF Two"/><w:bookmarkEnd w:id="1"/>
        <w:bookmarkStart w:id="2" w:name="Two"/>
        <w:fldSimple w:instr="REF One"/><w:bookmarkEnd w:id="2"/>"#,
    );
    assert_eq!(
        doc.evaluate_fields(false, |_| counts(1)).unwrap_err(),
        "Circular Writer field reference"
    );
}

#[test]
fn ref_position_uses_the_outer_field_and_rejects_inside_or_missing_targets() {
    let mut bytes = body_field_sample(
        r#"
        <w:fldSimple w:instr='REF "Spot" \p \* MERGEFORMAT'/>
        <w:r><w:t>🌙</w:t></w:r><w:bookmarkStart w:id="8" w:name="Spot"/>
        <w:fldSimple w:instr='REF Spot \p'/><w:bookmarkEnd w:id="8"/>
        <w:fldSimple w:instr='REF spot \* CHARFORMAT \P'/>
        <w:fldSimple w:instr='REF Missing \p'/>"#,
    );
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(doc.metadata.import_diagnostics.is_empty());
        let values = doc
            .evaluate_fields(false, |_| Default::default())
            .unwrap()
            .0;
        assert_eq!(
            values,
            ["below", "!Calculation Error", "above", "!Calculation Error"]
        );
        bytes = writer_to_docx(&doc).unwrap();
    }
}

fn formula_grid(rows: &[&[&str]], header: bool, after: &str) -> Vec<u8> {
    let mut table = String::from("</w:p><w:tbl><w:tblPr/><w:tblGrid>");
    for _ in rows[0] {
        table.push_str(r#"<w:gridCol w:w="1400"/>"#);
    }
    table.push_str("</w:tblGrid>");
    for (i, row) in rows.iter().enumerate() {
        table.push_str("<w:tr>");
        if i == 0 && header {
            table.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        for (j, cell) in row.iter().enumerate() {
            table.push_str("<w:tc><w:p>");
            if i == 0 && j == 0 {
                table.push_str(r#"<w:bookmarkStart w:id="12" w:name="Fees"/>"#);
            }
            if cell.starts_with('=') {
                table.push_str(&format!(
                    r#"<w:fldSimple w:instr="{cell}"><w:r><w:t>991</w:t></w:r></w:fldSimple>"#
                ));
            } else if !cell.is_empty() {
                table.push_str(&format!("<w:r><w:t>{cell}</w:t></w:r>"));
            }
            if i + 1 == rows.len() && j + 1 == row.len() {
                table.push_str(r#"<w:bookmarkEnd w:id="12"/>"#);
            }
            table.push_str("</w:p></w:tc>");
        }
        table.push_str("</w:tr>");
    }
    table.push_str("</w:tbl><w:p>");
    table.push_str(after);
    body_field_sample(&table)
}

#[test]
fn positional_functions_skip_headers_and_stop_at_the_first_gap() {
    // ECMA-376 Part 1 §17.16.3.5 with an additional repeated header.
    let mut bytes = formula_grid(
        &[
            &["900", "800", "700"],
            &["12", "=COUNT(BELOW)", ""],
            &["", "10", ""],
            &["2", "20", "=SUM(LEFT)"],
            &["3", "xxx", ""],
            &["=AVERAGE(ABOVE)", "40", ""],
        ],
        true,
        "",
    );
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(doc.metadata.import_diagnostics.is_empty());
        assert_eq!(
            doc.evaluate_fields(false, |_| Default::default())
                .unwrap()
                .0,
            ["2", "22", "2.5"]
        );
        bytes = writer_to_docx(&doc).unwrap();
    }
    let doc = docx_to_writer(&formula_grid(
        &[
            &["100", "200", "300", "400", "500"],
            &["2", "3", "=SUM(left,RIGHT)", "4", "5"],
            &["3", "", "=COUNT(LEFT)", "x", "6"],
            &["=PRODUCT(ABOVE)", "=MIN(RIGHT)", "7", "=MAX(RIGHT)", "9"],
        ],
        true,
        "",
    ))
    .unwrap();
    assert_eq!(
        doc.evaluate_fields(false, |_| Default::default())
            .unwrap()
            .0,
        ["14", "2", "6", "7", "9"]
    );
}

#[test]
fn row_and_column_arguments_are_distinct_from_scalar_cells_and_endpoints() {
    let mut bytes = formula_grid(
        &[
            &["2", "4", "7"],
            &["3", "4", "11"],
            &["=SUM(R3)", "17", "19"],
            &["=SUM(c1)", "=AVERAGE(r2)", "=SUM(C2:C2)"],
        ],
        false,
        r#"<w:fldSimple w:instr="=SUM(Fees C2)"/>
        <w:fldSimple w:instr="=SUM(Fees C2+0)"/>
        <w:fldSimple w:instr="=SUM((Fees C2))"/>
        <w:fldSimple w:instr="=SUM(Fees R2,Fees C2 : C2)"/>
        <w:fldSimple w:instr="=SUM(Fees C99999)"/>"#,
    );
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(doc.metadata.import_diagnostics.is_empty());
        let values = doc
            .evaluate_fields(false, |_| Default::default())
            .unwrap()
            .0;
        assert_eq!(values, ["36", "41", "6", "11", "31", "11", "11", "29", "0"]);
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn current_row_and_column_share_the_document_decimal_and_argument_symbols() {
    let bytes = formula_grid(
        &[
            &["2", "3,5", "4"],
            &["5", "=SUM(R;C)", "7"],
            &["8", "9", "10"],
        ],
        false,
        r#"<w:fldSimple w:instr="=SUM(Fees A:A;Fees 1:1;1)"/>"#,
    );
    let mut doc = docx_to_writer(&bytes).unwrap();
    doc.professional.field_symbols = syntra_doc_engine::writer::FieldSymbols {
        decimal: Some(','),
        list: Some(';'),
    };
    for _ in 0..3 {
        let plain = doc.clone().bind_body_fields().unwrap();
        let mut values = Vec::new();
        WriterDocument::visit_body_runs(&plain.body, &mut |run| values.push(run.text.clone()));
        assert!(values.iter().any(|s| s == "24,5"), "{values:?}");
        assert_eq!(values.last().unwrap(), "25,5");
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    }
}

#[test]
fn long_running_totals_use_the_current_pass_and_exclude_the_current_cell() {
    let rows: Vec<&[&str]> = (0..32)
        .map(|i| {
            if i == 0 {
                &["1"][..]
            } else {
                &["=SUM(ABOVE)"][..]
            }
        })
        .collect();
    let doc = docx_to_writer(&formula_grid(&rows, false, "")).unwrap();
    let values = doc
        .evaluate_fields(false, |_| Default::default())
        .unwrap()
        .0;
    assert_eq!(
        values,
        (0..31).map(|i| (1u64 << i).to_string()).collect::<Vec<_>>()
    );
}

#[test]
fn rectangular_and_bookmarked_table_ranges_exclude_the_formula_owner() {
    let mut bytes = formula_grid(
        &[
            &["2", "3", "4"],
            &["5", "6", "7"],
            &["=SUM(A1:B2)", "=PRODUCT(R1C2:R2C2)", "=SUM(1:1,2:2)"],
            &["=SUM(A:A)", "=SUM(B1:B4)", "=MAX(A1:C2,10+1)"],
        ],
        false,
        r#"<w:fldSimple w:instr="=SUM(Fees A1:B2)"/>
        <w:fldSimple w:instr="=Fees R1C3*2"/>
        <w:fldSimple w:instr="=AVERAGE(Fees R1C1:R2C2)"/>
        <w:fldSimple w:instr="=SUM(Missing A1:C2)"/>"#,
    );
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let results = doc
            .evaluate_fields(false, |_| Default::default())
            .unwrap()
            .0;
        assert_eq!(
            results,
            [
                "16",
                "18",
                "27",
                "23",
                "27",
                "11",
                "16",
                "8",
                "4",
                "!Calculation Error"
            ]
        );
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn if_cell_addresses_follow_the_nearest_table_and_physical_columns() {
    let mut bytes = body_field_sample(
        r#"</w:p>
        <w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1600"/><w:gridCol w:w="1600"/></w:tblGrid>
        <w:tr><w:tc><w:p><w:r><w:t>12</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:fldSimple w:instr='IF a1 &gt; 7 "Outer" "Wrong"'/></w:p>
        <w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="800"/><w:gridCol w:w="800"/></w:tblGrid>
        <w:tr><w:tc><w:p><w:r><w:t>4</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:fldSimple w:instr='IF 4 = R1C1 "Inner" "Wrong"'/></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:fldSimple w:instr="=A1*2"/></w:p></w:tc></w:tr>
        <w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr><w:tc><w:p><w:r><w:t>18</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:p><w:fldSimple w:instr='IF B2 = 18 "Gap" "Wrong"'/></w:p></w:tc>
        <w:tc><w:p><w:fldSimple w:instr='IF A2 = 18 "Wrong" "Wrong"'/></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:fldSimple w:instr='IF A1 = 12 "Wrong" "Wrong"'/>"#,
    );
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        let results = doc
            .evaluate_fields(false, |_| Default::default())
            .unwrap()
            .0;
        assert_eq!(
            results,
            [
                "Outer",
                "Inner",
                "24",
                "Gap",
                "!Calculation Error",
                "!Calculation Error"
            ]
        );
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn named_sequence_reads_only_the_bookmarked_item_without_advancing() {
    let mut bytes = body_field_sample(
        r#"
        <w:fldSimple w:instr='SEQ Figure "Later" \* ROMAN'/>
        <w:r><w:t>🌙月</w:t></w:r>
        <w:bookmarkStart w:id="7" w:name="Later"/>
        <w:fldSimple w:instr="SEQ Figure \r 9"/>
        <w:bookmarkEnd w:id="7"/>
        <w:fldSimple w:instr="SEQ Figure \n"/>
        <w:fldSimple w:instr="SEQ figure later"/>
        <w:fldSimple w:instr="SEQ Figure \c"/>
        <w:fldSimple w:instr="SEQ Other Later"/>
        <w:fldSimple w:instr="SEQ Figure Missing"/>"#,
    );
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let [b] = doc.professional.bookmarks.as_slice() else {
            panic!("lost bookmark")
        };
        assert_eq!(b.name, "Later");
        assert_eq!((b.start.offset, b.end.offset), (3, 4));
        let plain = doc.clone().bind_body_fields().unwrap();
        let labels = paragraph(&plain.body[0])
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                "IX",
                "🌙月",
                "9",
                "10",
                "9",
                "10",
                "!Bookmark not defined",
                "!Bookmark not defined"
            ]
        );
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn bookmarked_sequence_tracks_reviewed_unicode_text_and_untracked_edits() {
    use syntra_doc_engine::writer::{
        ReviewDecision, WriterDocument, reviewed_document, track_text_changes,
    };
    let bytes = body_field_sample(
        r#"
        <w:r><w:t>🌙月</w:t></w:r>
        <w:bookmarkStart w:id="5" w:name="Focus"/>
        <w:fldSimple w:instr="SEQ Table \r 26"/>
        <w:bookmarkEnd w:id="5"/>
        <w:fldSimple w:instr="SEQ Table \n"/>
        <w:fldSimple w:instr="SEQ Table Focus"/>"#,
    );
    let base = serde_json::to_value(docx_to_writer(&bytes).unwrap()).unwrap();
    let edited = |author| {
        let mut next = base.clone();
        next["body"][0]["runs"][0]["text"] = serde_json::json!("月");
        track_text_changes(&base, &mut next, author);
        serde_json::from_value::<WriterDocument>(next).unwrap()
    };
    let tracked = edited(Some("Ada"));
    assert!(!tracked.professional.revisions.is_empty());
    let tracked = docx_to_writer(&writer_to_docx(&tracked).unwrap()).unwrap();
    for (doc, offset) in [
        (edited(None), 1),
        (
            reviewed_document(tracked.clone(), ReviewDecision::Accept).unwrap(),
            1,
        ),
        (
            reviewed_document(tracked, ReviewDecision::Reject).unwrap(),
            2,
        ),
    ] {
        let b = &doc.professional.bookmarks[0];
        assert_eq!((b.start.offset, b.end.offset), (offset, offset + 1));
        let plain = doc.bind_body_fields().unwrap();
        assert_eq!(paragraph(&plain.body[0]).runs.last().unwrap().text, "26");
    }
}

#[test]
fn paragraph_references_follow_ancestry_restarts_and_edits() {
    let numbering = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:abstractNum w:abstractNumId="0">
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="Part %1."/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2."/></w:lvl>
        <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="(%3)"/></w:lvl>
      </w:abstractNum>
      <w:num w:numId="1"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>
      <w:num w:numId="2"><w:abstractNumId w:val="0"/></w:num>
    </w:numbering>"#;
    let item = |series: u32, level: u32, runs: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{series}"/></w:numPr></w:pPr>{runs}</w:p>"#
        )
    };
    let first = item(1, 0, r#"<w:r><w:t>Intro</w:t></w:r>"#);
    let parent = item(
        1,
        0,
        r#"<w:bookmarkStart w:id="1" w:name="Root"/><w:r><w:t>Parent</w:t></w:r><w:bookmarkEnd w:id="1"/>"#,
    );
    let child = item(
        1,
        1,
        r#"<w:bookmarkStart w:id="2" w:name="Child"/><w:r><w:t>Child</w:t></w:r><w:bookmarkEnd w:id="2"/>"#,
    );
    let leaf = item(
        1,
        2,
        r#"<w:r><w:t>🌙</w:t></w:r><w:bookmarkStart w:id="3" w:name="Leaf"/><w:r><w:t>Leaf</w:t></w:r>
      <w:fldSimple w:instr="REF Leaf \w \p"/><w:bookmarkEnd w:id="3"/>"#,
    );
    let sibling = item(
        1,
        1,
        r#"<w:fldSimple w:instr="REF Child \r"/><w:fldSimple w:instr="REF Leaf \r \p"/>"#,
    );
    let branch = item(1, 0, r#"<w:fldSimple w:instr="REF Leaf \r"/>"#);
    let other = item(2, 0, r#"<w:fldSimple w:instr="REF Leaf \r"/>"#);
    let bytes = body_field_sample(&format!(
        r#"<w:fldSimple w:instr="REF Root \P \N \* MERGEFORMAT"/>
      <w:fldSimple w:instr="REF Root \t \w"/>
      <w:fldSimple w:instr="REF Leaf \r \p"/><w:fldSimple w:instr="REF Child \n"/>
      <w:fldSimple w:instr="REF Leaf \n"/><w:fldSimple w:instr="REF Missing \w"/></w:p>
      {first}<w:p><w:r><w:t>Gap</w:t></w:r></w:p>{parent}{child}{leaf}{sibling}{branch}{other}<w:p>
      <w:fldSimple w:instr="REF Leaf \w \p"/>"#
    ));
    let mut bytes = rewrite(&bytes, &[("word/numbering.xml", numbering)]);
    for root in [6, 5, 5] {
        let mut doc = docx_to_writer(&bytes).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let values = doc
            .evaluate_fields(false, |_| Default::default())
            .unwrap()
            .0;
        let full = format!("{root}.a.(I)");
        assert_eq!(
            values,
            vec![
                format!("Part {root} below"),
                root.to_string(),
                format!("{full} below"),
                format!("{root}.a"),
                "(I)".into(),
                "!Calculation Error".into(),
                "!Calculation Error".into(),
                "a".into(),
                "a.(I) above".into(),
                full.clone(),
                full.clone(),
                format!("{full} above")
            ]
        );
        if root == 6 {
            doc.remove_block(1).unwrap();
        }
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn incompatible_reference_switches_keep_the_diagnosed_cache() {
    for switches in [r"\n \r", r"\w \n", r"\p \p", r"\t", r"\r \t \t"] {
        let doc=docx_to_writer(&body_field_sample(&format!(r#"<w:fldSimple w:instr="REF Item {switches}"><w:r><w:t>Saved</w:t></w:r></w:fldSimple>"#))).unwrap();
        assert!(!doc.metadata.import_diagnostics.is_empty(), "{switches}");
        let run = &paragraph(&doc.body[0]).runs[0];
        assert_eq!(run.text, "Saved");
        assert!(run.field.is_none());
    }
}

#[test]
fn named_sequence_moves_with_a_numbered_list_item() {
    let bytes = body_field_sample(
        r#"
        <w:fldSimple w:instr="SEQ Record Target"/></w:p>
        <w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr>
        <w:bookmarkStart w:id="4" w:name="Target"/>
        <w:fldSimple w:instr="SEQ Record \r 23"/>
        <w:bookmarkEnd w:id="4"/>"#,
    );
    let mut doc = docx_to_writer(&bytes).unwrap();
    assert!(matches!(&doc.body[1], Block::List(_)));
    doc.move_block(1, 0);
    let doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    let plain = doc.bind_body_fields().unwrap();
    assert_eq!(paragraph(&plain.body[1]).runs[0].text, "23");
}

#[test]
fn block_level_bookmarks_span_a_paragraph_or_table_cell() {
    for (open, close) in [("", ""), ("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>")] {
        let mut bytes = body_field_sample(&format!(
            r#"<w:fldSimple w:instr="SEQ Item Target"/></w:p>
          {open}<w:bookmarkStart w:id="23" w:name="Target"/>
          <w:p><w:fldSimple w:instr="SEQ Item \r 7"/></w:p>
          <w:bookmarkEnd w:id="23"/>{close}
          <w:p><w:fldSimple w:instr="SEQ Item \n"/>"#
        ));
        for _ in 0..2 {
            let doc = docx_to_writer(&bytes).unwrap();
            let [b] = doc.professional.bookmarks.as_slice() else {
                panic!("missing range")
            };
            assert_eq!(b.start.block_id, b.end.block_id);
            assert_eq!((b.start.offset, b.end.offset), (0, 1));
            let plain = doc.clone().bind_body_fields().unwrap();
            assert_eq!(paragraph(&plain.body[0]).runs[0].text, "7");
            bytes = writer_to_docx(&doc).unwrap();
        }
    }
}

#[test]
fn oscillating_bookmark_dependency_stops_instead_of_using_a_cached_branch() {
    let code = r#"<w:r><w:instrText xml:space="preserve">IF </w:instrText></w:r>
        <w:fldSimple w:instr="SEQ Item SelfRef"/>
        <w:r><w:instrText> = 5 "</w:instrText></w:r>
        <w:fldSimple w:instr="SEQ Item \r 6"/>
        <w:r><w:instrText>" "</w:instrText></w:r>
        <w:fldSimple w:instr="SEQ Item \r 5"/>
        <w:r><w:instrText>"</w:instrText></w:r>"#;
    let bytes = body_field_sample(&format!(
        r#"<w:bookmarkStart w:id="5" w:name="SelfRef"/>{}<w:bookmarkEnd w:id="5"/>"#,
        complex_result(code, "cached")
    ));
    let doc = docx_to_writer(&bytes).unwrap();
    assert_eq!(
        doc.bind_body_fields().unwrap_err(),
        "Writer bookmark dependencies did not stabilize"
    );
}

#[test]
fn invalid_bookmark_pairs_cannot_supply_sequence_values() {
    let bytes = body_field_sample(
        r#"<w:bookmarkStart w:id="7" w:name="Lost"/>
        <w:fldSimple w:instr="SEQ Item \r 3"/>
        <w:bookmarkEnd w:id="8"/><w:fldSimple w:instr="SEQ Item Lost"/>"#,
    );
    let doc = docx_to_writer(&bytes).unwrap();
    assert!(!doc.metadata.import_diagnostics.is_empty());
    assert!(doc.professional.bookmarks.is_empty());
    let plain = doc.bind_body_fields().unwrap();
    assert_eq!(
        paragraph(&plain.body[0]).runs[1].text,
        "!Bookmark not defined"
    );
}

#[test]
fn bookmark_across_paragraphs_excludes_end_and_expires_on_removal() {
    let bytes = body_field_sample(
        r#"
        <w:fldSimple w:instr="SEQ Item Mark"/>
        <w:bookmarkStart w:id="7" w:name="Mark"/>
        <w:fldSimple w:instr="SEQ Other \r 16"/></w:p>
        <w:p><w:fldSimple w:instr="SEQ Item \r 12"/>
        <w:bookmarkEnd w:id="7"/>
        <w:fldSimple w:instr="SEQ Item \r 19"/>"#,
    );
    let mut doc = docx_to_writer(&bytes).unwrap();
    let first = |doc: &syntra_doc_engine::writer::WriterDocument| {
        let plain = doc.clone().bind_body_fields().unwrap();
        paragraph(&plain.body[0]).runs[0].text.clone()
    };
    assert_eq!(first(&doc), "12");
    doc.professional.bookmarks[0].end.offset = 0;
    assert_eq!(first(&doc), "!Bookmark not defined");
    doc.professional.bookmarks[0].end.offset = 1;
    doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    assert_eq!(first(&doc), "12");
    doc.remove_block(1).unwrap();
    assert!(doc.professional.bookmarks.is_empty());
    assert_eq!(first(&doc), "!Bookmark not defined");
    writer_to_docx(&doc).unwrap();
}

#[test]
fn nested_body_formulas_reflow_without_replaying_sequence_or_child_cache() {
    use syntra_doc_engine::writer::{OBJECT, ReviewDecision, SequenceState};
    use syntra_export::{ExportFormat, writer_to_text};
    let next = r#"<w:fldSimple w:instr="SEQ Figure \n"><w:r><w:t>998</w:t></w:r></w:fldSimple>"#;
    let pages = complex_result("<w:r><w:instrText>NUMPAGES</w:instrText></w:r>", "997");
    let sum = complex_result(
        &format!(
            r#"<w:r><w:instrText>=</w:instrText></w:r>{next}
    <w:r><w:instrText>+</w:instrText></w:r>{pages}"#
        ),
        "996",
    );
    let calc = complex_result(
        &format!(
            r#"<w:r><w:instrText>=</w:instrText></w:r>{sum}
    <w:r><w:instrText>*2 \# "000"</w:instrText></w:r>"#
        ),
        "995",
    );
    let mut bytes = body_field_sample(&format!("{calc}{next}"));
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let runs = &paragraph(&doc.body[0]).runs;
        assert_eq!(runs.len(), 2);
        assert!(runs[0].bold);
        assert!(runs.iter().all(|r| r.text == OBJECT));
        let decoded: WriterDocument =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        let bound = decoded.bind_body_fields().unwrap();
        let runs = &paragraph(&bound.body[0]).runs;
        assert_eq!(runs[1].text, "2");
        assert_eq!(runs[0].text, OBJECT);
        for (total, label) in [(3, "008"), (4, "010"), (3, "008")] {
            let mut state = SequenceState::default();
            let browser: Vec<_> = paragraph(&doc.body[0])
                .runs
                .iter()
                .map(|r| {
                    state
                        .render(
                            r.field.as_ref().unwrap(),
                            syntra_doc_engine::writer::PageCounters {
                                total,
                                ..Default::default()
                            },
                        )
                        .unwrap()
                })
                .collect();
            assert_eq!(browser, [label, "2"]);
        }
        bytes = writer_to_docx(&doc).unwrap();
        let saved = part(&bytes, "word/document.xml");
        assert_eq!(saved.matches("w:fldCharType=\"begin\"").count(), 4);
        assert_eq!(saved.matches("w:fldCharType=\"separate\"").count(), 1);
        assert_eq!(saved.matches("w:dirty=\"true\"").count(), 5);
        for cache in ["995", "996", "997", "998"] {
            assert!(!saved.contains(&format!(">{cache}<")));
        }
    }
    let inner = complex_result(r#"<w:r><w:instrText>=3*2</w:instrText></w:r>"#, "stale");
    let outer = complex_result(
        &format!("<w:r><w:instrText>=10+</w:instrText></w:r>{inner}"),
        "old",
    );
    let doc = docx_to_writer(&body_field_sample(&outer)).unwrap();
    let plain = writer_to_text(doc, ExportFormat::PlainText, ReviewDecision::Accept).unwrap();
    assert_eq!(plain.trim(), "16");
}

#[test]
fn page_fields_defer_without_layout_but_accept_a_zero_page_restart() {
    use syntra_doc_engine::writer::{OBJECT, PageCounters, SequenceState};
    let page = r#"<w:fldSimple w:instr="PAGE"><w:r><w:t>999</w:t></w:r></w:fldSimple>"#;
    let span = complex_result("<w:r><w:instrText>SECTIONPAGES</w:instrText></w:r>", "998");
    let value = complex_result(
        &format!(
            "<w:r><w:instrText>=</w:instrText></w:r>{page}<w:r><w:instrText>+</w:instrText></w:r>{span}"
        ),
        "997",
    );
    let mut bytes = body_field_sample(&format!("{page}{span}{value}"));
    for _ in 0..2 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(doc.metadata.import_diagnostics.is_empty());
        let plain = doc.clone().bind_body_fields().unwrap();
        let runs = &paragraph(&plain.body[0]).runs;
        assert!(runs.iter().all(|run| run.text == OBJECT));
        let mut seq = SequenceState::default();
        let counters = PageCounters {
            page: 0,
            total: 7,
            section: 3,
            ..Default::default()
        };
        let values: Vec<_> = paragraph(&doc.body[0])
            .runs
            .iter()
            .map(|r| seq.render_run(r, counters).unwrap().unwrap())
            .collect();
        assert_eq!(values, ["0", "3", "3"]);
        bytes = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn unsupported_nested_fields_keep_only_outer_cache_and_limit_sibling_depth() {
    for code in [
        "PAGE Bad",
        "SECTIONPAGES Bad",
        "AUTHOR",
        "SEQ A Bookmark Extra",
    ] {
        let child = complex_result(
            &format!("<w:r><w:instrText>{code}</w:instrText></w:r>"),
            "child",
        );
        let outer = complex_result(
            &format!("<w:r><w:instrText>=2*</w:instrText></w:r>{child}"),
            "outer",
        );
        let doc = docx_to_writer(&body_field_sample(&outer)).unwrap();
        let runs = &paragraph(&doc.body[0]).runs;
        assert_eq!(runs.len(), 1);
        assert!(runs[0].field.is_none());
        assert_eq!(runs[0].text, "outer");
        assert!(
            format!("{:?}", doc.metadata.import_diagnostics)
                .contains("Unsupported nested body field")
        );
    }
    let mut code = String::from(r#"<w:fldSimple w:instr="NUMPAGES"/>"#);
    for _ in 0..11 {
        code = complex_result(
            &format!("<w:r><w:instrText>=1+</w:instrText></w:r>{code}"),
            "old",
        );
    }
    let doc = docx_to_writer(&body_field_sample(&code)).unwrap();
    let field = paragraph(&doc.body[0]).runs[0].field.as_ref().unwrap();
    assert_eq!(
        syntra_doc_engine::writer::SequenceState::default()
            .render(
                field,
                syntra_doc_engine::writer::PageCounters {
                    total: 1,
                    ..Default::default()
                }
            )
            .unwrap(),
        "12"
    );
    let excessive = complex_result(&code, "old");
    assert!(docx_to_writer(&body_field_sample(&excessive)).is_err());
}

#[test]
fn conditional_sequences_skip_dead_branches_and_resume_after_unpaged_reset() {
    use syntra_doc_engine::writer::{OBJECT, SequenceState};
    fn instruction(s: &str) -> String {
        format!(r#"<w:r><w:instrText xml:space="preserve">{s}</w:instrText></w:r>"#)
    }
    let next = r#"<w:fldSimple w:instr="SEQ Item \n"/>"#;
    let repeat = r#"<w:fldSimple w:instr="SEQ Item \c"/>"#;
    let start = r#"<w:fldSimple w:instr="SEQ Item \r 7"/>"#;
    let other = r#"<w:fldSimple w:instr="SEQ Other \n"/>"#;
    let pages = r#"<w:fldSimple w:instr="NUMPAGES"/>"#;
    let nested = complex_result(
        &[
            &instruction("IF 1 = 1 \""),
            next,
            &instruction("\" \""),
            other,
            &instruction("\""),
        ]
        .concat(),
        "old",
    );
    let reset = r#"<w:fldSimple w:instr="SEQ Item \r 20"/>"#;
    let switch = complex_result(
        &[
            &instruction("IF "),
            pages,
            &instruction(" = 3 \""),
            &nested,
            &instruction("\" \""),
            reset,
            &instruction("\""),
        ]
        .concat(),
        "cached",
    );
    let picture = r#"<w:fldSimple w:instr="=2 \# &quot;0'/'`Item`&quot;"/>"#;
    let mut bytes =
        body_field_sample(&[start, &switch, repeat, picture, next, other, reset, next].concat());
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let runs = &paragraph(&doc.body[0]).runs;
        assert_eq!(runs.len(), 8);
        let evaluate = |total| {
            let mut state = SequenceState::default();
            runs.iter()
                .map(|r| {
                    state
                        .render_run(
                            r,
                            syntra_doc_engine::writer::PageCounters {
                                total,
                                ..Default::default()
                            },
                        )
                        .unwrap()
                        .unwrap()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(evaluate(3), ["7", "8", "8", "2/8", "9", "1", "20", "21"]);
        assert_eq!(
            evaluate(4),
            ["7", "20", "20", "2/20", "21", "1", "20", "21"]
        );
        assert_eq!(evaluate(3), ["7", "8", "8", "2/8", "9", "1", "20", "21"]);
        // With no page count neither branch can be selected. Both Item and
        // Other appear as potential writes. An explicit reset ends ambiguity.
        let plain = doc.clone().bind_body_fields().unwrap();
        let labels = paragraph(&plain.body[0])
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            ["7", OBJECT, OBJECT, OBJECT, OBJECT, OBJECT, "20", "21"]
        );
        bytes = writer_to_docx(&doc).unwrap();
        assert!(!part(&bytes, "word/document.xml").contains("cached"));
    }
}

#[test]
fn failed_condition_does_not_execute_either_sequence_branch() {
    let error = r#"<w:fldSimple w:instr="=1/0"/>"#;
    let next = r#"<w:fldSimple w:instr="SEQ N \n"/>"#;
    let code = format!(
        r#"<w:r><w:instrText xml:space="preserve">IF </w:instrText></w:r>{error}<w:r><w:instrText> = 1 "</w:instrText></w:r>{next}<w:r><w:instrText>" "</w:instrText></w:r>{next}<w:r><w:instrText>"</w:instrText></w:r>"#
    );
    let doc = docx_to_writer(&body_field_sample(&format!(
        "{}{next}",
        complex_result(&code, "old")
    )))
    .unwrap();
    let plain = doc.bind_body_fields().unwrap();
    let runs = &paragraph(&plain.body[0]).runs;
    assert_eq!(runs[0].text, "!Calculation Error");
    assert_eq!(runs[1].text, "1");
}

#[test]
fn deferred_sibling_cannot_skip_a_write_in_an_already_chosen_branch() {
    use syntra_doc_engine::writer::OBJECT;
    let code = r#"<w:r><w:instrText>IF 1 = 1 "</w:instrText></w:r>
        <w:fldSimple w:instr="NUMPAGES"/>
        <w:fldSimple w:instr="SEQ Item \r 11"/>
        <w:r><w:instrText>" "</w:instrText></w:r>
        <w:fldSimple w:instr="SEQ Item \r 40"/>
        <w:r><w:instrText>"</w:instrText></w:r>"#;
    let tail = r#"<w:fldSimple w:instr="SEQ Item \n"/>"#;
    let bytes = body_field_sample(&format!("{}{tail}", complex_result(code, "old")));
    let doc = docx_to_writer(&bytes).unwrap().bind_body_fields().unwrap();
    let runs = &paragraph(&doc.body[0]).runs;
    assert_eq!(runs[0].text, OBJECT);
    assert_eq!(runs[1].text, "12");
}

#[test]
fn vertical_tabs_preserve_section_cell_flow_and_row_height() {
    use syntra_doc_engine::writer::TextFlow::*;
    let source = include_bytes!("fixtures/writer-vertical-tabs.docx");
    let mut doc = docx_to_writer(source).unwrap();
    assert_eq!(doc.find_replace("One", "OneMore"), 1);
    for _ in 0..2 {
        assert_eq!(doc.professional.first_section.text_flow, Some(VerticalRl));
        assert_eq!(doc.professional.sections.len(), 1);
        assert_eq!(doc.professional.sections[0].layout.text_flow, None);
        let Block::Table(table) = &doc.body[1] else {
            panic!("table missing")
        };
        let row = &table.rows[0];
        let height = row.height.unwrap();
        assert_eq!((height.twips, height.exact), (7200, true));
        let modes = row
            .cells
            .iter()
            .map(|c| c.layout.as_ref().unwrap().text_flow.unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            modes,
            [VerticalRl, BottomUp, VerticalLrRotated, VerticalRlRotated]
        );
        let bytes = writer_to_docx(&doc).unwrap();
        let xml = part(&bytes, "word/document.xml");
        assert_eq!(xml.matches("<w:textDirection ").count(), 5);
        assert_eq!(xml.matches("<w:tblCellMar>").count(), 1);
        assert!(!xml.contains("<w:tcMar>"));
        assert!(xml.contains("OneMore"));
        doc = docx_to_writer(&bytes).unwrap();
    }
    let xml = part(source, "word/document.xml");
    for (before, after) in [("btLr", "down"), ("tbRl", "side"), ("exact", "exactly")] {
        let invalid = xml.replace(before, after);
        assert!(docx_to_writer(&rewrite(source, &[("word/document.xml", &invalid)])).is_err());
    }
    let aliases = xml
        .replace("tbRlV", "rlV")
        .replace("tbLrV", "lrV")
        .replace("tbRl", "rl")
        .replace("btLr", "lr")
        .replace("exact", "atLeast")
        .replace("7200", "360pt");
    let imported = docx_to_writer(&rewrite(source, &[("word/document.xml", &aliases)])).unwrap();
    let saved = part(&writer_to_docx(&imported).unwrap(), "word/document.xml");
    for value in ["tbRl", "btLr", "tbRlV", "tbLrV"] {
        assert!(saved.contains(&format!(r#"<w:textDirection w:val="{value}"/>"#)));
    }
    assert!(saved.contains(r#"<w:trHeight w:val="7200" w:hRule="atLeast"/>"#));
}

#[test]
fn row_heights_clip_only_wholly_fixed_merges_without_dropping_text() {
    use syntra_doc_engine::writer::ReviewDecision::Accept;

    let source = include_bytes!("fixtures/writer-row-heights.docx");
    let mut doc = docx_to_writer(source).unwrap();
    assert_eq!(doc.find_replace("Keep", "KeepEdit"), 1);
    let bytes = writer_to_docx(&doc).unwrap();
    let mut doc = docx_to_writer(&bytes).unwrap();
    let html = |doc| syntra_export::writer_to_html(doc, Accept, |_| panic!("no fields")).unwrap();
    let fixed = html(doc.clone());
    assert_eq!(fixed.matches("data-writer-fixed").count(), 8);
    for word in ["KeepEdit", "Hidden", "Buried", "OffGrid", "V6"] {
        assert_eq!(fixed.matches(word).count(), 1);
    }
    let Block::Table(table) = &mut doc.body[0] else {
        panic!("table missing")
    };
    for (i, row) in table.rows.iter().enumerate() {
        let height = row.height.unwrap();
        assert_eq!((height.twips, height.exact), (720, i != 1));
    }
    assert_eq!(table.rows[2].cells[0].row_span, 2);
    table.rows[3].height = None;
    let mixed = html(doc);
    assert_eq!(mixed.matches("data-writer-fixed").count(), 5);
    assert!(mixed.contains("OffGrid"));
}

#[test]
fn css_paint_is_converted_to_word_rgb_and_transparent_shading_is_omitted() {
    let mut doc = docx_to_writer(include_bytes!("fixtures/writer-row-heights.docx")).unwrap();
    let Block::Table(table) = &mut doc.body[0] else {
        panic!()
    };
    let cell = &mut table.rows[0].cells[0];
    cell.background_color = Some("rgb(12, 34, 56)".into());
    for (block, value) in cell.blocks.iter_mut().zip([
        "transparent",
        "rgba(10, 20, 30, 0)",
        "#1A2",
        "blue",
        "#00000080",
    ]) {
        let Block::Paragraph(para) = block else {
            panic!()
        };
        para.runs[0].color = Some("rgb(255, 123, 45)".into());
        para.runs[0].background_color = Some(value.into());
    }
    let saved = writer_to_docx(&doc).unwrap();
    let xml = part(&saved, "word/document.xml");
    assert!(!xml.contains("transparent") && !xml.contains("rgb(") && !xml.contains("rgba("));
    assert_eq!(xml.matches(r#"<w:color w:val="FF7B2D"/>"#).count(), 5);
    for fill in ["0C2238", "11AA22", "0000FF", "7F7F7F"] {
        assert!(
            xml.contains(&format!(r#"<w:shd w:val="clear" w:fill="{fill}"/>"#)),
            "{fill}"
        );
    }
    let reopened = docx_to_writer(&saved).unwrap();
    let Block::Table(table) = &reopened.body[0] else {
        panic!()
    };
    let cell = &table.rows[0].cells[0];
    assert_eq!(cell.background_color.as_deref(), Some("#0C2238"));
    for block in &cell.blocks[..2] {
        assert_eq!(paragraph(block).runs[0].background_color, None);
    }
}

#[test]
fn table_borders_resolve_per_edge_and_preserve_explicit_cancellations() {
    use syntra_doc_engine::writer::table::Edge::*;
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:style w:type="table" w:styleId="Base">
        <w:tblPr><w:tblBorders><w:top w:val="single"/><w:bottom w:val="thick"/>
          <w:insideH w:val="dotted" w:sz="6" w:color="556677"/></w:tblBorders></w:tblPr>
        <w:tcPr><w:tcBorders><w:left w:val="single"/></w:tcBorders></w:tcPr>
        <w:tblStylePr w:type="firstRow"><w:tcPr><w:tcBorders><w:right w:val="double"/>
          <w:bottom w:val="wave"/></w:tcBorders></w:tcPr></w:tblStylePr>
      </w:style>
      <w:style w:type="table" w:styleId="Child"><w:basedOn w:val="Base"/>
        <w:tblPr><w:tblBorders><w:top w:val="double"/></w:tblBorders></w:tblPr>
        <w:tblStylePr w:type="firstRow"><w:tcPr><w:tcBorders><w:right w:val="dashed"/>
        </w:tcBorders></w:tcPr></w:tblStylePr>
      </w:style></w:styles>"#;
    let body = r#"<d:document xmlns:d="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <d:body><d:tbl><d:tblPr><d:tblStyle d:val="Child"/><d:tblBorders>
        <d:start d:val="nil"/><d:bottom d:val="none"></d:bottom>
        <d:end d:val="triple" d:sz="13" d:color="123456" d:themeColor="accent1"
          d:themeTint="AF" d:space="3" d:shadow="on" d:frame="false"/>
        </d:tblBorders><d:tblLook d:firstRow="1"/>
        <d:tblPrChange><d:tblPr><d:tblBorders><d:insideV d:val="dotted"/></d:tblBorders></d:tblPr></d:tblPrChange>
      </d:tblPr><d:tblGrid><d:gridCol/></d:tblGrid>
      <d:tr><d:tc><d:tcPr><d:tcBorders><d:bottom d:val="nil"/><d:tl2br d:val="dashDotStroked"/></d:tcBorders>
        <d:textDirection d:val="tbRl"/><d:tcPrChange><d:tcPr><d:tcBorders><d:bottom d:val="single"/>
        </d:tcBorders></d:tcPr></d:tcPrChange></d:tcPr><d:p/></d:tc></d:tr>
      <d:tr><d:tc><d:p/></d:tc></d:tr></d:tbl>
      <d:tbl><d:tr><d:tc><d:p/></d:tc></d:tr></d:tbl></d:body></d:document>"#;
    let mut doc = docx_to_writer(&replace_parts(&[
        ("word/document.xml", body),
        ("word/styles.xml", styles),
    ]))
    .unwrap();
    for _ in 0..2 {
        let Block::Table(table) = &doc.body[0] else {
            panic!()
        };
        let lines = &table.borders;
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[&Top].style, "double");
        assert_eq!(lines[&Left].style, "nil");
        assert_eq!(lines[&Bottom].style, "none");
        assert_eq!(lines[&InsideH].eighths_pt, Some(6));
        assert_eq!(lines[&InsideH].color.as_deref(), Some("556677"));
        let right = &lines[&Right];
        assert_eq!(right.style, "triple");
        assert_eq!((right.eighths_pt, right.space_pt), (Some(13), Some(3)));
        assert_eq!(right.theme_color.as_deref(), Some("accent1"));
        assert_eq!(right.theme_tint.as_deref(), Some("AF"));
        assert_eq!((right.shadow, right.frame), (Some(true), Some(false)));
        let cell = &table.rows[0].cells[0].layout.as_ref().unwrap().borders;
        assert_eq!(cell[&Right].style, "dashed");
        assert_eq!(cell[&Bottom].style, "nil");
        assert_eq!(cell[&Tl2br].style, "dashDotStroked");
        assert_eq!(cell[&Left].style, "single");
        assert_eq!(
            table.rows[1].cells[0]
                .layout
                .as_ref()
                .unwrap()
                .borders
                .len(),
            1
        );
        let saved = writer_to_docx(&doc).unwrap();
        let xml = part(&saved, "word/document.xml");
        assert_eq!(xml.matches("<w:tbl><w:tblPr>").count(), 2);
        let plain = xml.rsplit_once("<w:tbl><w:tblPr>").unwrap().1;
        assert!(plain.starts_with("<w:tblCellMar>"));
        assert!(plain.contains("</w:tblCellMar></w:tblPr><w:tblGrid>"));
        assert!(!plain.contains("<w:tblBorders>"));
        assert_eq!(xml.matches("<w:tblBorders>").count(), 1);
        assert_eq!(xml.matches("<w:tcBorders>").count(), 2);
        assert!(!xml.contains("<w:insideV"));
        doc = docx_to_writer(&saved).unwrap();
    }
}

#[test]
fn merged_cell_edges_follow_their_physical_rows_after_edits() {
    use syntra_doc_engine::writer::table::{Edge, Edit::*};
    let body = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:tbl><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>
      <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/><w:tcBorders><w:top w:val="double"/></w:tcBorders></w:tcPr><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
      <w:tr><w:tc><w:tcPr><w:vMerge/><w:tcBorders><w:bottom w:val="dashed" w:sz="5"/></w:tcBorders></w:tcPr><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
      </w:tbl></w:body></w:document>"#;
    let mut doc = docx_to_writer(&replace_parts(&[("word/document.xml", body)])).unwrap();
    let Block::Table(table) = doc.body.remove(0) else {
        panic!()
    };
    let expanded = table.edited(1, 0, RowBefore).unwrap();
    doc.body.push(Block::Table(expanded));
    // The server and editor both cross a tagged JSON block boundary.
    let doc: WriterDocument = serde_json::from_value(serde_json::to_value(doc).unwrap()).unwrap();
    let bytes = writer_to_docx(&doc).unwrap();
    assert!(!part(&bytes, "word/document.xml").contains("<w:gridSpan"));
    let mut reopened = docx_to_writer(&bytes).unwrap();
    let Block::Table(table) = reopened.body.remove(0) else {
        panic!()
    };
    let owner = &table.rows[0].cells[0];
    let layout = owner.layout.as_ref().unwrap();
    assert_eq!(owner.row_span, 3);
    assert_eq!(layout.continuation_borders.len(), 1);
    assert_eq!(
        layout.continuation_borders[&2][&Edge::Bottom].eighths_pt,
        Some(5)
    );
    let original = table.edited(1, 0, DeleteRow).unwrap();
    let split = original.clone().edited(0, 0, Split).unwrap();
    let promoted = original.edited(0, 0, DeleteRow).unwrap();
    for row in [&split.rows[1], &promoted.rows[0]] {
        let layout = row.cells[0].layout.as_ref().unwrap();
        assert_eq!(layout.borders[&Edge::Bottom].style, "dashed");
        assert!(layout.continuation_borders.is_empty());
    }
}

#[test]
fn table_style_flow_resolves_physical_cells_and_exports_direct_directions() {
    use syntra_doc_engine::writer::TextFlow::*;
    let styles = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:style w:type="table" w:styleId="Base" w:default="1">
        <w:tblPr><w:tblStyleRowBandSize w:val="2"/></w:tblPr>
        <w:tcPr><w:textDirection w:val="tbV"/></w:tcPr>
        <w:tblStylePr w:type="firstRow"><w:tcPr><w:textDirection w:val="tbRl"/></w:tcPr></w:tblStylePr>
        <w:tblStylePr w:type="firstCol"><w:tcPr><w:textDirection w:val="btLr"/></w:tcPr></w:tblStylePr>
        <w:tblStylePr w:type="lastCol"><w:tcPr><w:textDirection w:val="tbLrV"/></w:tcPr></w:tblStylePr>
        <w:tblStylePr w:type="band2Horz"><w:tcPr><w:textDirection w:val="tbRlV"/></w:tcPr></w:tblStylePr>
      </w:style>
      <w:style w:type="table" w:styleId="Derived">
        <w:basedOn w:val="Base"/>
        <w:tblStylePr w:type="firstRow"><w:tcPr><w:textDirection w:val="lrTb"/></w:tcPr></w:tblStylePr>
        <w:tblStylePr w:type="nwCell"><w:tcPr><w:textDirection w:val="tbRl"/></w:tcPr></w:tblStylePr>
        <w:tblStylePr w:type="band2Vert"><w:tcPr><w:textDirection w:val="btLr"/></w:tcPr></w:tblStylePr>
      </w:style>
    </w:styles>"#;
    let cell = "<w:tc><w:p/></w:tc>";
    let row = format!("<w:tr>{}</w:tr>", cell.repeat(4));
    let document = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:tbl><w:tblPr><w:tblStyle w:val="Derived"/><w:tblLook w:val="00A0" w:lastColumn="1"/></w:tblPr>
        <w:tblGrid>{}</w:tblGrid>
        <w:tr><w:trPr><w:tblHeader/></w:trPr>{cell}{cell}
          <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p/></w:tc>
        </w:tr>
        <w:tr><w:trPr><w:tblHeader/></w:trPr>{cell}{cell}{cell}
          <w:tc><w:tcPr><w:textDirection w:val="lrTbV"/></w:tcPr><w:p/></w:tc>
        </w:tr>
        <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p/></w:tc>{cell}{cell}{cell}</w:tr>
        <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>{cell}{cell}{cell}</w:tr>
        {row}
      </w:tbl>
      <w:tbl><w:tblPr><w:tblLook w:val="0620"/></w:tblPr><w:tblGrid><w:gridCol/></w:tblGrid>
        <w:tr>{cell}</w:tr><w:tr>{cell}</w:tr>
      </w:tbl>
    </w:body></w:document>"#,
        "<w:gridCol/>".repeat(4)
    );
    let package =
        |s: &str| replace_parts(&[("word/document.xml", &document), ("word/styles.xml", s)]);
    let mut doc = docx_to_writer(&package(styles)).unwrap();
    for _ in 0..2 {
        let flows = |i: usize| {
            let Block::Table(table) = &doc.body[i] else {
                panic!("expected table")
            };
            table
                .rows
                .iter()
                .map(|r| {
                    r.cells
                        .iter()
                        .map(|c| c.layout.as_ref().unwrap().text_flow.unwrap())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            flows(0),
            vec![
                vec![VerticalRl, Horizontal, VerticalLrRotated],
                vec![VerticalRl, Horizontal, Horizontal, HorizontalRotated],
                vec![BottomUp, HorizontalRotated, BottomUp, VerticalLrRotated],
                vec![HorizontalRotated, BottomUp, VerticalLrRotated],
                vec![
                    BottomUp,
                    VerticalRlRotated,
                    VerticalRlRotated,
                    VerticalLrRotated
                ],
            ]
        );
        assert_eq!(flows(1), vec![vec![VerticalRl], vec![HorizontalRotated]]);
        let saved = writer_to_docx(&doc).unwrap();
        let xml = part(&saved, "word/document.xml");
        assert_eq!(xml.matches("<w:textDirection ").count(), 20);
        assert!(!part(&saved, "word/styles.xml").contains("<w:textDirection"));
        doc = docx_to_writer(&saved).unwrap();
    }
    let cycle = styles.replace(
        r#"<w:basedOn w:val="Base"/>"#,
        r#"<w:basedOn w:val="Derived"/>"#,
    );
    assert!(
        docx_to_writer(&package(&cycle))
            .unwrap_err()
            .message
            .contains("Cyclic DOCX table style")
    );
}
