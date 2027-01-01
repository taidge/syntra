//! Shared resource budget for untrusted Office packages, including fallback parsers.
use crate::{ExportFormat, ooxml_import as opc};
use std::io::{Cursor, Read};
use syntra_doc_engine::ExtendedProperties;
use syntra_doc_engine::diagnostic::{Category, Diagnostic};
use zip::ZipArchive;

pub struct Package<'a> {
    pub archive: opc::Archive<'a>,
    pub root: opc::Links,
    pub main: String,
    pub strict: bool,
    pub extended_properties: Option<Box<ExtendedProperties>>,
}

impl Package<'_> {
    pub fn read_main(&mut self) -> Result<(opc::Node, opc::Links), Diagnostic> {
        let node = opc::part(&mut self.archive, &self.main)
            .map_err(|msg| Diagnostic::new(Category::InvalidXml, &self.main, "/", msg))?;
        let links = opc::relationships(&mut self.archive, &self.main).map_err(|msg| {
            Diagnostic::new(
                Category::InvalidRelationship,
                &opc::relationships_path(&self.main),
                "/Relationships",
                msg,
            )
        })?;
        Ok((node, links))
    }
}

pub const STRICT_CONVERSION: &str =
    "Strict OOXML source. Edited files are exported as Transitional OOXML.";

pub const MAX_PARTS: usize = 4096;
pub const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 200 * 1024 * 1024;

/// Enforce the actual inflated byte count independently of ZIP metadata.
pub struct BoundedReader<R> {
    inner: R,
    remaining: u64,
}
pub fn bounded<R: Read>(reader: R) -> BoundedReader<R> {
    bounded_with_limit(reader, MAX_PART_BYTES)
}
pub fn bounded_with_limit<R: Read>(reader: R, limit: u64) -> BoundedReader<R> {
    BoundedReader {
        inner: reader,
        remaining: limit,
    }
}
impl<R: Read> Read for BoundedReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.remaining == 0 {
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? != 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Office part exceeds actual decompression budget",
                ));
            }
            return Ok(0);
        }
        let available = buffer
            .len()
            .min(self.remaining.min(usize::MAX as u64) as usize);
        let read = self.inner.read(&mut buffer[..available])?;
        self.remaining -= read as u64;
        Ok(read)
    }
}

pub fn validate(bytes: &[u8], format: ExportFormat) -> Result<Package<'_>, Diagnostic> {
    if bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        return Err(Diagnostic::new(
            Category::Unsupported,
            "/",
            "container",
            "Compound Office container (legacy or encrypted) is not editable",
        ));
    }
    let package =
        |message: String| Diagnostic::new(Category::InvalidPackage, "/", "ZIP directory", message);
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|error| package(error.to_string()))?;
    if archive.len() > MAX_PARTS {
        return Err(Diagnostic::new(
            Category::ResourceLimit,
            "/",
            "ZIP directory",
            "Office package has too many parts",
        ));
    }
    let mut total = 0u64;
    let mut names = std::collections::HashSet::new();
    for index in 0..archive.len() {
        let file = archive
            .by_index(index)
            .map_err(|error| package(error.to_string()))?;
        let name = file
            .name()
            .map_err(|error| package(error.to_string()))?
            .into_owned();
        let problem = |category, message: &str| {
            Diagnostic::new(category, &name, format!("ZIP entry {index}"), message)
        };
        if name
            .rsplit('/')
            .next()
            .is_some_and(|file| file.eq_ignore_ascii_case("vbaProject.bin"))
        {
            return Err(problem(
                Category::Unsupported,
                "Macro-enabled packages are not editable",
            ));
        }
        if !names.insert(name.clone()) {
            return Err(problem(
                Category::InvalidPackage,
                "Office package has duplicate part names",
            ));
        }
        if file.enclosed_name().is_none() {
            return Err(problem(
                Category::InvalidPackage,
                "Office package contains an invalid part path",
            ));
        }
        total = total.saturating_add(file.size());
        if file.size() > MAX_PART_BYTES || total > MAX_TOTAL_BYTES {
            return Err(problem(
                Category::ResourceLimit,
                "Office package exceeds decompression budget",
            ));
        }
        let expected = file.size();
        let actual = std::io::copy(&mut file.take(expected + 1), &mut std::io::sink())
            .map_err(|error| problem(Category::InvalidPackage, &error.to_string()))?;
        if actual != expected {
            return Err(problem(
                Category::InvalidPackage,
                "Office part size does not match its contents",
            ));
        }
    }
    let relationship_error = |reason: &str| {
        Diagnostic::new(
            Category::InvalidRelationship,
            "_rels/.rels",
            "officeDocument",
            reason,
        )
    };
    let root = opc::relationships(&mut archive, "").map_err(|msg| relationship_error(&msg))?;
    let mut documents = root
        .values()
        .filter(|r| r.kind.ends_with("/officeDocument"));
    let Some(link) = documents.next() else {
        return Err(relationship_error("Missing Office document relationship"));
    };
    if link.external || documents.next().is_some() {
        return Err(relationship_error(
            "Expected one internal relationship to the declared Office main part",
        ));
    }
    let strict =
        link.kind == "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
    let main = link.target.clone();
    let properties = extended_part(&root, strict)?;
    check_content_types(&mut archive, format, &main, properties)?;
    let extended_properties = properties
        .map(|path| read_properties(&mut archive, path, strict))
        .transpose()?;
    if !names.contains(&main) {
        return Err(Diagnostic::new(
            Category::MissingPart,
            &main,
            "/",
            "Missing Office main part",
        ));
    }
    Ok(Package {
        archive,
        root,
        main,
        strict,
        extended_properties,
    })
}

pub(crate) const EXTENDED_MIME: &str =
    "application/vnd.openxmlformats-officedocument.extended-properties+xml";
pub(crate) const EXTENDED_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties";
const STRICT_EXTENDED_REL: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/extendedProperties";

fn extended_part(root: &opc::Links, strict: bool) -> Result<Option<&str>, Diagnostic> {
    let mut target = None;
    let expected = if strict {
        STRICT_EXTENDED_REL
    } else {
        EXTENDED_REL
    };
    for link in root
        .values()
        .filter(|link| matches!(link.kind.as_str(), EXTENDED_REL | STRICT_EXTENDED_REL))
    {
        if link.external || link.kind != expected || target.replace(link.target.as_str()).is_some()
        {
            return Err(Diagnostic::new(
                Category::InvalidRelationship,
                "_rels/.rels",
                "extendedProperties",
                "Expected one internal extended properties relationship in the document dialect",
            ));
        }
    }
    Ok(target)
}

fn read_properties(
    archive: &mut opc::Archive<'_>,
    path: &str,
    strict: bool,
) -> Result<Box<ExtendedProperties>, Diagnostic> {
    let invalid = |location: &str, reason: &str| {
        Diagnostic::new(Category::InvalidXml, path, location, reason)
    };
    let root = opc::optional(archive, path)
        .map_err(|msg| invalid("/", &msg))?
        .ok_or_else(|| {
            Diagnostic::new(
                Category::MissingPart,
                path,
                "/",
                "Missing extended properties",
            )
        })?;
    let ns = opc::Namespace::ExtendedProperties { strict };
    if root.name != "Properties" || root.namespace != ns {
        return Err(invalid(
            "/",
            "Invalid extended properties root or namespace",
        ));
    }
    let mut properties = Box::<ExtendedProperties>::default();
    for node in root.children {
        let field = match node.name.as_str() {
            "Template" => &mut properties.template,
            "Manager" => &mut properties.manager,
            "Company" => &mut properties.company,
            "PresentationFormat" => &mut properties.presentation_format,
            "HyperlinkBase" => &mut properties.hyperlink_base,
            _ => continue,
        };
        if node.namespace != ns || !node.children.is_empty() || field.is_some() {
            return Err(invalid(
                &format!("/Properties/{}", node.name),
                "Expected a single extended text property",
            ));
        }
        *field = Some(node.text);
    }
    Ok(properties)
}

fn check_content_types(
    archive: &mut opc::Archive<'_>,
    format: ExportFormat,
    main: &str,
    properties: Option<&str>,
) -> Result<(), Diagnostic> {
    const PART: &str = "[Content_Types].xml";
    let invalid =
        |message: &str| Diagnostic::new(Category::InvalidPackage, PART, "/Types", message);
    let root = opc::optional(archive, PART)
        .map_err(|msg| invalid(&msg))?
        .ok_or_else(|| {
            Diagnostic::new(
                Category::MissingPart,
                PART,
                "/",
                "Missing Office content types",
            )
        })?;
    if root.name != "Types" {
        return Err(invalid("Invalid content types root"));
    }
    let expected = format!("{}.main+xml", format.mime_type());
    let mut defaults = std::collections::HashMap::new();
    let mut overrides = std::collections::HashMap::new();
    let mut declared_main = None;
    let mut unsupported = None;
    for entry in &root.children {
        let mime = entry.attr("ContentType").unwrap_or("").to_ascii_lowercase();
        let location = entry.attr("PartName").unwrap_or("/Types/Default");
        if mime.contains("macroenabled")
            || mime.contains("vbaproject")
            || mime.contains(".template.main")
            || mime.contains(".slideshow.main")
        {
            // XLSB may declare the same variant on both .bin and the main
            // workbook. Prefer the selected part regardless of XML order.
            if location.strip_prefix('/') == Some(main)
                || matches!(unsupported, None | Some("/Types/Default"))
            {
                unsupported = Some(location);
            }
            continue;
        }
        if mime != expected
            && mime.ends_with(".main+xml")
            && mime.starts_with("application/vnd.openxmlformats-officedocument.")
        {
            return Err(Diagnostic::new(
                Category::InvalidPackage,
                PART,
                location,
                "Declared Office main part does not match the requested format",
            ));
        }
        match entry.name.as_str() {
            "Override" => {
                let path = location
                    .strip_prefix('/')
                    .filter(|path| !path.is_empty())
                    .ok_or_else(|| invalid("Invalid part name"))?;
                if mime == expected && declared_main.replace(path).is_some() {
                    return Err(invalid("Multiple Office main parts"));
                }
                if overrides.insert(path, mime).is_some() {
                    return Err(invalid("Duplicate part content type"));
                }
            }
            "Default" => {
                let ext = entry
                    .attr("Extension")
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| invalid("Missing default extension"))?;
                if defaults.insert(ext.to_ascii_lowercase(), mime).is_some() {
                    return Err(invalid("Duplicate default content type"));
                }
            }
            _ => return Err(invalid("Unknown content type declaration")),
        }
    }
    if let Some(location) = unsupported {
        return Err(Diagnostic::new(
            Category::Unsupported,
            PART,
            location,
            "This Office variant is not editable",
        ));
    }
    if declared_main.is_some_and(|path| path != main) {
        return Err(Diagnostic::new(
            Category::InvalidRelationship,
            "_rels/.rels",
            "officeDocument",
            "Root relationship does not select the declared Office main part",
        ));
    }
    let content_type = |path: &str| {
        overrides
            .get(path)
            .or_else(|| {
                let (_, ext) = path.rsplit_once('.')?;
                defaults.get(&ext.to_ascii_lowercase())
            })
            .map(String::as_str)
    };
    if content_type(main) != Some(&expected) {
        return Err(invalid(
            "Missing or incorrect Office main part content type",
        ));
    }
    if overrides
        .iter()
        .any(|(&path, mime)| mime == EXTENDED_MIME && Some(path) != properties)
    {
        return Err(invalid("Unrelated extended properties part"));
    }
    if properties.is_some_and(|part| content_type(part) != Some(EXTENDED_MIME)) {
        return Err(invalid(
            "Missing or incorrect extended properties content type",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::{SimpleFileOptions, ZipWriter};
    #[test]
    fn rejects_compressed_bomb_before_fallback_parser_allocates() {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file(
                "word/document.xml",
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        let block = [b' '; 1024 * 1024];
        for _ in 0..65 {
            archive.write_all(&block).unwrap();
        }
        let bytes = archive.finish().unwrap().into_inner();
        assert!(bytes.len() < 1024 * 1024);
        let diagnostic = crate::docx::docx_to_writer(&bytes).unwrap_err();
        assert_eq!(diagnostic.category, Category::ResourceLimit);
        assert_eq!(diagnostic.part, "word/document.xml");
        assert_eq!(
            crate::pptx::pptx_to_presentation(&bytes).unwrap_err(),
            diagnostic
        );
        assert_eq!(
            crate::xlsx::xlsx_to_workbook(&bytes).unwrap_err(),
            diagnostic
        );
    }
    #[test]
    fn forged_small_uncompressed_size_cannot_bypass_actual_read_budget() {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file(
                "word/document.xml",
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        archive.write_all(&vec![b'a'; 2 * 1024 * 1024]).unwrap();
        let mut bytes = archive.finish().unwrap().into_inner();
        let local = bytes.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
        let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[local + 22..local + 26].copy_from_slice(&1u32.to_le_bytes());
        bytes[central + 24..central + 28].copy_from_slice(&1u32.to_le_bytes());
        assert!(
            validate(&bytes, crate::ExportFormat::Docx).is_err(),
            "actual inflate count must match declared size"
        );
        let mut bounded = bounded_with_limit(Cursor::new(vec![b'a'; 1025]), 1024);
        let mut data = Vec::new();
        assert!(bounded.read_to_end(&mut data).is_err());
        assert!(
            data.len() <= 1024,
            "only the bounded allocation is retained"
        );
    }
}
