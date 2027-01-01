use hayro::{
    hayro_interpret::{
        font::{Glyph, GlyphRun},
        hayro_cmap::BfString,
        *,
    },
    hayro_syntax::page::Page,
    kurbo::{BezPath, Rect},
};
use serde::Serialize;

#[derive(Serialize, Default)]
pub struct Layout {
    pub runs: Vec<Run>,
    /// Raster parallelograms, in display points.
    pub images: Vec<[f64; 6]>,
    /// Avoid constructing an unbounded DOM for pathological streams.
    pub truncated: bool,
    #[serde(skip)]
    bytes: usize,
}
#[derive(Serialize)]
pub struct Run {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub angle: f64,
}

pub fn layout(page: &Page<'_>) -> Layout {
    let (w, h) = page.render_dimensions();
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0., 0., w.into(), h.into()),
        &cache,
        page.xref(),
        Default::default(),
    );
    let mut out = Layout::default();
    interpret_page(page, &mut ctx, &mut out);
    out
}

impl Device<'_> for Layout {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn draw_image(&mut self, image: Image<'_, '_>, props: ImageDrawProps<'_>) {
        if self.images.len() >= 16_384 {
            self.truncated = true;
            return;
        }
        if image.width() >= 16 && image.height() >= 8 {
            let [a, b, c, d, x, y] = props.transform.as_coeffs();
            // ImageDrawProps maps source pixels, not a unit square.
            let (w, h) = (f64::from(image.width()), f64::from(image.height()));
            self.images
                .push([x, y, x + a * w, y + b * w, x + c * h, y + d * h]);
        }
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        for g in run.glyphs() {
            if self.runs.len() >= 16_384 || self.bytes >= 4 * 1024 * 1024 {
                self.truncated = true;
                return;
            }
            let text = match g.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            self.bytes += text.len();
            let [a, b, c, d, x, y] = (props.transform * g.transform()).as_coeffs();
            // Hayro normalizes glyph outlines to 1000 units per em. Use advances even
            // for missing outlines, e.g. non-embedded CID fonts and whitespace.
            let height = c.hypot(d) * 1000.;
            let advance = match &**g {
                Glyph::Outline(v) => v.advance_width(),
                Glyph::Type3(v) => v.advance_width(),
            };
            let width = (advance.unwrap_or(1000.) as f64 * a.hypot(b)).max(height * 0.1);
            let angle = b.atan2(a);
            if !(height > 0. && [width, height, angle, x, y].iter().all(|v| v.is_finite())) {
                continue;
            }
            if let Some(prev) = self.runs.last_mut() {
                let (sin, cos) = angle.sin_cos();
                let (dx, dy) = (x - prev.x, y - prev.y);
                let along = dx * cos + dy * sin;
                let gap = along - prev.width;
                if (prev.angle - angle).abs() < 0.001
                    && (prev.height - height).abs() < height * 0.05
                    && (dy * cos - dx * sin).abs() < 0.1 * height
                    && along > 0.
                    && gap.abs() < height * 0.85
                {
                    if gap > height * 0.22
                        && prev.text.ends_with(|c: char| c.is_ascii_alphanumeric())
                        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
                    {
                        prev.text.push(' ');
                    }
                    prev.text.push_str(&text);
                    prev.width = along + width;
                    continue;
                }
            }
            self.runs.push(Run {
                text,
                x,
                y,
                width,
                height,
                angle,
            });
        }
    }
}
