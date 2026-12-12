//! Native model caches are used only while every OOXML part is unchanged.
//! An Office application may retain custom parts after editing the visible
//! document; trusting that stale cache would otherwise discard those edits.
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use sha2::{Digest, Sha256};
use zip::ZipArchive;
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::ooxml::{MAX_PART_BYTES, MAX_PARTS, MAX_TOTAL_BYTES};

/// Hash the exact uncompressed bytes accepted by the ZIP writer, including
/// fragmented writes. Only the bounded model and the digest list wait for the
/// final entry. No standard part is reopened or recompressed.
pub(crate) struct PackageWriter {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    cache: Vec<u8>,
    hashes: BTreeMap<String, String>,
    current: Option<String>,
    hash: Sha256,
    part_bytes: u64,
    total_bytes: u64,
}

impl PackageWriter {
    pub(crate) fn new(model: &impl serde::Serialize) -> Result<Self, String> {
        let mut cache = br#"{"model":"#.to_vec();
        crate::ooxml_import::write_model(model, &mut cache)?;
        Ok(Self {
            zip: ZipWriter::new(Cursor::new(Vec::new())),
            cache,
            hashes: BTreeMap::new(),
            current: None,
            hash: Sha256::new(),
            part_bytes: 0,
            total_bytes: 0,
        })
    }

    fn end_part(&mut self) {
        if let Some(name) = self.current.take() {
            self.hashes
                .insert(name, format!("{:x}", self.hash.finalize_reset()));
            self.part_bytes = 0;
        }
    }

    pub(crate) fn start_file(&mut self, name: impl Into<String>) -> Result<(), String> {
        self.end_part();
        // Reserve one entry for the native cache.
        if self.hashes.len() >= MAX_PARTS - 1 {
            return Err("Office package has too many parts".into());
        }
        let name = name.into();
        self.zip
            .start_file(&name, SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        self.current = Some(name);
        Ok(())
    }

    pub(crate) fn finish(mut self, native_path: &str) -> Result<Vec<u8>, String> {
        self.end_part();
        self.cache.extend_from_slice(br#","parts":"#);
        serde_json::to_writer(&mut self.cache, &self.hashes).map_err(|e| e.to_string())?;
        self.cache.push(b'}');
        if self.cache.len() > syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES * 2
            || self.cache.len() as u64 > MAX_TOTAL_BYTES - self.total_bytes
        {
            return Err("Office package exceeds native cache or total byte budget".into());
        }
        self.zip
            .start_file(native_path, SimpleFileOptions::default())
            .map_err(|e| e.to_string())?;
        self.zip.write_all(&self.cache).map_err(|e| e.to_string())?;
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
        self.hash.update(&bytes[..written]);
        self.part_bytes += written as u64;
        self.total_bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.zip.flush()
    }
}

pub fn read(bytes: &[u8], native_paths: &[&str]) -> Option<serde_json::Value> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let native_index = native_paths
        .iter()
        .find_map(|path| archive.index_for_name(path))?;
    let mut wrapper: serde_json::Value = {
        let mut file = archive.by_index(native_index).ok()?;
        if file.size() > (syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES * 2) as u64 {
            return None;
        }
        let mut data = Vec::new();
        crate::ooxml::bounded_with_limit(
            &mut file,
            (syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES * 2) as u64,
        )
        .read_to_end(&mut data)
        .ok()?;
        serde_json::from_slice(&data).ok()?
    };
    let hashes = wrapper.get("parts")?.as_object()?;
    if hashes.len() + 1 != archive.len() {
        return None;
    }
    let mut total = 0u64;
    for (name, expected) in hashes {
        let mut file = archive.by_name(name).ok()?;
        total = total.checked_add(file.size())?;
        if total > MAX_TOTAL_BYTES {
            return None;
        }
        let mut hash = Sha256::new();
        std::io::copy(&mut crate::ooxml::bounded(&mut file), &mut hash).ok()?;
        if expected.as_str()? != format!("{:x}", hash.finalize()) {
            return None;
        }
    }
    let model = wrapper.get_mut("model")?;
    crate::ooxml_import::model_budget(model).ok()?;
    Some(model.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_limits_include_the_final_native_entry() {
        let mut zip = PackageWriter::new(&()).unwrap();
        zip.start_file("sheet.xml").unwrap();
        zip.part_bytes = MAX_PART_BYTES - 1;
        assert!(zip.write_all(b"ab").is_err());
        zip.write_all(b"a").unwrap();
        zip.total_bytes = MAX_TOTAL_BYTES;
        assert!(
            zip.finish("customXml/model.json")
                .unwrap_err()
                .contains("budget")
        );
    }

    #[test]
    fn export_serializes_the_model_once() {
        struct Counted(std::cell::Cell<usize>);
        impl serde::Serialize for Counted {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.set(self.0.get() + 1);
                serializer.serialize_str("model")
            }
        }
        let model = Counted(std::cell::Cell::new(0));
        let mut zip = PackageWriter::new(&model).unwrap();
        zip.start_file("slide.xml").unwrap();
        zip.write_all(b"slide").unwrap();
        let bytes = zip.finish("customXml/model.json").unwrap();
        assert_eq!(model.0.get(), 1);
        assert_eq!(read(&bytes, &["customXml/model.json"]).unwrap(), "model");
    }

    #[test]
    fn externally_edited_ooxml_does_not_use_stale_native_model()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = "customXml/model.json";
        let mut zip = PackageWriter::new(&serde_json::json!({"title":"before"}))?;
        zip.start_file("empty.xml")?;
        zip.start_file("document.xml")?;
        zip.write_all(b"be")?;
        zip.write_all(b"fore")?;
        let sealed = zip.finish(path)?;
        let paths = ["customXml/renamed-model.json", path];
        assert_eq!(read(&sealed, &paths).unwrap()["title"], "before");
        let mut source = ZipArchive::new(Cursor::new(&sealed)).unwrap();
        assert_eq!(source.len(), 3);
        assert_eq!(source.by_index(2)?.name()?, path);
        let mut edited = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..source.len() {
            let mut file = source.by_index(index).unwrap();
            let name = file.name()?.into_owned();
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            edited
                .start_file(&name, SimpleFileOptions::default())
                .unwrap();
            edited
                .write_all(if name == "document.xml" {
                    b"after"
                } else {
                    &data
                })
                .unwrap();
        }
        assert!(read(&edited.finish().unwrap().into_inner(), &paths).is_none());
        Ok(())
    }
}
