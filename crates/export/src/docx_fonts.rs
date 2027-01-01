//! Resolve Word's font slots after applying paragraph, character and direct styles.
use super::DocumentFonts;
use super::{BytesStart, Event, Reader, RunProperties, TextRun, Typeface, attr_val};
use std::collections::BTreeMap;
use std::fmt::Write;
use syntra_doc_engine::writer::{FontCharset, FontScheme};

type Charsets = BTreeMap<String, FontCharset>;

pub(super) fn read_charsets(xml: &str) -> Result<Charsets, String> {
    let mut table = Charsets::new();
    if xml.is_empty() {
        return Ok(table);
    }
    let root = crate::ooxml_import::parse(xml)?;
    for font in root.children.iter().filter(|e| e.name == "font") {
        let Some(declaration) = font.child("charset") else {
            continue;
        };
        let name = font
            .attr("name")
            .filter(|s| !s.trim().is_empty())
            .ok_or("Missing font name")?;
        // CT_Charset gives characterSet precedence over the numeric legacy code.
        let charset = if let Some(value) = declaration.attr("characterSet") {
            FontCharset::Iana(value.to_owned())
        } else if let Some(value) = declaration.attr("val") {
            let value = value.trim();
            if value.len() != 2 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("Invalid charset for font {name}"));
            }
            FontCharset::Windows(u8::from_str_radix(value, 16).map_err(|e| e.to_string())?)
        } else {
            continue;
        };
        table.insert(name.to_owned(), charset);
    }
    Ok(table)
}

pub(super) fn table_part(table: &Charsets) -> Option<super::sections::Part> {
    if table.is_empty() {
        return None;
    }
    let mut xml = String::from(
        r#"<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    );
    for (name, charset) in table {
        write!(
            xml,
            r#"<w:font w:name="{}"><w:charset "#,
            super::escape_xml(name)
        )
        .unwrap();
        match charset {
            FontCharset::Windows(code) => write!(xml, r#"w:val="{code:02X}""#),
            FontCharset::Iana(value) => {
                write!(xml, r#"w:characterSet="{}""#, super::escape_xml(value))
            }
        }
        .unwrap();
        xml.push_str("/></w:font>");
    }
    xml.push_str("</w:fonts>");
    Some(super::sections::Part {
        name: "fontTable.xml".into(),
        id: "rFonts".into(),
        kind: "fontTable",
        xml,
    })
}

pub(super) fn parse(
    xml: &str,
    settings: &str,
    charsets: Charsets,
) -> Result<DocumentFonts, String> {
    let mut settings_reader = Reader::from_str(settings);
    let mut scheme = FontScheme::default();
    loop {
        match settings_reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e))
                if e.local_name().as_ref() == b"themeFontLang" =>
            {
                scheme.language = attr_val(&e, b"val");
                scheme.east_asia_language = attr_val(&e, b"eastAsia");
                scheme.bidi_language = attr_val(&e, b"bidi");
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(e.to_string()),
            _ => {}
        }
    }
    let mut reader = Reader::from_str(xml);
    let mut family = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e))
                if matches!(e.local_name().as_ref(), b"majorFont" | b"minorFont") =>
            {
                family = Some(if e.local_name().as_ref() == b"majorFont" {
                    "major"
                } else {
                    "minor"
                });
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if let Some(family) = family {
                    let face = attr_val(&e, b"typeface").filter(|value| !value.is_empty());
                    let key = match e.local_name().as_ref() {
                        b"latin" => Some("latin".into()),
                        b"ea" => Some("ea".into()),
                        b"cs" => Some("cs".into()),
                        b"font" => attr_val(&e, b"script")
                            .filter(|v| v.len() == 4 && v.bytes().all(|c| c.is_ascii_alphabetic())),
                        _ => None,
                    };
                    if let (Some(face), Some(key)) = (face, key) {
                        let group = if family == "major" {
                            &mut scheme.major
                        } else {
                            &mut scheme.minor
                        };
                        group.insert(key, face);
                    }
                }
            }
            Ok(Event::End(e)) if matches!(e.local_name().as_ref(), b"majorFont" | b"minorFont") => {
                family = None
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(format!("xml parse theme fonts: {error}")),
            _ => {}
        }
    }
    Ok(DocumentFonts::new(scheme, charsets))
}

impl RunProperties {
    pub(super) fn read_fonts(&mut self, e: &BytesStart, theme: &DocumentFonts) {
        let resolve = |slot: &[u8], key: &[u8]| {
            attr_val(e, key)
                .filter(|s| theme.get(s).is_some())
                .map(Typeface::Theme)
                .or_else(|| {
                    attr_val(e, slot)
                        .filter(|v| !v.trim().is_empty())
                        .map(Typeface::Named)
                })
        };
        self.typography.ascii = resolve(b"ascii", b"asciiTheme");
        self.typography.high_ansi = resolve(b"hAnsi", b"hAnsiTheme");
        self.typography.east_asia = resolve(b"eastAsia", b"eastAsiaTheme");
        self.typography.complex = resolve(b"cs", b"cstheme");
        self.typography.east_asia_hint = attr_val(e, b"hint").map(|v| v == "eastAsia");
    }

    pub(super) fn append_text(
        &self,
        pieces: &mut Vec<TextRun>,
        content: &mut String,
        theme: &DocumentFonts,
    ) {
        if content.is_empty() {
            return;
        }
        let complex = self.rtl.unwrap_or(false) || self.complex_script.unwrap_or(false);

        theme.segments(
            &self.typography,
            complex,
            std::mem::take(content),
            |text, family| {
                let mut piece = TextRun::default();
                self.apply(&mut piece);
                piece.font_family = family.map(str::to_owned);
                piece.text = text;
                pieces.push(piece);
            },
        );
    }
}
