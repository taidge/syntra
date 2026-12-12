//! Run each scenario in its own process for comparable process peak RSS.
//! cargo test --release -p syntra-export --test office_export_benchmarks -- --ignored --nocapture --test-threads=1 sparse_xlsx
//! Replace sparse_xlsx with media_pptx for the presentation workload.
use std::io::Cursor;
use std::time::Instant;

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use syntra_doc_engine::calc::{CellRef, CellValue, SheetDrawingPosition, SheetImage, Workbook};
use syntra_doc_engine::slides::{Presentation, SlideElement, SlideLayout};
use syntra_export::{pptx, xlsx};
use uuid::Uuid;

fn image_url() -> String {
    let mut state = 17u32;
    let pixels = image::RgbImage::from_fn(768, 512, |_, _| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [_, r, g, b] = state.to_le_bytes();
        image::Rgb([r, g, b])
    });
    let mut png = Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png.into_inner())
    )
}

#[path = "../../../tests/benchmark/process_metrics.rs"]
mod process_metrics;
use process_metrics::peak_rss_bytes;

fn measure<T: serde::Serialize>(
    scenario: &str,
    model: &T,
    export: fn(&T) -> Result<Vec<u8>, String>,
) {
    const SAMPLES: usize = 20;
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(model).unwrap()));
    let warmup = export(model).expect("warm-up export");
    let archive = zip::ZipArchive::new(Cursor::new(warmup.as_slice())).unwrap();
    assert!(
        archive
            .file_names()
            .any(|part| part.unwrap().contains("/media/"))
    );
    let parts = archive.len();
    let output_bytes = warmup.len();
    drop(archive);
    drop(warmup);
    let mut elapsed = Vec::new();
    for _ in 0..SAMPLES {
        let start = Instant::now();
        let result = export(model);
        let ms = start.elapsed().as_secs_f64() * 1000.;
        match result {
            Ok(bytes) if !bytes.is_empty() => elapsed.push(ms),
            other => eprintln!("Export failed: {:?}", other.err()),
        }
    }
    elapsed.sort_by(f64::total_cmp);
    let p95 = elapsed.get((elapsed.len() * 95).div_ceil(100).saturating_sub(1));
    println!(
        "{}",
        serde_json::json!({
            "scenario": scenario, "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "input_sha256": digest, "concurrency": 1, "warmups": 1, "samples": SAMPLES,
            "succeeded": elapsed.len(), "failed": SAMPLES - elapsed.len(),
            "p95_ms": p95, "process_peak_rss_bytes": peak_rss_bytes(),
            "output_bytes": output_bytes, "zip_entries": parts,
        })
    );
    assert_eq!(elapsed.len(), SAMPLES);
}

#[test]
#[ignore = "opt-in sparse workbook and bitmap export benchmark"]
fn sparse_xlsx() {
    let mut book = Workbook::new("Sparse worksheet".into());
    book.id = Uuid::from_u128(1);
    book.metadata.created_at = chrono::DateTime::UNIX_EPOCH;
    book.metadata.modified_at = chrono::DateTime::UNIX_EPOCH;
    let sheet = &mut book.sheets[0];
    sheet.id = Uuid::from_u128(2);
    for index in 0..10_000 {
        sheet.set_cell(
            index * 100,
            index % 100,
            CellValue::Number(f64::from(index)),
        );
    }
    sheet.set_cell(1_048_575, 16_383, CellValue::Text("edge".into()));
    sheet.images.push(SheetImage {
        id: Uuid::from_u128(3),
        name: "Photo".into(),
        data_url: image_url(),
        anchor_start: CellRef::new(8, 3),
        rotation: 0.,
        crop: [0.; 4],
        drawing: SheetDrawingPosition {
            offset_x: 0.,
            offset_y: 0.,
            width: 768.,
            height: 512.,
        },
    });
    measure("sparse_xlsx", &book, xlsx::workbook_to_xlsx);
}

#[test]
#[ignore = "opt-in presentation and bitmap export benchmark"]
fn media_pptx() {
    let mut deck = Presentation::new("Media slides".into());
    deck.id = Uuid::from_u128(1);
    deck.metadata.created_at = chrono::DateTime::UNIX_EPOCH;
    deck.metadata.modified_at = chrono::DateTime::UNIX_EPOCH;
    deck.slides.clear();
    let image = image_url();
    for i in 1..=4 {
        let slide = deck.add_slide(SlideLayout::Blank);
        slide.id = Uuid::from_u128(2 * i);
        slide.add_image(10., 10., 768., 512., &image);
        let SlideElement::Image(picture) = &mut slide.elements[0] else {
            unreachable!()
        };
        picture.id = Uuid::from_u128(2 * i + 1);
    }
    measure("media_pptx", &deck, pptx::presentation_to_pptx);
}
