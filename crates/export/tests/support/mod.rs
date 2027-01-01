use std::io::{Cursor, Write};

pub fn change(source: &[u8], old: &str, new: &str) -> Vec<u8> {
    change_part(source, "word/document.xml", old, new)
}

pub fn change_part(source: &[u8], part: &str, old: &str, new: &str) -> Vec<u8> {
    let mut input = zip::ZipArchive::new(Cursor::new(source)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut file = input.by_index(i).unwrap();
        if file.name().unwrap() == part {
            let xml = std::io::read_to_string(&mut file).unwrap();
            assert!(xml.contains(old));
            out.start_file(part, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(xml.replacen(old, new, 1).as_bytes()).unwrap();
        } else {
            out.raw_copy_file(file).unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}
