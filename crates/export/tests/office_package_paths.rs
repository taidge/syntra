//! Metamorphic checks against every source registered in the Office schema manifest.
//! Deliberately independent of the production OPC reader.
use quick_xml::{
    Reader, Writer,
    events::{BytesEnd, BytesStart, Event},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
    path::Path,
};
use syntra_export::{docx::docx_to_writer, pptx::pptx_to_presentation, xlsx::xlsx_to_workbook};
use zip::{
    ZipArchive,
    write::{SimpleFileOptions, ZipWriter},
};

fn moved(name: &str) -> String {
    match name {
        "[Content_Types].xml" | "_rels/.rels" => name.to_owned(),
        _ => format!("repacked/{}", name.replace(".xml", ".moved.xml")),
    }
}

fn alias(key: &str) -> String {
    for prefix in ["r", "w", "a", "p"] {
        if key == format!("xmlns:{prefix}") {
            return format!("xmlns:alt{prefix}");
        }
        if key
            .strip_prefix(prefix)
            .is_some_and(|tail| tail.starts_with(':'))
        {
            return format!("alt{key}");
        }
    }
    key.into()
}

fn rewrite(part: &str, bytes: &[u8]) -> Vec<u8> {
    let mut reader = Reader::from_reader(bytes);
    let mut out = Writer::new(Vec::new());
    loop {
        let event = reader.read_event().unwrap();
        let empty = matches!(&event, Event::Empty(_));
        match event {
            Event::Eof => break,
            Event::Start(item) | Event::Empty(item) => {
                let name = item.name();
                let tag = std::str::from_utf8(name.as_ref()).unwrap();
                let mut new = BytesStart::new(alias(tag));
                let external = item
                    .try_get_attribute("TargetMode")
                    .unwrap()
                    .is_some_and(|a| a.value.as_ref() == b"External");
                for attr in item.attributes() {
                    let attr = attr.unwrap();
                    let key = std::str::from_utf8(attr.key.as_ref()).unwrap();
                    let value = std::str::from_utf8(&attr.value).unwrap();
                    let changed = match key {
                        "PartName" if part == "[Content_Types].xml" => {
                            format!("/{}", moved(value.strip_prefix('/').unwrap()))
                        }
                        "Target" if part.ends_with(".rels") && !external => {
                            if let Some(absolute) = value.strip_prefix('/') {
                                format!("/{}", moved(absolute))
                            } else if part == "_rels/.rels" {
                                moved(value)
                            } else {
                                value.replace(".xml", ".moved.xml")
                            }
                        }
                        "Id" if part.ends_with(".rels") => format!("key_{value}"),
                        "r:id" | "r:embed" | "r:link" if !value.is_empty() => {
                            format!("key_{value}")
                        }
                        _ => value.to_owned(),
                    };
                    new.push_attribute((alias(key).as_bytes(), changed.as_bytes()));
                }
                out.write_event(if empty {
                    Event::Empty(new)
                } else {
                    Event::Start(new)
                })
                .unwrap();
            }
            Event::End(end) => out
                .write_event(Event::End(BytesEnd::new(alias(
                    std::str::from_utf8(end.name().as_ref()).unwrap(),
                ))))
                .unwrap(),
            other => out.write_event(other).unwrap(),
        }
    }
    out.into_inner()
}

fn repack(original: &[u8]) -> Vec<u8> {
    let mut source = ZipArchive::new(Cursor::new(original)).unwrap();
    let mut result = ZipWriter::new(Cursor::new(Vec::new()));
    for index in (0..source.len()).rev() {
        let mut item = source.by_index(index).unwrap();
        let path = item.name().unwrap().into_owned();
        result
            .start_file(moved(&path), SimpleFileOptions::default())
            .unwrap();
        if path.ends_with(".xml") || path.ends_with(".rels") {
            let mut bytes = Vec::new();
            item.read_to_end(&mut bytes).unwrap();
            result.write_all(&rewrite(&path, &bytes)).unwrap();
        } else {
            std::io::copy(&mut item, &mut result).unwrap();
        }
    }
    result.finish().unwrap().into_inner()
}

fn read(file: &str, bytes: &[u8]) -> Value {
    let mut value = match file.rsplit('.').next().unwrap() {
        "docx" => serde_json::to_value(docx_to_writer(bytes).unwrap()),
        "pptx" => serde_json::to_value(pptx_to_presentation(bytes).unwrap()),
        "xlsx" => serde_json::to_value(xlsx_to_workbook(bytes).unwrap()),
        _ => panic!("Unknown fixture {file}"),
    }
    .unwrap();
    canonical(&mut value, "", &mut BTreeMap::new());
    value
}

// Random model IDs and Writer's XML-derived revision IDs can differ.
// Preserve repeated references, including the video ID in the warning.
fn identity(ids: &mut BTreeMap<String, usize>, id: &str) -> String {
    let n = ids.len();
    format!("uuid-{}", ids.entry(id.to_owned()).or_insert(n))
}

fn canonical(v: &mut Value, key: &str, ids: &mut BTreeMap<String, usize>) {
    match v {
        Value::Object(map) => {
            for (k, x) in map {
                if key == "metadata" && matches!(k.as_str(), "created_at" | "modified_at") {
                    *x = Value::Null;
                } else {
                    canonical(x, k, ids)
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                canonical(item, key, ids)
            }
        }
        Value::String(s)
            if (key == "id" || key.ends_with("_id"))
                && uuid::Uuid::parse_str(s)
                    .is_ok_and(|id| matches!(id.get_version_num(), 4 | 8)) =>
        {
            *s = identity(ids, s);
        }
        Value::String(s) if matches!(key, "part" | "import_warnings") => {
            if let Some(rest) = s.strip_prefix("repacked/") {
                *s = rest.replacen(".moved.xml", ".xml", 1);
            } else if let Some((id, text)) =
                s.strip_prefix("Video ").and_then(|v| v.split_once(' '))
                && uuid::Uuid::parse_str(id).is_ok()
            {
                *s = format!("Video {} {text}", identity(ids, id));
            }
        }
        _ => {}
    }
}

fn first_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) if a.keys().eq(b.keys()) => a
            .iter()
            .find_map(|(k, x)| first_diff(x, &b[k], &format!("{path}/{k}"))),
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(i, (x, y))| first_diff(x, y, &format!("{path}/{i}"))),
        _ if a == b => None,
        _ => Some(format!(
            "{path}: {:.128} vs {:.128}",
            a.to_string(),
            b.to_string()
        )),
    }
}

#[test]
fn edited_properties_use_current_sheet_names_and_slide_counts() {
    fn app(bytes: Vec<u8>) -> String {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        std::io::read_to_string(archive.by_name("docProps/app.xml").unwrap()).unwrap()
    }

    let mut book = xlsx_to_workbook(include_bytes!("fixtures/strict.xlsx")).unwrap();
    book.sheets[0].name = "A & B".into();
    book.sheets
        .push(syntra_doc_engine::Sheet::new("预算".into()));
    let xml = app(syntra_export::xlsx::workbook_to_xlsx(&book).unwrap());
    assert!(xml.contains("<vt:i4>2</vt:i4>"));
    assert!(xml.contains(r#"<TitlesOfParts><vt:vector size="2" baseType="lpstr"><vt:lpstr>A &amp; B</vt:lpstr><vt:lpstr>预算</vt:lpstr></vt:vector></TitlesOfParts>"#));
    assert!(!xml.contains(">Data<"));

    let mut deck = pptx_to_presentation(include_bytes!("fixtures/strict.pptx")).unwrap();
    let mut slide = syntra_doc_engine::Slide::new(deck.slides[0].layout);
    slide.notes = "Presenter".into();
    deck.slides.push(slide);
    let xml = app(syntra_export::pptx::presentation_to_pptx(&deck).unwrap());
    assert!(xml.contains("<Slides>2</Slides><Notes>1</Notes>"));
}

#[test]
fn extended_properties_follow_one_typed_internal_root_relationship() {
    use syntra_doc_engine::diagnostic::Category::*;
    let rel = "_rels/.rels";
    let part = "metadata/properties.xml";
    let ct = "[Content_Types].xml";
    let source = include_bytes!("fixtures/strict.docx");
    for (file, before, after, category) in [
        (
            rel,
            r#"Id="extendedProperties""#,
            r#"TargetMode="External" Id="extendedProperties""#,
            InvalidRelationship,
        ),
        (
            rel,
            "</Relationships>",
            r#"<Relationship Id="other" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/extendedProperties" Target="metadata/properties.xml"/></Relationships>"#,
            InvalidRelationship,
        ),
        (ct, "extended-properties+xml", "plain+xml", InvalidPackage),
        (
            part,
            "http://purl.oclc.org/ooxml/officeDocument/extendedProperties",
            "urn:fake",
            InvalidXml,
        ),
        (
            part,
            "<Company>",
            r#"<Company xmlns="urn:fake">"#,
            InvalidXml,
        ),
        (part, "<Company>", "<Company/><Company>", InvalidXml),
        (part, "<Company>", "<Company><text/>", InvalidXml),
    ] {
        let mut input = ZipArchive::new(Cursor::new(source)).unwrap();
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..input.len() {
            let mut entry = input.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            out.start_file(&name, SimpleFileOptions::default()).unwrap();
            let mut xml = String::new();
            entry.read_to_string(&mut xml).unwrap();
            if name == file {
                assert!(xml.contains(before));
                xml = xml.replacen(before, after, 1);
            }
            out.write_all(xml.as_bytes()).unwrap();
        }
        let error = docx_to_writer(&out.finish().unwrap().into_inner()).unwrap_err();
        assert_eq!(error.category, category, "{error:?}");
        assert_eq!(error.part, file);
    }
}

#[test]
fn all_office_sources_are_independent_of_zip_layout_and_xml_spelling() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let out = std::env::var_os("SYNTRA_REPACKED").map(std::path::PathBuf::from);
    let mut errors = Vec::new();
    for name in include_str!("../../../tests/office/schema/inputs.txt").split_whitespace() {
        eprintln!("checking {name}");
        let bytes = std::fs::read(fixtures.join(name)).unwrap();
        let variant = repack(&bytes);
        if let Some(out) = &out {
            std::fs::write(out.join(name), &variant).unwrap();
        }
        let original = read(name, &bytes);
        let transformed = read(name, &variant);
        if let Some(diff) = first_diff(&original, &transformed, name) {
            errors.push(diff);
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
