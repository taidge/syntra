use super::{DrawingColor, SlideColor};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

impl Background {
    pub fn inherited(&self) -> bool {
        matches!(self, Self::Inherit)
    }
}

/// Slide background.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub enum Background {
    /// No local fill. Resolve from layout, then master.
    #[default]
    Inherit,
    /// An explicit noFill suppresses lower layers.
    None,
    /// A solid colour (CSS hex or named).
    Solid(super::SlideColor),
    Gradient(GradientFill),
    Pattern(PatternFill),
    Image(ImageFill),
}

#[path = "slide_patterns.rs"]
mod patterns;
pub use patterns::PatternFill;

/// DrawingML offsets from each edge in thousandths of a percent.
/// Negative offsets extend the rectangle outside the slide.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelativeRect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum GradientPath {
    Circle,
    Rect,
    Shape,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum GradientGeometry {
    /// Clockwise, in 1/60000 degree.
    Linear { angle: u32, scaled: bool },
    Path {
        path: GradientPath,
        focus: Option<RelativeRect>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GradientStop {
    pub position: u32,
    pub color: super::SlideColor,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum TileFlip {
    #[default]
    None,
    X,
    Y,
    XY,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GradientFill {
    pub stops: Vec<GradientStop>,
    pub geometry: GradientGeometry,
    pub tile: Option<RelativeRect>,
    pub flip: TileFlip,
}

impl Background {
    pub fn image(url: String) -> Self {
        Self::Image(ImageFill {
            url,
            source: RelativeRect::default(),
            dpi: 0,
            alpha_modifiers: vec![],
            placement: ImagePlacement::Stretch(RelativeRect::default()),
        })
    }

    pub fn linear(start: &str, end: &str, degrees: i32) -> Self {
        Self::Gradient(GradientFill {
            stops: vec![
                GradientStop {
                    position: 0,
                    color: start.into(),
                },
                GradientStop {
                    position: 100000,
                    color: end.into(),
                },
            ],
            geometry: GradientGeometry::Linear {
                angle: degrees.rem_euclid(360) as u32 * 60000,
                scaled: true,
            },
            tile: None,
            flip: TileFlip::None,
        })
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Image(fill) => fill.validate(),
            Self::Gradient(fill) => fill.validate(),
            Self::Pattern(fill) => fill.validate(),
            _ => Ok(()),
        }
    }
}

impl RelativeRect {
    fn check_area(self) -> Result<(), String> {
        let [x, y, r, b] = self.bounds(100000., 100000.);
        if r - x < 1. || b - y < 1. {
            return Err("Empty slide background rectangle".into());
        }
        Ok(())
    }

    fn bounds(self, w: f64, h: f64) -> [f64; 4] {
        let x = |n: i32| w * f64::from(n) / 100000.;
        let y = |n: i32| h * f64::from(n) / 100000.;
        [x(self.l), y(self.t), w - x(self.r), h - y(self.b)]
    }
}

impl GradientFill {
    pub fn validate(&self) -> Result<(), String> {
        if !(2..=256).contains(&self.stops.len())
            || self
                .stops
                .iter()
                .any(|s| s.position > 100000 || !s.color.valid())
            || self.stops.windows(2).any(|s| s[0].position > s[1].position)
        {
            return Err("Invalid slide gradient stops".into());
        }
        if matches!(
            self.geometry,
            GradientGeometry::Linear {
                angle: 21600000..,
                ..
            }
        ) {
            return Err("Invalid slide gradient angle".into());
        }
        if let Some(tile) = self.tile {
            let [x, y, r, b] = tile.bounds(100000., 100000.);
            if r - x < 100. || b - y < 100. {
                return Err("Slide gradient tile too small".into());
            }
        }
        Ok(())
    }

    fn paint(&self, id: &str, w: f64, h: f64) -> String {
        let mut stops = String::new();
        for stop in &self.stops {
            let c = stop.color.literal().unwrap();
            write!(
                stops,
                r##"<stop offset="{}" stop-color="#{}" stop-opacity="{}"/>"##,
                f64::from(stop.position) / 100000.,
                c.hex(),
                f64::from(c.alpha) / 100000.
            )
            .unwrap();
        }
        let linear = |key: &str, x1: f64, y1: f64, x2: f64, y2: f64| {
            format!(
                r#"<defs><linearGradient id="{key}" gradientUnits="userSpaceOnUse" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}">{stops}</linearGradient></defs>"#
            )
        };
        let rect = format!(r#"<rect width="{w}" height="{h}" fill="url(#{id})"/>"#);
        match self.geometry {
            GradientGeometry::Linear { angle, scaled } => {
                let (mut dy, mut dx) = (f64::from(angle) / 60000.).to_radians().sin_cos();
                if scaled {
                    dx *= w;
                    dy *= h;
                }
                // Project the two extreme corners onto the gradient axis.
                let k = (dx.abs() * w + dy.abs() * h) / (2. * (dx * dx + dy * dy));
                linear(
                    id,
                    w / 2. - dx * k,
                    h / 2. - dy * k,
                    w / 2. + dx * k,
                    h / 2. + dy * k,
                ) + &rect
            }
            GradientGeometry::Path { path, focus } => {
                let [l, t, r, b] =
                    focus
                        .map(|f| f.bounds(w, h))
                        .unwrap_or([w / 2., h / 2., w / 2., h / 2.]);
                if path == GradientPath::Circle {
                    let (cx, cy) = ((l + r) / 2., (t + b) / 2.);
                    let radius = cx
                        .abs()
                        .max((w - cx).abs())
                        .hypot(cy.abs().max((h - cy).abs()));
                    let inner = ((r - l).min(b - t) / 2.).clamp(0., radius);
                    return format!(
                        r#"<defs><radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="{cx}" cy="{cy}" r="{radius}" fr="{inner}">{stops}</radialGradient></defs>{rect}"#
                    );
                }
                // A slide's shape is rectangular. Each side interpolates perpendicular
                // to its edge, between the focus rectangle and the outer rectangle.
                let mut svg = String::from(r#"<g shape-rendering="crispEdges">"#);
                let corners = [(0., 0., l, t), (w, 0., r, t), (w, h, r, b), (0., h, l, b)];
                for i in 0..4 {
                    let (x, y, u, v) = corners[i];
                    let (a, b, c, d) = corners[(i + 1) % 4];
                    let key = format!("{id}-{i}");
                    svg.push_str(&linear(
                        &key,
                        u,
                        v,
                        if i % 2 == 0 { u } else { x },
                        if i % 2 == 0 { y } else { v },
                    ));
                    write!(
                        svg,
                        r#"<path d="M{x} {y} L{a} {b} {c} {d} {u} {v}Z" fill="url(#{key})"/>"#
                    )
                    .unwrap();
                }
                if r > l && b > t {
                    let c = self.stops[0].color.literal().unwrap();
                    write!(svg,r##"<rect x="{l}" y="{t}" width="{}" height="{}" fill="#{}" fill-opacity="{}"/>"##,r-l,b-t,c.hex(),f64::from(c.alpha)/100000.).unwrap();
                }
                svg + "</g>"
            }
        }
    }
}

/// Borrow the embedded data URL directly from JSON when rendering.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageFill<Url = String> {
    pub url: Url,
    pub source: RelativeRect,
    pub dpi: u32,
    pub placement: ImagePlacement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alpha_modifiers: Vec<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ImagePlacement {
    Stretch(RelativeRect),
    Tile(ImageTile),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum TileAxis {
    Start,
    Center,
    End,
}

impl TileAxis {
    fn align(self, space: f64) -> f64 {
        match self {
            Self::Start => 0.,
            Self::Center => space / 2.,
            Self::End => space,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageTile {
    /// Dimensions of the stored bitmap in pixels.
    pub pixels: [u32; 2],
    pub anchor: [TileAxis; 2],
    /// Unscaled DrawingML translations in EMUs.
    pub offset: [i64; 2],
    /// Thousandths of one percent of the cropped source dimensions.
    pub scale: [u32; 2],
    pub flip: TileFlip,
}

impl<Url> ImageFill<Url> {
    pub fn validate(&self) -> Result<(), String> {
        super::check_alpha_steps(&self.alpha_modifiers)?;
        self.source.check_area()?;
        match self.placement {
            ImagePlacement::Stretch(rect) => rect.check_area(),
            ImagePlacement::Tile(tile) => {
                if self.dpi == 0
                    || tile.pixels.iter().any(|n| !(1..=16384).contains(n))
                    || tile
                        .scale
                        .iter()
                        .any(|n| !(1..=i32::MAX as u32).contains(n))
                    || tile
                        .offset
                        .iter()
                        .any(|n| !(-27273042329600..=27273042316900).contains(n))
                {
                    return Err("Invalid background image tile".into());
                }
                let [w, h] = self.tile_size(tile);
                if [w, h].iter().any(|n| !(0.01..=1_000_000.).contains(n)) {
                    return Err("Background image tile exceeds the rendering budget".into());
                }
                Ok(())
            }
        }
    }
    fn tile_size(&self, tile: ImageTile) -> [f64; 2] {
        let [l, t, r, b] = self
            .source
            .bounds(tile.pixels[0].into(), tile.pixels[1].into());
        let unit = 96. / (f64::from(self.dpi) * 100000.);
        [
            (r - l) * f64::from(tile.scale[0]) * unit,
            (b - t) * f64::from(tile.scale[1]) * unit,
        ]
    }
    fn paint(&self, id: &str, page: [f64; 2], href: &str, alpha: (String, String)) -> String {
        let [width, height] = page;
        let [l, t, r, b] = self.source.bounds(100000., 100000.);
        let (defs, style) = alpha;
        // An SVG viewport clips the source before stretching or reflecting the cell.
        let image = |x: f64, y: f64, w: f64, h: f64| {
            format!(
                r#"<svg x="{x}" y="{y}" width="{w}" height="{h}" viewBox="{l} {t} {} {}" overflow="hidden" preserveAspectRatio="none"><image width="100000" height="100000" href="{href}" preserveAspectRatio="none" style="{style}"/></svg>"#,
                r - l,
                b - t
            )
        };
        let paint = match self.placement {
            ImagePlacement::Stretch(rect) => {
                let [x, y, right, bottom] = rect.bounds(width, height);
                image(x, y, right - x, bottom - y)
            }
            ImagePlacement::Tile(tile) => {
                let [w, h] = self.tile_size(tile);
                let x = tile.anchor[0].align(width - w) + tile.offset[0] as f64 / 9525.;
                let y = tile.anchor[1].align(height - h) + tile.offset[1] as f64 / 9525.;
                pattern_svg(id, page, [x, y, w, h], tile.flip, image(0., 0., w, h))
            }
        };
        defs + &paint
    }
}

/// Shared by the editing canvas, presenter and PDF. Only emit validated numeric
/// coordinates and canonical RGB components, including for untyped JSON input.
pub fn slide_fill_svg(
    background: &serde_json::Value,
    width: f64,
    height: f64,
    index: usize,
    image: impl FnOnce(&str) -> Result<String, String>,
) -> Result<String, String> {
    let id = format!("slide-bg-{index}");
    if let Some(value) = background.get("Image") {
        let fill = ImageFill::<&str>::deserialize(value).map_err(|e| e.to_string())?;
        fill.validate()?;
        return Ok(fill.paint(
            &id,
            [width, height],
            &image(fill.url)?,
            super::image_alpha_style(value, &id),
        ));
    }
    if let Some(value) = background.get("Pattern") {
        return PatternFill::deserialize(value)
            .map_err(|e| e.to_string())?
            .paint(&id, [width, height]);
    }
    let Some(value) = background.get("Gradient") else {
        return Ok(String::new());
    };
    let fill = GradientFill::deserialize(value).map_err(|e| e.to_string())?;
    fill.validate()?;
    if fill.stops.iter().any(|s| s.color.literal().is_none()) {
        return Err("Unresolved slide gradient color".into());
    }
    let [x, y, r, b] = fill.tile.unwrap_or_default().bounds(width, height);
    let (w, h) = (r - x, b - y);
    let paint = fill.paint(&id, w, h);
    if x <= 0. && y <= 0. && r >= width && b >= height {
        return Ok(format!(r#"<g transform="translate({x} {y})">{paint}</g>"#));
    }
    Ok(pattern_svg(
        &id,
        [width, height],
        [x, y, w, h],
        fill.flip,
        paint,
    ))
}

fn pattern_svg(
    id: &str,
    [width, height]: [f64; 2],
    [x, y, w, h]: [f64; 4],
    flip: TileFlip,
    paint: String,
) -> String {
    let fx = matches!(flip, TileFlip::X | TileFlip::XY);
    let fy = matches!(flip, TileFlip::Y | TileFlip::XY);
    let tw = if fx { 2. * w } else { w };
    let th = if fy { 2. * h } else { h };
    let mut tiles = format!(r#"<g id="{id}-cell">{paint}</g>"#);
    for (show, u, v, sx, sy) in [
        (fx, tw, 0., -1, 1),
        (fy, 0., th, 1, -1),
        (fx && fy, tw, th, -1, -1),
    ] {
        if show {
            write!(
                tiles,
                r##"<use href="#{id}-cell" transform="translate({u} {v}) scale({sx} {sy})"/>"##
            )
            .unwrap();
        }
    }
    format!(
        r#"<defs><pattern id="{id}-pattern" patternUnits="userSpaceOnUse" x="{x}" y="{y}" width="{tw}" height="{th}">{tiles}</pattern></defs><rect width="{width}" height="{height}" fill="url(#{id}-pattern)"/>"#
    )
}
