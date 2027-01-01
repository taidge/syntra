//! Stream standard OOXML parts, enforcing the same budgets as the reader.
use crate::ooxml::{EXTENDED_MIME, EXTENDED_REL, MAX_PART_BYTES, MAX_PARTS, MAX_TOTAL_BYTES};
use std::io::{Cursor, Write};
use zip::write::{SimpleFileOptions, ZipWriter};

use syntra_doc_engine::{ExtendedProperties, Presentation, Workbook, WriterDocument};

pub(crate) enum Document<'a> {
    Writer(&'a WriterDocument),
    Calc(&'a Workbook),
    Slides(&'a Presentation),
}

impl Document<'_> {
    fn properties(
        &self,
        out: &mut PackageWriter,
        props: &ExtendedProperties,
    ) -> std::io::Result<()> {
        write!(
            out,
            r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">"#
        )?;
        for (tag, value) in [
            ("Template", &props.template),
            ("Manager", &props.manager),
            ("Company", &props.company),
            ("PresentationFormat", &props.presentation_format),
            ("HyperlinkBase", &props.hyperlink_base),
        ] {
            if let Some(text) = value {
                write!(out, "<{tag}>{}</{tag}>", quick_xml::escape::escape(text))?;
            }
        }
        // Derived values must reflect edits. Never copy statistics or signatures.
        match self {
            Self::Writer(_) => (),
            Self::Slides(pres) => write!(
                out,
                "<Slides>{}</Slides><Notes>{}</Notes>",
                pres.slides.len(),
                pres.slides.iter().filter(|s| !s.notes.is_empty()).count()
            )?,
            Self::Calc(wb) => {
                let size = wb.sheets.len();
                write!(
                    out,
                    r#"<HeadingPairs><vt:vector size="2" baseType="variant"><vt:variant><vt:lpstr>Worksheets</vt:lpstr></vt:variant><vt:variant><vt:i4>{size}</vt:i4></vt:variant></vt:vector></HeadingPairs><TitlesOfParts><vt:vector size="{size}" baseType="lpstr">"#
                )?;
                for sheet in &wb.sheets {
                    write!(
                        out,
                        "<vt:lpstr>{}</vt:lpstr>",
                        quick_xml::escape::escape(&sheet.name)
                    )?;
                }
                write!(out, "</vt:vector></TitlesOfParts>")?;
            }
        }
        write!(out, "<Application>Syntra</Application></Properties>")
    }
}

pub(crate) struct PackageWriter {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    parts: usize,
    part_bytes: u64,
    total_bytes: u64,
}
impl PackageWriter {
    pub(crate) fn new() -> Self {
        Self {
            zip: ZipWriter::new(Cursor::new(Vec::new())),
            parts: 0,
            part_bytes: 0,
            total_bytes: 0,
        }
    }
    pub(crate) fn start_file(&mut self, name: impl Into<String>) -> Result<(), String> {
        if self.parts >= MAX_PARTS {
            return Err("Office package has too many parts".into());
        }
        self.zip
            .start_file(name.into(), SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        self.parts += 1;
        self.part_bytes = 0;
        Ok(())
    }
    pub(crate) fn manifest(&mut self, types: &str, doc: Document<'_>) -> Result<(), String> {
        let (main, title, properties) = match doc {
            Document::Writer(d) => (
                "word/document.xml",
                Some(&d.title),
                &d.metadata.extended_properties,
            ),
            Document::Calc(d) => ("xl/workbook.xml", None, &d.metadata.extended_properties),
            Document::Slides(d) => (
                "ppt/presentation.xml",
                Some(&d.title),
                &d.metadata.extended_properties,
            ),
        };
        let mut relationships = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="{main}"/>"#
        );
        self.start_file("[Content_Types].xml")?;
        self.write_all(types.as_bytes())
            .map_err(|e| e.to_string())?;
        if title.is_some() {
            relationships.push_str(r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>"#);
            write!(self,r#"<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>"#).map_err(|e|e.to_string())?;
        }
        if properties.is_some() {
            relationships.push_str(&format!(
                r#"<Relationship Id="rIdApp" Type="{EXTENDED_REL}" Target="docProps/app.xml"/>"#
            ));
            write!(
                self,
                r#"<Override PartName="/docProps/app.xml" ContentType="{EXTENDED_MIME}"/>"#
            )
            .map_err(|e| e.to_string())?;
        }
        write!(self, "</Types>").map_err(|e| e.to_string())?;
        self.start_file("_rels/.rels")?;
        write!(self, "{relationships}</Relationships>").map_err(|e| e.to_string())?;
        if let Some(title) = title {
            self.start_file("docProps/core.xml")?;
            write!(self,r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title></cp:coreProperties>"#, quick_xml::escape::escape(title)).map_err(|e|e.to_string())?;
        }
        if let Some(properties) = properties {
            self.start_file("docProps/app.xml")?;
            doc.properties(self, properties)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Vec<u8>, String> {
        self.zip
            .finish()
            .map(Cursor::into_inner)
            .map_err(|e| e.to_string())
    }
}

impl Write for PackageWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > MAX_PART_BYTES - self.part_bytes
            || bytes.len() as u64 > MAX_TOTAL_BYTES - self.total_bytes
        {
            return Err(std::io::Error::other(
                "Office package exceeds decompression budget",
            ));
        }
        let written = self.zip.write(bytes)?;
        self.part_bytes += written as u64;
        self.total_bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.zip.flush()
    }
}

#[test]
fn writer_limits_match_reader() {
    let mut package = PackageWriter::new();
    package.parts = MAX_PARTS - 1;
    package.start_file("last").unwrap();
    package.part_bytes = MAX_PART_BYTES;
    assert!(package.write_all(b"x").is_err());
    package.part_bytes = 0;
    package.total_bytes = MAX_TOTAL_BYTES;
    assert!(package.write_all(b"x").is_err());
    assert!(package.start_file("extra").is_err());
}
