//! Small worker ABI. Only raster bytes and page geometry cross this boundary.
use crate::{
    hayro::hayro_interpret::TransformExt,
    hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfData},
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Reader {
    pdf: Pdf,
    signed: bool,
}

#[wasm_bindgen]
impl Reader {
    #[wasm_bindgen(constructor)]
    pub fn new(data: Vec<u8>, password: &str) -> Result<Reader, String> {
        if data.len() > 32 * 1024 * 1024 {
            return Err("PDF exceeds 32 MiB".into());
        }
        let signed = data.windows(10).any(|w| w == b"/ByteRange");
        let pdf = Pdf::new_with_password(PdfData::from(data), password).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => "password",
            _ => "Could not parse PDF",
        })?;
        if !(1..=500).contains(&pdf.pages().len()) {
            return Err("Expected 1 to 500 pages".into());
        }
        Ok(Self { pdf, signed })
    }
    pub fn count(&self) -> usize {
        self.pdf.pages().len()
    }
    pub fn signed(&self) -> bool {
        self.signed
    }
    pub fn info(&self, index: usize) -> Result<String, String> {
        let page = self.pdf.pages().get(index).ok_or("Invalid page")?;
        let (w, h) = page.render_dimensions();
        if !(w.is_finite() && h.is_finite() && w > 0. && h > 0.) {
            return Err("Invalid page dimensions".into());
        }
        serde_json::to_string(&(w, h, page.initial_transform(true).to_kurbo().as_coeffs()))
            .map_err(|e| e.to_string())
    }
    pub fn text(&self, index: usize) -> Result<String, String> {
        let page = self.pdf.pages().get(index).ok_or("Invalid page")?;
        serde_json::to_string(&crate::layout(page)).map_err(|e| e.to_string())
    }
    pub fn render(&self, index: usize, scale: f32) -> Result<Vec<u8>, String> {
        let page = self.pdf.pages().get(index).ok_or("Invalid page")?;
        let pixels = crate::raster(page, scale).map_err(|e| e.to_string())?;
        let mut out = Vec::with_capacity(4 + pixels.data_as_u8_slice().len());
        out.extend(pixels.width().to_le_bytes());
        out.extend(pixels.height().to_le_bytes());
        out.extend_from_slice(pixels.data_as_u8_slice());
        Ok(out)
    }
}
#[wasm_bindgen]
pub fn apply(data: &[u8], index: usize, command: &str, font: &[u8]) -> Result<Vec<u8>, String> {
    let change = serde_json::from_str(command).map_err(|e| e.to_string())?;
    crate::edit(data, index, change, font).map_err(|e| e.to_string())
}
