use syntra_pdf_core::{
    Edit, edit,
    hayro::hayro_syntax::{Pdf, PdfData},
    layout, preview, raster,
};

const MIXED: &[u8] = include_bytes!("../../export/tests/fixtures/layered-chinese.pdf");

#[test]
fn mixed_page_has_visible_pixels_text_and_scaled_image_geometry() {
    let pdf = Pdf::new(PdfData::from(MIXED.to_vec())).unwrap();
    let page = &pdf.pages()[0];
    let info = layout(page);
    assert!(
        info.runs
            .iter()
            .any(|r| r.text.contains("Invoice") && r.height > 0. && r.width > 0.)
    );
    assert!(
        info.images
            .iter()
            .any(|[x, y, u, v, _, _]| (x - u).hypot(y - v) > 10.)
    );
    let pixels = preview(page).unwrap();
    assert!(pixels.data_as_u8_slice().iter().any(|v| *v < 128));
    assert!(raster(page, f32::INFINITY).is_err());
    assert!(raster(page, 0.).is_err());
}

#[test]
fn edits_reopen_in_hayro_and_leave_the_source_intact() {
    let rotate = edit(MIXED, 0, Edit::Rotate { degrees: 90 }, &[]).unwrap();
    let moved = edit(&rotate, 0, Edit::Move { to: 1 }, &[]).unwrap();
    let one = edit(&moved, 0, Edit::Delete, &[]).unwrap();
    assert!(edit(&one, 0, Edit::Delete, &[]).is_err());
    assert!(edit(&one, 0, Edit::Move { to: 2 }, &[]).is_err());
    let before = Pdf::new(PdfData::from(MIXED.to_vec())).unwrap();
    let after = Pdf::new(PdfData::from(one)).unwrap();
    assert_eq!(before.pages().len(), 2);
    assert_eq!(after.pages().len(), 1);
    let (w, h) = before.pages()[0].render_dimensions();
    assert_eq!(after.pages()[0].render_dimensions(), (h, w));
    assert!(
        layout(&after.pages()[0])
            .runs
            .iter()
            .any(|r| r.text.contains("Invoice"))
    );
}

#[test]
fn passwords_only_unlock_reading() {
    let input = include_bytes!("../../export/tests/fixtures/password-reader.pdf");
    assert!(Pdf::new(PdfData::from(input.to_vec())).is_err());
    let pdf = Pdf::new_with_password(PdfData::from(input.to_vec()), "reader123").unwrap();
    assert!(!layout(&pdf.pages()[0]).runs.is_empty());
    assert!(edit(input, 0, Edit::Rotate { degrees: 90 }, &[]).is_err());
}
