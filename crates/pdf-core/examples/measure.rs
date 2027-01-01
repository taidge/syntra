//! Run with cargo run --release -p syntra-pdf-core --example measure -- file.pdf
use std::time::Instant;
use syntra_pdf_core::{
    hayro::hayro_syntax::{Pdf, PdfData},
    layout, preview,
};

fn main() {
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).unwrap();
        for _ in 0..3 {
            let input = PdfData::from(data.clone());
            let start = Instant::now();
            let pdf = Pdf::new(input).unwrap();
            let page = &pdf.pages()[0];
            let pix = preview(page).unwrap();
            let elapsed = start.elapsed();
            let text = Instant::now();
            let count = layout(page).runs.len();
            println!(
                "{}x{} parse + render {:?}, {} runs in {:?}",
                pix.width(),
                pix.height(),
                elapsed,
                count,
                text.elapsed()
            );
        }
    }
}
