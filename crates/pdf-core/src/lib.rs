//! Host-independent PDF rendering and positioned text. Hosts own I/O and history.
use anyhow::{Result, ensure};
pub use hayro;
use hayro::{PixmapSettings, RenderCache, hayro_syntax::page::Page, vello_cpu::Pixmap};
mod text;
pub use text::{Layout, Run, layout};
mod edit;
pub use edit::{Edit, edit};
#[cfg(target_arch = "wasm32")]
mod web;

pub fn raster<'a>(page: &'a Page<'a>, scale: f32) -> Result<Pixmap> {
    let (w, h) = page.render_dimensions();
    let (x, y) = ((w * scale).ceil(), (h * scale).ceil());
    ensure!(
        scale > 0. && x >= 1. && y >= 1. && x <= 16384. && y <= 16384. && x * y <= 16_100_000.,
        "Invalid PDF page dimensions"
    );
    Ok(hayro::render(
        page,
        &RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    ))
}

pub fn preview<'a>(page: &'a Page<'a>) -> Result<Pixmap> {
    let (w, h) = page.render_dimensions();
    raster(
        page,
        2.5_f32
            .min(4096. / w.max(h))
            .min((5_000_000. / (w * h)).sqrt()),
    )
}
