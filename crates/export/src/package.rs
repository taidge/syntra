//! Stream standard OOXML parts, enforcing the same budgets as the reader.
use crate::ooxml::{MAX_PART_BYTES, MAX_PARTS, MAX_TOTAL_BYTES};
use std::io::{Cursor, Write};
use zip::write::{SimpleFileOptions, ZipWriter};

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
