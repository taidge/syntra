//! Import real DrawingML objects from relationship-addressed presentation parts.
use super::table_export::Merge;
use crate::ooxml_import::{self as xml, Archive, Node, Relationship, warn};
use crate::ooxml_units::{coordinate, coordinate32, percent_units, percentage};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{GenericImageView, ImageFormat, ImageReader, imageops::FilterType};
use std::collections::BTreeMap;
use std::io::Cursor;
use syntra_doc_engine::slides::*;
use uuid::Uuid;
const EMU: f64 = 9525.0;
#[path = "chart_workbook.rs"]
mod chart_workbook;
#[cfg(test)]
#[path = "pptx_media_tests.rs"]
mod media_tests;
#[path = "pptx_svg.rs"]
mod svg;
#[derive(Clone, Default)]
struct Theme {
    mapping: ColorMap,
    placeholder: Option<SlideColor>,
    colors: BTreeMap<String, String>,
    major: String,
    minor: String,
    fills: Vec<Node>,
    background_fills: Vec<Node>,
}
fn theme(root: Option<&Node>) -> Theme {
    let mut result = Theme {
        major: "Arial".into(),
        minor: "Arial".into(),
        ..Default::default()
    };
    if let Some(root) = root {
        result.fills = root
            .desc("fillStyleLst")
            .map(|n| n.children.clone())
            .unwrap_or_default();
        result.background_fills = root
            .desc("bgFillStyleLst")
            .map(|n| n.children.clone())
            .unwrap_or_default();
        if let Some(scheme) = root.desc("clrScheme") {
            for entry in &scheme.children {
                if let Some(value) = entry.children.first().and_then(|c| color(c, &result)) {
                    result.colors.insert(entry.name.clone(), value);
                }
            }
        }
        result.major = root
            .desc("majorFont")
            .and_then(|n| n.child("latin"))
            .and_then(|n| n.attr("typeface"))
            .unwrap_or("Arial")
            .into();
        result.minor = root
            .desc("minorFont")
            .and_then(|n| n.child("latin"))
            .and_then(|n| n.attr("typeface"))
            .unwrap_or("Arial")
            .into();
    }
    result
}

fn master_map(master: &Node) -> Result<ColorMap, String> {
    master
        .child("clrMap")
        .map(|n| ColorMap::try_from(n.attrs.clone()))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn read_override(root: &Node) -> Result<ColorOverride, String> {
    let Some(n) = root.child("clrMapOvr") else {
        return Ok(ColorOverride::Inherit);
    };
    match n.children.as_slice() {
        [v] if v.name == "masterClrMapping" => Ok(ColorOverride::Master),
        [v] if v.name == "overrideClrMapping" => {
            Ok(ColorOverride::Override(v.attrs.clone().try_into()?))
        }
        _ => Err("Invalid color map override".into()),
    }
}

/// Resolve bgRef through the theme style matrix before reading its fill.
/// The reference colour substitutes phClr inside the selected style.
fn theme_background(background: &Node, theme: &Theme) -> Option<(Node, Theme)> {
    let reference = background.child("bgRef")?;
    let index = reference.num("idx")? as usize;
    if matches!(index, 0 | 1000) {
        return Some((
            Node {
                name: "bgPr".into(),
                children: vec![Node {
                    name: "noFill".into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            theme.clone(),
        ));
    }
    let fill = match index {
        1..=999 => theme.fills.get(index - 1),
        1001.. => theme.background_fills.get(index - 1001),
        _ => None,
    };
    let mut theme = theme.clone();
    if let Some(value) = reference.children.iter().find_map(|n| color(n, &theme)) {
        theme.placeholder = reference.children.iter().find_map(|n| scheme(n, &theme));
        theme.colors.insert("phClr".into(), value);
    }
    let fill = fill.cloned().or_else(|| {
        theme.colors.get("phClr").map(|_| Node {
            name: "solidFill".into(),
            children: vec![Node {
                name: "schemeClr".into(),
                attrs: [("val".into(), "phClr".into())].into(),
                ..Default::default()
            }],
            ..Default::default()
        })
    })?;
    Some((
        Node {
            name: "bgPr".into(),
            children: vec![fill],
            ..Default::default()
        },
        theme,
    ))
}
fn picture_alpha(
    blip: Option<&Node>,
    id: &impl std::fmt::Display,
    warnings: &mut Vec<String>,
) -> Vec<u32> {
    let mut steps = Vec::new();
    for effect in blip.into_iter().flat_map(|n| &n.children) {
        if effect.name == "alphaModFix" {
            let Some(value) =
                percent_units(effect.attr("amt").unwrap_or("100000")).filter(|v| *v >= 0)
            else {
                warn(
                    warnings,
                    format!("Image {id}: invalid alpha multiplier omitted."),
                );
                continue;
            };
            if steps.len() == MAX_IMAGE_ALPHA_STEPS {
                warn(
                    warnings,
                    format!(
                        "Image {id}: alpha modifier limit exceeded; further modifiers are preserved only in the original."
                    ),
                );
                break;
            }
            steps.push(value as u32);
        } else if effect.name.starts_with("alpha") {
            warn(
                warnings,
                format!(
                    "Image {id}: {} is preserved only in the original.",
                    effect.name
                ),
            );
        }
    }
    steps
}

fn transforms(node: &Node) -> impl Iterator<Item = ColorTransform> + '_ {
    node.children
        .iter()
        .filter_map(|op| {
            let value = percent_units(op.attr("val")?)?;
            use ColorTransform::*;
            Some(match op.name.as_str() {
                "lumMod" => LumMod(value),
                "lumOff" => LumOff(value),
                "tint" => Tint(value),
                "shade" => Shade(value),
                "alpha" => Alpha(value),
                "alphaMod" => AlphaMod(value),
                "alphaOff" => AlphaOff(value),
                _ => return None,
            })
        })
        .filter(|t| t.valid())
}

fn scheme(node: &Node, theme: &Theme) -> Option<SlideColor> {
    if node.name != "schemeClr" {
        return None;
    }
    let name = node.attr("val")?;
    let (scheme, mut steps) = if name == "phClr" {
        match theme.placeholder.clone()? {
            SlideColor::Plain(value) => (value, vec![]),
            SlideColor::Adjusted { scheme, transforms } => (scheme, transforms),
        }
    } else if is_scheme_color(name) {
        (name.to_owned(), vec![])
    } else {
        return None;
    };
    steps.extend(transforms(node).take(65));
    match steps.len() {
        0 => Some(scheme.into()),
        1..=64 => Some(SlideColor::Adjusted {
            scheme,
            transforms: steps,
        }),
        _ => None,
    }
}

fn paint(node: &Node, theme: &Theme) -> Option<SlideColor> {
    if node.name == "solidFill" {
        return node.children.iter().find_map(|c| paint(c, theme));
    }
    scheme(node, theme).or_else(|| color(node, theme).map(Into::into))
}

fn paint_fill(node: &Node, theme: &Theme) -> Option<SlideColor> {
    paint(node.child("solidFill")?, theme)
}

fn color(node: &Node, theme: &Theme) -> Option<String> {
    let value = match node.name.as_str() {
        "srgbClr" => format!("#{}", node.attr("val")?),
        "sysClr" => format!("#{}", node.attr("lastClr")?),
        "schemeClr" => theme
            .colors
            .get(theme.mapping.target(node.attr("val")?))?
            .clone(),
        _ => return None,
    };
    let input = DrawingColor::from_css(&value)?;
    Some(input.transform(&transforms(node).collect::<Vec<_>>()).css())
}

fn border(properties: &Node, theme: &Theme) -> Option<SlideBorder> {
    let line = properties.child("ln")?;
    if line.child("noFill").is_some() {
        return None;
    }
    Some(SlideBorder {
        color: paint_fill(line, theme).unwrap_or_else(|| "#000000".into()),
        width: (line.num("w").unwrap_or(9525.0) / EMU) as f32,
    })
}
impl Merge {
    fn read(cell: &Node) -> Option<Self> {
        let span = |name| {
            cell.attr(name)
                .unwrap_or("1")
                .parse::<usize>()
                .ok()
                .filter(|&n| (1..=MAX_TABLE_AXIS).contains(&n))
        };
        let flag = |name| match cell.attr(name) {
            Some("true" | "1" | "on") => Some(true),
            None | Some("false" | "0" | "off") => Some(false),
            _ => None,
        };
        Some(Self {
            rows: span("rowSpan")?,
            columns: span("gridSpan")?,
            horizontal: flag("hMerge")?,
            vertical: flag("vMerge")?,
        })
    }
}

fn verify_table_merges(table: &Node, model: &SlideTable) -> Result<(), String> {
    let owners = model.grid_owners()?;
    let columns = model.column_widths.len();
    for (r, row) in table.children.iter().filter(|n| n.name == "tr").enumerate() {
        let mut cells = row.children.iter().filter(|n| n.name == "tc");
        for c in 0..columns {
            let actual = cells.next().and_then(Merge::read);
            let expected = owners[r * columns + c].map(|owner| Merge::at(owner, r, c));
            if expected.is_none() || actual != expected {
                return Err(format!(
                    "DrawingML table {} has an inconsistent merge at row {}, column {}; the entire table is omitted from editing.",
                    model.id,
                    r + 1,
                    c + 1
                ));
            }
        }
    }
    Ok(())
}

#[path = "pptx_master_import.rs"]
mod templates;
type Bounds = SlotGeometry;
fn properties(node: &Node) -> Option<&Node> {
    node.child("spPr").or_else(|| node.child("grpSpPr"))
}
fn transform(node: &Node) -> Option<&Node> {
    properties(node)
        .and_then(|p| p.child("xfrm"))
        .or_else(|| node.child("xfrm"))
}
fn bounds(node: &Node, inheritance: Inheritance, warnings: &mut Vec<String>) -> Bounds {
    let transform = inheritance.layers(node).find_map(transform);
    let off = transform.and_then(|n| n.child("off"));
    let ext = transform.and_then(|n| n.child("ext"));
    if transform.is_none() {
        warn(
            warnings,
            "An object has no transform or inherited placeholder bounds; default bounds were used. Download the original for exact layout.",
        );
    }
    let x = off
        .and_then(|n| coordinate(n.attr("x")?))
        .unwrap_or(476250.0)
        / EMU;
    let y = off
        .and_then(|n| coordinate(n.attr("y")?))
        .unwrap_or(476250.0)
        / EMU;
    let width = ext.and_then(|n| n.num("cx")).unwrap_or(5715000.0) / EMU;
    let height = ext.and_then(|n| n.num("cy")).unwrap_or(952500.0) / EMU;
    let rotation = transform.and_then(|n| n.num("rot")).unwrap_or(0.0) / 60000.0;
    let bounded = |n: f64, min: f64, max: f64| {
        if n.is_finite() {
            n.clamp(min, max) as f32
        } else {
            0.0
        }
    };
    if [x, y, width, height, rotation]
        .iter()
        .any(|n| !n.is_finite() || n.abs() > 10_000_000.0)
    {
        warn(
            warnings,
            "Extreme or invalid slide geometry was bounded; the original retains exact geometry.",
        );
    }
    Bounds {
        flip: transform.map(flip).unwrap_or_default(),
        x: bounded(x, -10_000_000., 10_000_000.),
        y: bounded(y, -10_000_000., 10_000_000.),
        width: bounded(width, 0., 10_000_000.),
        height: bounded(height, 0., 10_000_000.),
        rotation: bounded(rotation % 360., -360., 360.),
    }
}
fn flip(t: &Node) -> Flip {
    Flip {
        horizontal: t.flag("flipH") == Some(true),
        vertical: t.flag("flipV") == Some(true),
    }
}

fn group_transform(t: &Node) -> GroupTransform {
    let get = |child: &str, key: &str| {
        let n = t.child(child)?;
        let value = match child {
            "off" | "chOff" => coordinate(n.attr(key)?)?,
            _ => n.num(key)?,
        };
        Some(value / EMU)
    };
    let frame = SlideRect {
        x: get("off", "x").unwrap_or(0.),
        y: get("off", "y").unwrap_or(0.),
        width: get("ext", "cx").unwrap_or(0.),
        height: get("ext", "cy").unwrap_or(0.),
    };
    GroupTransform {
        frame,
        child: SlideRect {
            x: get("chOff", "x").unwrap_or(0.),
            y: get("chOff", "y").unwrap_or(0.),
            width: get("chExt", "cx").unwrap_or(frame.width),
            height: get("chExt", "cy").unwrap_or(frame.height),
        },
        rotation: (t.num("rot").unwrap_or(0.) / 60000.) % 360.,
        flip: flip(t),
    }
}
#[derive(Default)]
struct Placeholders<'a> {
    layout: BTreeMap<u32, &'a Node>,
    master: BTreeMap<&'a str, &'a Node>,
}

#[derive(Clone, Copy, Default)]
struct Inheritance<'a> {
    layout: Option<&'a Node>,
    master: Option<&'a Node>,
}

impl<'a> Inheritance<'a> {
    fn layers(self, node: &'a Node) -> impl DoubleEndedIterator<Item = &'a Node> {
        [Some(node), self.layout, self.master].into_iter().flatten()
    }
}

fn marker(node: &Node) -> Option<&Node> {
    node.children
        .iter()
        .find_map(|nv| nv.child("nvPr")?.child("ph"))
}

impl<'a> Placeholders<'a> {
    fn new(layout: Option<&'a Node>, master: Option<&'a Node>) -> Self {
        let mut result = Self::default();
        for (is_layout, root) in [(true, layout), (false, master)] {
            if let Some(tree) = root
                .and_then(|n| n.child("cSld"))
                .and_then(|n| n.child("spTree"))
            {
                for shape in &tree.children {
                    let Some(ph) = marker(shape) else { continue };
                    if is_layout {
                        if let Ok(idx) = ph.attr("idx").unwrap_or("0").parse() {
                            result.layout.entry(idx).or_insert(shape);
                        }
                    } else {
                        result
                            .master
                            .entry(ph.attr("type").unwrap_or("obj"))
                            .or_insert(shape);
                    }
                }
            }
        }
        result
    }

    fn resolve(&self, node: &Node) -> Inheritance<'a> {
        let Some(ph) = marker(node) else {
            return Inheritance::default();
        };
        let layout = ph
            .attr("idx")
            .unwrap_or("0")
            .parse::<u32>()
            .ok()
            .filter(|i| *i != u32::MAX)
            .and_then(|i| self.layout.get(&i).copied());
        let kind = layout
            .and_then(marker)
            .and_then(|n| n.attr("type"))
            .or_else(|| ph.attr("type"))
            .unwrap_or("obj");
        let base = master_slot_kind(kind);
        Inheritance {
            layout,
            master: self.master.get(base).copied(),
        }
    }
}

impl Theme {
    fn presentation(&self) -> PresentationTheme {
        let mut style = PresentationTheme {
            heading_font: self.major.clone(),
            body_font: self.minor.clone(),
            ..Default::default()
        };
        let [a, b, c, d, e, f] = &mut style.accent_colors;
        let slots = [
            &mut style.secondary_color,
            &mut style.light1,
            &mut style.primary_color,
            &mut style.light2,
            a,
            b,
            c,
            d,
            e,
            f,
            &mut style.hyperlink,
            &mut style.followed_hyperlink,
        ];
        for (slot, name) in slots.into_iter().zip(THEME_SLOTS) {
            if let Some(value) = self.colors.get(name) {
                slot.clone_from(value);
            }
        }
        style
    }
}

fn run_properties(n: &Node, theme: &Theme) -> TextStyle {
    TextStyle {
        bold: n.flag("b"),
        italic: n.flag("i"),
        underline: n.attr("u").map(|u| u != "none"),
        strikethrough: n.attr("strike").map(|v| v != "noStrike"),
        font_size: n.num("sz").map(|s| (s / 100.).clamp(1., 10000.) as f32),
        font_family: n
            .child("latin")
            .and_then(|v| v.attr("typeface"))
            .map(str::to_owned),
        color: paint_fill(n, theme),
        ..Default::default()
    }
}

fn paragraph_properties(n: &Node, theme: &Theme) -> TextStyle {
    let points = |name: &str| {
        n.child(name)?
            .child("spcPts")?
            .num("val")
            .map(|v| (v / 100.) as f32)
    };
    TextStyle {
        rtl: n.flag("rtl"),
        alignment: n.attr("algn").map(|v| {
            match v {
                "ctr" => "center",
                "r" => "right",
                "just" | "dist" | "thaiDist" => "justify",
                _ => "left",
            }
            .to_owned()
        }),
        line_height: n
            .child("lnSpc")
            .and_then(|n| percentage(n.child("spcPct")?.attr("val")?))
            .map(|v| v as f32),
        line_height_points: points("lnSpc"),
        space_before_points: points("spcBef"),
        space_after_points: points("spcAft"),
        ..n.child("defRPr")
            .map(|r| run_properties(r, theme))
            .unwrap_or_default()
    }
}

fn text_levels(list: Option<&Node>, theme: &Theme) -> TextLevels {
    list.into_iter()
        .flat_map(|n| &n.children)
        .filter_map(|n| {
            let key = match n.name.as_str() {
                "defPPr" => 0,
                name => name
                    .strip_prefix("lvl")?
                    .strip_suffix("pPr")?
                    .parse::<u8>()
                    .ok()
                    .filter(|i| (1..=9).contains(i))?,
            };
            Some((key, paragraph_properties(n, theme)))
        })
        .collect()
}

fn runs(
    node: &Node,
    inherited: Option<(TextCascade<'_>, Option<&Placeholder>)>,
    levels: &TextLevels,
    theme: &Theme,
    palette: &PresentationTheme,
    rels: &BTreeMap<String, Relationship>,
    warnings: &mut Vec<String>,
) -> Vec<SlideTextRun> {
    let Some(body) = node.child("txBody").or_else(|| node.child("txPr")) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    if body
        .descendants("hlinkClick")
        .iter()
        .filter_map(|n| n.attr("r:id"))
        .filter_map(|id| rels.get(id))
        .any(|r| !r.external || !xml::safe_url(&r.target))
    {
        warn(
            warnings,
            "An unsafe or internal-action hyperlink was omitted; the original retains its action metadata.",
        );
    }
    let paragraphs = body.children.iter().filter(|n| n.name == "p");
    let multiple = paragraphs.clone().nth(1).is_some();
    for (pi, paragraph) in paragraphs.enumerate() {
        let local = paragraph.child("pPr");
        let level = local
            .and_then(|p| p.attr("lvl"))
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(0)
            .min(8);
        let paragraph_style = local
            .map(|p| paragraph_properties(p, theme))
            .filter(|p| *p != TextStyle::default())
            .map(Box::new);
        let origin = RunSource {
            level,
            paragraph: paragraph_style,
            direct: None,
        };
        let mut default = SlideTextRun::plain("");
        let (cascade, slot) =
            inherited.unwrap_or_else(|| (TextCascade::local(palette, theme.mapping), None));
        let style = cascade.resolved(slot, levels, &origin);
        if inherited.is_some() {
            default.source = Some(Box::new(origin));
        }
        style.project(&mut default, palette, theme.mapping, pi as u32);
        if pi > 0 {
            let mut run = default.clone();
            run.text = "\n".into();
            run.paragraph_break = true;
            result.push(run);
        }
        let start = result.len();
        if let Some(bullet) = local
            .and_then(|p| p.child("buChar"))
            .and_then(|n| n.attr("char"))
        {
            let mut run = default.clone();
            run.text = format!("{bullet} ");
            result.push(run);
        }
        for child in &paragraph.children {
            match child.name.as_str() {
                "r" | "fld" => {
                    let mut run = default.clone();
                    if let Some(props) = child.child("rPr") {
                        let direct = run_properties(props, theme);
                        if direct != TextStyle::default() {
                            let mut effective = style.clone();
                            effective.overlay(&direct);
                            effective.project(&mut run, palette, theme.mapping, pi as u32);
                            if let Some(source) = run.source.as_mut() {
                                source.direct = Some(Box::new(direct));
                            }
                        }
                        run.link = props
                            .child("hlinkClick")
                            .and_then(|n| n.attr("r:id"))
                            .and_then(|id| rels.get(id))
                            .filter(|r| r.external && xml::safe_url(&r.target))
                            .map(|r| r.target.clone());
                    }
                    run.text = child.child("t").map(Node::all_text).unwrap_or_default();
                    result.push(run);
                }
                "br" => {
                    let mut run = default.clone();
                    run.text = "\n".into();
                    result.push(run);
                }
                _ => {}
            }
        }
        // Keep styled empty paragraphs, including the first or last one.
        // A plain empty paragraph on a rectangle does not turn it into text.
        if inherited.is_some() && start == result.len() && (local.is_some() || multiple) {
            result.push(default);
        }
    }
    result
}

fn text_layout(node: &Node, inheritance: Inheritance) -> SlideTextLayout {
    let attr = |name| {
        inheritance
            .layers(node)
            .find_map(|n| n.child("txBody")?.child("bodyPr")?.attr(name))
    };
    let inset = |name, default: f32| {
        attr(name)
            .and_then(coordinate32)
            .map(|n| (n / EMU) as f32)
            .unwrap_or(default)
    };
    SlideTextLayout {
        clip_horizontal: attr("horzOverflow") == Some("clip"),
        vertical_overflow: match attr("vertOverflow") {
            Some("clip") => VerticalOverflow::Clip,
            Some("ellipsis") => VerticalOverflow::Ellipsis,
            _ => VerticalOverflow::Overflow,
        },
        wrap: attr("wrap") != Some("none"),
        vertical_alignment: match attr("anchor") {
            Some("ctr") => "center",
            Some("b") => "bottom",
            _ => "top",
        }
        .into(),
        inset_left: inset("lIns", 9.6),
        inset_right: inset("rIns", 9.6),
        inset_top: inset("tIns", 4.8),
        inset_bottom: inset("bIns", 4.8),
    }
}
fn shape_type(name: &str) -> Option<ShapeType> {
    Some(match name {
        "rect" => ShapeType::Rectangle,
        "roundRect" => ShapeType::RoundedRectangle,
        "ellipse" => ShapeType::Ellipse,
        "triangle" | "rtTriangle" => ShapeType::Triangle,
        "rightArrow" | "leftArrow" | "upArrow" | "downArrow" => ShapeType::Arrow,
        "star5" | "star4" => ShapeType::Star,
        "diamond" => ShapeType::Diamond,
        "pentagon" => ShapeType::Pentagon,
        "hexagon" => ShapeType::Hexagon,
        "line" => ShapeType::Line,
        "arc" | "curvedConnector3" | "curvedConnector2" => ShapeType::CurvedLine,
        _ => return None,
    })
}
const MAX_SOURCE_MEDIA_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MAX_INLINE_MEDIA_BYTES: usize = 2 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 32 * 1024 * 1024;
const OPTIMIZE_IMAGE_BYTES: usize = 256 * 1024;

#[derive(Clone)]
struct ImportedMedia {
    url: String,
    bitmap: Option<BitmapSize>,
}

#[derive(Clone, Copy, Debug)]
struct BitmapSize {
    original: [u32; 2],
    stored: [u32; 2],
    dpi: [u32; 2],
    // Some transcodes remove the original physical resolution metadata.
    stored_dpi: u32,
}

impl BitmapSize {
    fn check_dimensions(width: u32, height: u32) -> Result<u64, String> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || width.max(height) > MAX_IMAGE_DIMENSION || pixels > MAX_IMAGE_PIXELS {
            return Err("Embedded image exceeds safe decoding dimensions".into());
        }
        Ok(pixels)
    }
    fn new(width: u32, height: u32, bytes: &[u8]) -> Self {
        let original = [width, height];
        let dpi = Self::density(bytes)
            .filter(|d| !d.contains(&0))
            .unwrap_or([96, 96]);
        Self {
            original,
            stored: original,
            stored_dpi: dpi[0],
            dpi,
        }
    }

    // PNG encoders drop ancillary chunks. Preserve only the fixed-size
    // physical resolution chunk, with its CRC, when recompressing an image.
    fn png_density(bytes: &[u8]) -> Option<&[u8]> {
        let mut rest = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
        while rest.len() >= 12 {
            let length = u32::from_be_bytes(rest[..4].try_into().ok()?) as usize;
            match &rest[4..8] {
                b"IDAT" | b"IEND" => break,
                b"pHYs" if length == 9 && rest.get(16) == Some(&1) => return rest.get(..21),
                _ => rest = rest.get(length.checked_add(12)?..)?,
            }
        }
        None
    }

    fn density(bytes: &[u8]) -> Option<[u32; 2]> {
        let dpi = |ppm: u32| (f64::from(ppm) * 0.0254).round() as u32;
        if bytes.starts_with(b"BM")
            && bytes.len() >= 54
            && u32::from_le_bytes(bytes[14..18].try_into().ok()?) >= 40
        {
            // BITMAPINFOHEADER stores signed pixels per metre.
            let axis = |i: usize| {
                u32::try_from(i32::from_le_bytes(bytes[i..i + 4].try_into().ok()?))
                    .ok()
                    .map(dpi)
            };
            return Some([axis(38)?, axis(42)?]);
        }
        if let Some(chunk) = Self::png_density(bytes) {
            return Some([
                dpi(u32::from_be_bytes(chunk[8..12].try_into().ok()?)),
                dpi(u32::from_be_bytes(chunk[12..16].try_into().ok()?)),
            ]);
        } else if bytes.starts_with(b"\xff\xd8\xff\xe0")
            && bytes.get(6..11) == Some(b"JFIF\0")
            && bytes.len() >= 18
        {
            let unit = match bytes[13] {
                1 => 1.,
                2 => 2.54,
                _ => return None,
            };
            let dpi = |i: usize| {
                (f64::from(u16::from_be_bytes([bytes[i], bytes[i + 1]])) * unit).round() as u32
            };
            return Some([dpi(14), dpi(16)]);
        }
        None
    }
}

/// Source bytes, decoded pixels and serialized data URLs have separate budgets.
/// A reused picture is decoded once, but each inline occurrence consumes JSON space.
struct MediaImporter {
    cache: BTreeMap<String, Result<ImportedMedia, String>>,
    source_remaining: usize,
    pixels_remaining: u64,
    inline_remaining: usize,
    max_side: u32,
}
impl MediaImporter {
    fn new(slide_width: f32, slide_height: f32) -> Self {
        Self {
            cache: BTreeMap::new(),
            source_remaining: syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES * 4,
            pixels_remaining: MAX_IMAGE_PIXELS * 4,
            // Leave room for editable objects; model_budget checks the complete JSON.
            inline_remaining: syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES * 3 / 5,
            max_side: slide_width.max(slide_height).ceil().clamp(1024.0, 2048.0) as u32,
        }
    }

    fn load(
        &mut self,
        archive: &mut Archive<'_>,
        relation: &Relationship,
    ) -> Result<ImportedMedia, String> {
        let extension = relation
            .target
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let source_size = archive
            .by_name(&relation.target)
            .map_err(|_| "Embedded media part is missing or unreadable".to_string())?
            .size();
        if source_size > MAX_SOURCE_MEDIA_BYTES as u64 {
            return Err("Embedded media exceeds the bounded source size".into());
        }
        if source_size > self.source_remaining as u64 {
            return Err("Embedded media exceeds the total source-media budget".into());
        }
        let bytes = xml::bytes_limit(
            archive,
            &relation.target,
            MAX_SOURCE_MEDIA_BYTES.min(self.source_remaining),
        )
        .map_err(|_| {
            "Embedded media could not be read within the bounded source size".to_string()
        })?;
        self.source_remaining -= bytes.len();
        let (mime, bytes, bitmap) = match extension.as_str() {
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "svg" => {
                let (mime, data, size) = if extension == "svg" {
                    self.svg(&bytes)?
                } else {
                    self.raster(bytes)?
                };
                (mime, data, Some(size))
            }
            "gif" => {
                // Keep animated data intact. The logical screen sets the tile size.
                let (w, h) = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Gif)
                    .into_dimensions()
                    .map_err(|_| "Invalid GIF dimensions")?;
                BitmapSize::check_dimensions(w, h)?;
                let size = BitmapSize::new(w, h, &bytes);
                ("image/gif", bytes, Some(size))
            }
            "wav" if super::transition::wave(&bytes) => ("audio/wav", bytes, None),
            "wav" => return Err("Invalid or oversized transition WAV".into()),
            "mp4" | "m4v" => ("video/mp4", bytes, None),
            "webm" => ("video/webm", bytes, None),
            "ogg" | "ogv" => ("video/ogg", bytes, None),
            _ => return Err(format!("Unsupported embedded media format .{extension}")),
        };
        if bytes.len() > MAX_INLINE_MEDIA_BYTES {
            return Err(
                "Embedded media exceeds the per-object editing budget after optimization".into(),
            );
        }
        Ok(ImportedMedia {
            url: format!("data:{mime};base64,{}", STANDARD.encode(bytes)),
            bitmap,
        })
    }

    fn reserve_pixels(&mut self, pixels: u64) -> Result<(), String> {
        self.pixels_remaining = self
            .pixels_remaining
            .checked_sub(pixels)
            .ok_or("Embedded images exceed the total decoding-pixel budget")?;
        Ok(())
    }

    fn raster(&mut self, bytes: Vec<u8>) -> Result<(&'static str, Vec<u8>, BitmapSize), String> {
        let format = image::guess_format(&bytes)
            .map_err(|_| "Embedded image format could not be decoded".to_string())?;
        let original = match format {
            ImageFormat::Png => Some("image/png"),
            ImageFormat::Jpeg => Some("image/jpeg"),
            ImageFormat::Bmp => None,
            ImageFormat::WebP => {
                let decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes))
                    .map_err(|_| "Invalid WebP header")?;
                if decoder.has_animation() {
                    return Err("Animated WebP cannot be converted to a static picture".into());
                }
                None
            }
            _ => return Err("Unsupported embedded bitmap format".into()),
        };
        let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format)
            .into_dimensions()
            .map_err(|_| "Embedded image dimensions could not be decoded".to_string())?;
        let pixels = BitmapSize::check_dimensions(width, height)?;
        let bitmap = BitmapSize::new(width, height, &bytes);
        if let Some(mime) = original
            && bytes.len() <= OPTIMIZE_IMAGE_BYTES
            && width.max(height) <= self.max_side
        {
            return Ok((mime, bytes, bitmap));
        }
        self.reserve_pixels(pixels)?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
        limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
        limits.max_alloc = Some(256 * 1024 * 1024);
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
        reader.limits(limits);
        let decoded = reader.decode().map_err(|_| {
            "Embedded image could not be decoded within safe memory limits".to_string()
        })?;
        self.encode(decoded, bitmap, original.map(|mime| (mime, bytes)))
    }

    fn encode(
        &self,
        decoded: image::DynamicImage,
        bitmap: BitmapSize,
        original: Option<(&'static str, Vec<u8>)>,
    ) -> Result<(&'static str, Vec<u8>, BitmapSize), String> {
        let (width, height) = decoded.dimensions();
        let jpeg = matches!(original, Some(("image/jpeg", _)));
        let mut decoded = if width.max(height) > self.max_side {
            decoded.resize(self.max_side, self.max_side, FilterType::Lanczos3)
        } else {
            decoded
        };
        let transparent = decoded.color().has_alpha()
            && decoded.pixels().any(|(_, _, pixel)| pixel[3] != u8::MAX);
        loop {
            let mut output = Cursor::new(Vec::new());
            let mut output_mime = "image/png";
            if transparent || !jpeg {
                decoded
                    .write_to(&mut output, ImageFormat::Png)
                    .map_err(|_| "Embedded image could not be optimized as PNG".to_string())?;
            }
            // Keep diagrams and screenshots lossless when the resized PNG is compact.
            if !transparent && (jpeg || output.get_ref().len() > OPTIMIZE_IMAGE_BYTES) {
                output = Cursor::new(Vec::new());
                use image::codecs::jpeg::{JpegEncoder, PixelDensity, PixelDensityUnit};
                let mut encoder = JpegEncoder::new_with_quality(&mut output, 90);
                if let [Ok(x), Ok(y)] = bitmap.dpi.map(u16::try_from) {
                    encoder.set_pixel_density(PixelDensity {
                        density: (x, y),
                        unit: PixelDensityUnit::Inches,
                    });
                }
                encoder
                    .encode_image(&image::DynamicImage::ImageRgb8(decoded.to_rgb8()))
                    .map_err(|_| "Embedded image could not be optimized as JPEG".to_string())?;
                output_mime = "image/jpeg";
            }
            let mut output = output.into_inner();
            if output_mime == "image/png"
                && let Some((_, bytes)) = &original
                && let Some(chunk) = BitmapSize::png_density(bytes)
            {
                // A freshly encoded PNG always begins with an 8-byte signature
                // and a 25-byte IHDR chunk. pHYs must precede IDAT.
                output.splice(33..33, chunk.iter().copied());
            }
            if output.len() <= MAX_INLINE_MEDIA_BYTES {
                // Keep small lossless originals when recompression would only enlarge them.
                if let Some((mime, bytes)) = original
                    && width.max(height) <= self.max_side
                    && bytes.len() <= output.len()
                {
                    return Ok((mime, bytes, bitmap));
                }
                let stored_dpi = BitmapSize::density(&output)
                    .filter(|v| !v.contains(&0))
                    .map_or(96, |v| v[0]);
                return Ok((
                    output_mime,
                    output,
                    BitmapSize {
                        stored_dpi,
                        stored: [decoded.width(), decoded.height()],
                        ..bitmap
                    },
                ));
            }
            let next_side = decoded.width().max(decoded.height()) * 3 / 4;
            if next_side < 256 {
                return Err(
                    "Embedded image exceeds the editing budget after bounded resizing".into(),
                );
            }
            decoded = decoded.resize(next_side, next_side, FilterType::Lanczos3);
        }
    }
}

fn media(
    archive: &mut Archive<'_>,
    relation: &Relationship,
    warnings: &mut Vec<String>,
    media_remaining: &mut MediaImporter,
) -> Option<String> {
    read_media(archive, relation, warnings, media_remaining).map(|m| m.url)
}
fn read_media(
    archive: &mut Archive<'_>,
    relation: &Relationship,
    warnings: &mut Vec<String>,
    media_remaining: &mut MediaImporter,
) -> Option<ImportedMedia> {
    if relation.external {
        warn(
            warnings,
            "External media is not fetched or loaded automatically; download the original to retain its link.",
        );
        return None;
    }
    if !media_remaining.cache.contains_key(&relation.target) {
        let result = media_remaining.load(archive, relation);
        if result.is_ok() && relation.target.to_ascii_lowercase().ends_with(".svg") {
            warn(
                warnings,
                "Embedded SVG rendered as a bitmap for editing and printing. Download the original for vector artwork.",
            );
        }
        media_remaining
            .cache
            .insert(relation.target.clone(), result);
    }
    match &media_remaining.cache[&relation.target] {
        Ok(item) if item.url.len() <= media_remaining.inline_remaining => {
            media_remaining.inline_remaining -= item.url.len();
            Some(item.clone())
        }
        Ok(_) => {
            warn(
                warnings,
                "Embedded media exceeds the serialized editing-content budget; the original retains it.",
            );
            None
        }
        Err(reason) => {
            warn(warnings, format!("{reason}; the original retains it."));
            None
        }
    }
}
fn cached_points(node: &Node, remaining: &mut usize) -> Option<Vec<String>> {
    let mut points: BTreeMap<usize, String> = BTreeMap::new();
    for point in node.descendants("pt") {
        let index = point.attr("idx")?.parse::<usize>().ok()?;
        if index >= 100_000 {
            return None;
        }
        points.insert(
            index,
            point.child("v").map(Node::all_text).unwrap_or_default(),
        );
    }
    let used = points.last_key_value().map(|(i, _)| i + 1).unwrap_or(0);
    // Preserve gaps at the trailing end of a sparse cache too.
    let length = node
        .desc("ptCount")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0)
        .max(used);
    if length > 100_000 {
        return None;
    }
    *remaining = remaining.checked_sub(length)?;
    Some(
        (0..length)
            .map(|i| points.remove(&i).unwrap_or_default())
            .collect(),
    )
}
pub(crate) fn chart_data(
    root: &Node,
    warnings: &mut Vec<String>,
    points_remaining: &mut usize,
) -> Option<(ChartType, ChartData)> {
    chart_data_with_theme(root, warnings, points_remaining, &Theme::default())
}
fn chart_data_with_theme(
    root: &Node,
    warnings: &mut Vec<String>,
    points_remaining: &mut usize,
    theme: &Theme,
) -> Option<(ChartType, ChartData)> {
    let mut points = |node: &Node, warnings: &mut Vec<String>| {
        let Some(cache) = cached_points(node, points_remaining) else {
            warn(
                warnings,
                "Chart point expansion budget exceeded; the original retains the complete chart.",
            );
            return None;
        };
        Some(cache)
    };
    let plot = root.desc("plotArea")?;
    let charts: Vec<_> = plot
        .children
        .iter()
        .filter(|n| n.name.ends_with("Chart"))
        .collect();
    if charts.len() > 1 {
        warn(
            warnings,
            "Combination chart axes/types are flattened to the first supported chart type; original chart styling is retained in the uploaded file.",
        );
    }
    let chart = charts.first()?;
    if chart.name.contains("3D")
        || chart
            .child("grouping")
            .is_some_and(|n| !matches!(n.attr("val"), Some("standard" | "clustered")))
    {
        warn(
            warnings,
            "3D or stacked chart layout is approximated as a basic 2D chart; the original retains exact chart orientation/grouping.",
        );
    }
    if chart
        .child("scatterStyle")
        .is_some_and(|n| matches!(n.attr("val"), Some("smooth" | "smoothMarker")))
    {
        warn(
            warnings,
            "Smooth scatter segments are shown as straight lines. The original curve setting is preserved on export.",
        );
    }
    if plot.desc("logBase").is_some() {
        warn(
            warnings,
            "Logarithmic chart axes are not represented by this model; original axis settings retained in the upload.",
        );
    }

    let kind = match chart.name.as_str() {
        "barChart" | "bar3DChart" => ChartType::Bar,
        "lineChart" | "line3DChart" => ChartType::Line,
        "pieChart" | "pie3DChart" => ChartType::Pie,
        "doughnutChart" => ChartType::Doughnut,
        "scatterChart" => ChartType::Scatter,
        "areaChart" | "area3DChart" => ChartType::Area,
        _ => {
            warn(
                warnings,
                format!("Unsupported chart type {}; original retained.", chart.name),
            );
            return None;
        }
    };
    let mut labels = Vec::new();
    let mut datasets = Vec::new();
    let mut category_source = None;
    for (index, series) in chart
        .children
        .iter()
        .filter(|n| n.name == "ser")
        .enumerate()
    {
        let category = series.child("cat");
        let x_values = if kind == ChartType::Scatter
            && let Some(x) = series.child("xVal")
        {
            let raw = points(x, warnings)?;
            let coordinates = raw
                .into_iter()
                .map(|v| v.parse::<f64>().ok().filter(|n| n.is_finite()))
                .collect::<Vec<_>>();
            if coordinates.iter().any(Option::is_none) {
                warn(
                    warnings,
                    "Missing or nonnumeric scatter X coordinates are gaps. The original retains invalid values.",
                );
            }
            Some(coordinates)
        } else {
            None
        };
        if let Some(category) = category {
            let source = category.all_text();
            if category_source
                .as_ref()
                .is_some_and(|first| first != &source)
            {
                warn(
                    warnings,
                    "Series with different category axes share the first imported label axis; the original retains per-series axes.",
                );
            }
            category_source.get_or_insert(source);
        }
        if labels.is_empty()
            && let Some(category) = category
        {
            labels = points(category, warnings)?;
        }
        let value = series.child("val").or_else(|| series.child("yVal"));
        let raw = if let Some(value) = value {
            points(value, warnings)?
        } else {
            Vec::new()
        };
        let mut values = Vec::new();
        for raw in raw {
            match raw.parse::<f64>().ok().filter(|n| n.is_finite()) {
                Some(value) => values.push(value),
                None => {
                    values.push(0.0);
                    warn(
                        warnings,
                        "Missing or nonnumeric chart points are represented as zero; the original preserves gaps and errors.",
                    );
                }
            }
        }
        let name = match series.child("tx") {
            Some(tx) if tx.child("strRef").is_some() => points(tx, warnings)?.into_iter().next(),
            Some(tx) => tx
                .desc("v")
                .map(Node::all_text)
                .or_else(|| Some(xml::text(tx, "t"))),
            None => None,
        }
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Series {}", index + 1));
        datasets.push(Dataset {
            x_values,
            name,
            values,
            color: series
                .child("marker")
                .filter(|_| kind == ChartType::Scatter)
                .and_then(|marker| marker.child("spPr"))
                .and_then(|p| paint_fill(p, theme))
                .or_else(|| series.child("spPr").and_then(|p| paint_fill(p, theme)))
                .or_else(|| {
                    let role = format!("accent{}", index % 6 + 1);
                    theme
                        .colors
                        .contains_key(theme.mapping.target(&role))
                        .then(|| role.into())
                }),
        });
    }
    if kind != ChartType::Scatter && labels.is_empty() {
        let length = datasets.iter().map(|s| s.values.len()).max().unwrap_or(0);
        labels = (1..=length).map(|i| i.to_string()).collect();
    }
    let presentation = chart_presentation(root, chart, theme);
    Some((
        kind,
        ChartData {
            labels,
            datasets,
            presentation: Some(presentation),
        },
    ))
}

fn chart_title(node: &Node) -> Option<String> {
    let title = node.child("title")?;
    let rich = title
        .descendants("t")
        .iter()
        .map(|n| n.all_text())
        .collect::<Vec<_>>()
        .join("");
    let text = if rich.is_empty() {
        title.desc("v").map(Node::all_text).unwrap_or_default()
    } else {
        rich
    };
    (!text.is_empty()).then_some(text)
}
fn chart_labels(parent: &Node) -> ChartLabels {
    fn style(n: &Node) -> ChartLabelStyle {
        let flag = |key| n.child(key).map(|child| child.flag("val").unwrap_or(true));
        let format = n.child("numFmt");
        ChartLabelStyle {
            delete: flag("delete"),
            show_value: flag("showVal"),
            show_percent: flag("showPercent"),
            show_category: flag("showCatName"),
            show_series: flag("showSerName"),
            position: n
                .child("dLblPos")
                .and_then(|p| p.attr("val"))
                .map(str::to_owned),
            number_format: format.and_then(|p| p.attr("formatCode")).map(str::to_owned),
            source_linked: format.and_then(|p| p.flag("sourceLinked")).unwrap_or(false),
            separator: n.child("separator").map(Node::all_text),
        }
    }
    let Some(labels) = parent.child("dLbls") else {
        return ChartLabels::default();
    };
    let points = labels
        .children
        .iter()
        .filter(|p| p.name == "dLbl")
        .filter_map(|p| {
            let index = p.child("idx")?.attr("val")?.parse::<u32>().ok()?;
            Some((index, style(p)))
        })
        .collect();
    ChartLabels {
        defaults: style(labels),
        points,
    }
}

fn chart_presentation(root: &Node, chart: &Node, theme: &Theme) -> ChartPresentation {
    let container = root.desc("chart").unwrap_or(root);
    let text = root.child("txPr").and_then(|n| n.desc("defRPr"));
    let axis = |name: &str| {
        let n = if chart.name == "scatterChart" {
            let id = chart
                .children
                .iter()
                .filter(|n| n.name == "axId")
                .nth(usize::from(name == "valAx"))
                .and_then(|n| n.attr("val"));
            container
                .descendants("valAx")
                .into_iter()
                .find(|n| id.is_some() && n.child("axId").and_then(|v| v.attr("val")) == id)
        } else {
            container.desc(name)
        };
        let grid = n.and_then(|n| n.child("majorGridlines"));
        let line = grid
            .and_then(|n| n.child("spPr"))
            .and_then(|n| n.child("ln"));
        ChartAxis {
            reversed: n
                .and_then(|n| n.child("scaling"))
                .and_then(|s| s.child("orientation"))
                .and_then(|v| v.attr("val"))
                == Some("maxMin"),
            title: n.and_then(chart_title),
            minimum: n
                .and_then(|n| n.child("scaling"))
                .and_then(|n| n.child("min"))
                .and_then(|n| n.num("val")),
            maximum: n
                .and_then(|n| n.child("scaling"))
                .and_then(|n| n.child("max"))
                .and_then(|n| n.num("val")),
            major_unit: n
                .and_then(|n| n.child("majorUnit"))
                .and_then(|n| n.num("val")),
            hidden: n
                .and_then(|n| n.child("delete"))
                .and_then(|n| n.flag("val"))
                .unwrap_or(false),
            number_format: n
                .and_then(|n| n.child("numFmt"))
                .and_then(|n| n.attr("formatCode"))
                .map(str::to_owned),
            major_gridlines: grid.is_some(),
            grid_color: line.and_then(|n| paint_fill(n, theme)),
            grid_width: line.and_then(|n| n.num("w")).map(|n| (n / EMU) as f32),
        }
    };
    let legend = container.child("legend");
    let mut point_colors = Vec::new();
    let mut series_labels = Vec::new();
    let mut value_formats = Vec::new();
    for series in chart.children.iter().filter(|n| n.name == "ser") {
        series_labels.push(chart_labels(series));
        let code = series
            .child("val")
            .or_else(|| series.child("yVal"))
            .and_then(|values| values.desc("formatCode"))
            .map(Node::all_text);
        value_formats.push(code.into_iter().collect());
        let mut colors = Vec::new();
        for point in series.children.iter().filter(|n| n.name == "dPt") {
            if let Some(index) = point
                .child("idx")
                .and_then(|n| n.num("val"))
                .filter(|n| *n >= 0. && *n < 10000.)
                .map(|n| n as usize)
            {
                colors.resize(colors.len().max(index + 1), None);
                colors[index] = point.child("spPr").and_then(|n| paint_fill(n, theme));
            }
        }
        point_colors.push(colors);
    }
    ChartPresentation {
        title: chart_title(container),
        show_legend: legend.is_some(),
        legend_position: legend
            .and_then(|n| n.child("legendPos"))
            .and_then(|n| n.attr("val"))
            .unwrap_or("b")
            .into(),
        labels: chart_labels(chart),
        series_labels,
        value_formats,
        date1904: root
            .child("date1904")
            .and_then(|n| n.flag("val"))
            .unwrap_or(false),
        scatter_style: chart
            .child("scatterStyle")
            .and_then(|n| n.attr("val"))
            .map(str::to_owned),
        category_axis: axis("catAx"),
        value_axis: axis("valAx"),
        font_family: text
            .and_then(|n| n.child("latin"))
            .and_then(|n| n.attr("typeface"))
            .map(str::to_owned),
        font_size: text
            .and_then(|n| n.num("sz"))
            .map(|n| (n / 75.) as f32)
            .or(Some(40. / 3.)),
        title_font_size: container
            .child("title")
            .and_then(|n| n.desc("defRPr").or_else(|| n.desc("rPr")))
            .and_then(|n| n.num("sz"))
            .map(|n| (n / 75.) as f32),
        point_colors,
        vary_colors: chart
            .child("varyColors")
            .and_then(|n| n.flag("val"))
            .unwrap_or(false),
        horizontal: chart.child("barDir").and_then(|n| n.attr("val")) == Some("bar"),
        grouping: chart
            .child("grouping")
            .and_then(|n| n.attr("val"))
            .map(str::to_owned),
        gap_width: chart
            .child("gapWidth")
            .and_then(|n| n.num("val"))
            .map(|n| n.clamp(0., 500.) as f32),
        first_slice_angle: chart
            .child("firstSliceAng")
            .and_then(|n| n.num("val"))
            .map(|n| n as f32),
        hole_size: chart
            .child("holeSize")
            .and_then(|n| n.num("val"))
            .map(|n| n as f32),
    }
}
struct ImportBudget {
    media: MediaImporter,
    points: usize,
    workbook: u64,
}
struct Context<'a, 'b> {
    archive: &'a mut Archive<'b>,
    rels: &'a BTreeMap<String, Relationship>,
    theme: Theme,
    placeholders: Placeholders<'a>,
    cascade: Option<TextCascade<'a>>,
    presentation_theme: PresentationTheme,
    warnings: &'a mut Vec<String>,
    ids: BTreeMap<String, Uuid>,
    budget: &'a mut ImportBudget,
}
impl Context<'_, '_> {
    fn objects(&mut self, tree: &Node) -> Vec<SlideElement> {
        let mut elements = Vec::new();
        for node in &tree.children {
            if let Some(element) = self.object(node) {
                elements.push(element);
            }
        }
        elements
    }
    fn object(&mut self, node: &Node) -> Option<SlideElement> {
        if !matches!(
            node.name.as_str(),
            "sp" | "cxnSp" | "pic" | "graphicFrame" | "grpSp" | "AlternateContent"
        ) {
            return None;
        }
        if node.name == "AlternateContent" {
            warn(
                self.warnings,
                "Alternate-content objects may use a fallback representation; download the original for unsupported extension content.",
            );
            return node
                .child("Fallback")
                .or_else(|| node.child("Choice"))
                .map(|n| {
                    SlideElement::Group(ElementGroup {
                        id: Uuid::new_v4(),
                        transform: None,
                        elements: self.objects(n),
                    })
                });
        }
        let id = Uuid::new_v4();
        if let Some(source) = node.desc("cNvPr").and_then(|n| n.attr("id")) {
            self.ids.insert(source.into(), id);
        }
        if node.name == "grpSp" {
            let transform = transform(node).map(group_transform);
            if let Some(t) = transform
                && let Err(reason) = t.validate()
            {
                warn(self.warnings, format!("Omitted slide group {id}: {reason}"));
                return None;
            }
            return Some(SlideElement::Group(ElementGroup {
                id,
                transform,
                elements: self.objects(node),
            }));
        }
        let inheritance = self.placeholders.resolve(node);
        let mut b = bounds(node, inheritance, self.warnings);
        if node.name == "pic" {
            let blip = node.child("blipFill").and_then(|n| n.child("blip"));
            let relation = blip
                .and_then(|n| n.attr("r:embed").or_else(|| n.attr("r:link")))
                .and_then(|id| self.rels.get(id))
                .cloned();
            let alpha_modifiers = picture_alpha(blip, &id, self.warnings);
            let crop = node.desc("srcRect").map(|n| Crop {
                left: n.attr("l").and_then(percentage).unwrap_or_default() as f32,
                top: n.attr("t").and_then(percentage).unwrap_or_default() as f32,
                right: n.attr("r").and_then(percentage).unwrap_or_default() as f32,
                bottom: n.attr("b").and_then(percentage).unwrap_or_default() as f32,
            });
            // An embedded stream takes precedence over an external fallback.
            let video = node.desc("videoFile");
            let stream = node
                .desc("media")
                .filter(|_| node.desc("audioFile").is_none());
            let resolve = |n: &Node| {
                n.attr("r:embed")
                    .or_else(|| n.attr("r:link"))
                    .and_then(|id| self.rels.get(id))
            };
            let embedded = stream
                .and_then(resolve)
                .filter(|r| !r.external && r.kind.ends_with("/media"));
            let legacy = video
                .and_then(resolve)
                .filter(|r| r.kind.ends_with("/video"));
            if video.is_some() || stream.is_some() {
                let url = embedded.or(legacy).and_then(|r| {
                    if r.external
                        && (r.target.starts_with("https://") || r.target.starts_with("http://"))
                    {
                        return Some(r.target.clone());
                    }
                    media(self.archive, r, self.warnings, &mut self.budget.media)
                        .filter(|v| v.starts_with("data:video/"))
                });
                if let Some(url) = url {
                    let poster = relation
                        .as_ref()
                        .filter(|r| r.kind.ends_with("/image"))
                        .and_then(|r| media(self.archive, r, self.warnings, &mut self.budget.media))
                        .filter(|v| v.starts_with("data:image/"));
                    if blip
                        .is_some_and(|b| b.attr("r:embed").is_some() || b.attr("r:link").is_some())
                        && poster.is_none()
                    {
                        warn(
                            self.warnings,
                            format!(
                                "Video {id} has an unavailable poster. The original retains the picture fill."
                            ),
                        );
                    }
                    warn(
                        self.warnings,
                        format!(
                            "Video {id} is preserved for export. The editor shows a static poster or placeholder without playback."
                        ),
                    );
                    return Some(SlideElement::Video(SlideVideo {
                        id,
                        x: b.x,
                        y: b.y,
                        width: b.width,
                        height: b.height,
                        rotation: b.rotation,
                        flip: b.flip,
                        url,
                        poster,
                        crop,
                        alpha_modifiers,
                        autoplay: false,
                    }));
                }
                warn(
                    self.warnings,
                    format!("Video {id} cannot be loaded. Only its poster can be retained."),
                );
            }
            if node.desc("audioFile").is_some() {
                warn(
                    self.warnings,
                    "Audio playback settings are not represented; the uploaded original retains the audio.",
                );
            }
            let Some(relation) = relation else {
                warn(
                    self.warnings,
                    "An image relationship is missing; the original retains the image.",
                );
                return None;
            };
            let url = media(
                self.archive,
                &relation,
                self.warnings,
                &mut self.budget.media,
            )?;
            let alt_text = node
                .desc("cNvPr")
                .and_then(|n| n.attr("descr").or_else(|| n.attr("name")))
                .unwrap_or_default()
                .into();
            return Some(SlideElement::Image(SlideImage {
                alpha_modifiers,
                id,
                x: b.x,
                y: b.y,
                width: b.width,
                height: b.height,
                flip: b.flip,
                rotation: b.rotation,
                url,
                alt_text,
                crop,
            }));
        }
        if node.name == "graphicFrame" {
            if let Some(chart) = node
                .desc("chart")
                .and_then(|n| n.attr("r:id"))
                .and_then(|id| self.rels.get(id))
                .cloned()
                .filter(|chart| !chart.external)
                && let Ok(root) = xml::part(self.archive, &chart.target)
                && let Some((chart_type, mut data)) = chart_data_with_theme(
                    &root,
                    self.warnings,
                    &mut self.budget.points,
                    &self.theme,
                )
            {
                let workbook = chart_workbook::load(
                    self.archive,
                    &chart.target,
                    &root,
                    chart_type,
                    &mut data,
                    chart_workbook::Budget {
                        bytes: &mut self.budget.workbook,
                        points: &mut self.budget.points,
                    },
                    self.warnings,
                );
                if data.datasets.iter().any(|series| series.values.is_empty()) {
                    warn(
                        self.warnings,
                        "Chart has no usable numeric range or cache. The original retains its data source.",
                    );
                }
                return Some(SlideElement::Chart(SlideChart {
                    workbook,
                    rotation: b.rotation,
                    flip: b.flip,
                    id,
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                    chart_type,
                    data,
                }));
            }
            if let Some(table) = node.desc("tbl") {
                if !b.flip.is_none() {
                    warn(
                        self.warnings,
                        "A mirrored table is approximated without the reflection.",
                    );
                }
                if table.descendants("gridCol").len() > MAX_TABLE_AXIS
                    || table.children.iter().filter(|n| n.name == "tr").count() > MAX_TABLE_AXIS
                {
                    warn(
                        self.warnings,
                        "DrawingML table exceeds the supported grid budget; the entire table is omitted from editing and the original retains the complete table.",
                    );
                    return None;
                }
                let columns: Vec<f32> = table
                    .descendants("gridCol")
                    .iter()
                    .map(|n| {
                        (n.attr("w").and_then(coordinate).unwrap_or(EMU) / EMU)
                            .clamp(0., 10_000_000.) as f32
                    })
                    .collect();
                let mut row_heights = Vec::new();
                let mut cells = Vec::new();
                for (ri, row) in table.children.iter().filter(|n| n.name == "tr").enumerate() {
                    row_heights.push(
                        (row.attr("h").and_then(coordinate).unwrap_or(EMU * 20.0) / EMU)
                            .clamp(0., 10_000_000.) as f32,
                    );
                    for (ci, cell) in row.children.iter().filter(|n| n.name == "tc").enumerate() {
                        if ci >= columns.len() {
                            warn(
                                self.warnings,
                                "DrawingML table cells exceed the declared grid budget; the entire table is omitted from editing and the original retains the complete table.",
                            );
                            return None;
                        }
                        let Some(merge) = Merge::read(cell) else {
                            warn(
                                self.warnings,
                                format!(
                                    "Invalid DrawingML table span or merge flag at row {}, column {}; the entire table is omitted from editing.",
                                    ri + 1,
                                    ci + 1
                                ),
                            );
                            return None;
                        };
                        if merge.horizontal || merge.vertical {
                            if cell.descendants("t").iter().any(|n| !n.text.is_empty()) {
                                warn(
                                    self.warnings,
                                    format!(
                                        "DrawingML merge continuation at row {}, column {} contains text; the entire table is omitted from editing and retained in the original.",
                                        ri + 1,
                                        ci + 1
                                    ),
                                );
                                return None;
                            }
                            continue;
                        }
                        if cells.len() >= MAX_TABLE_CELLS {
                            warn(
                                self.warnings,
                                "DrawingML table exceeds the supported cell budget; the entire table is omitted from editing and the original retains the complete table.",
                            );
                            return None;
                        }
                        let props = cell.child("tcPr");
                        let mut layout = text_layout(cell, Inheritance::default());
                        let margin = |name: &str, default: f32| {
                            props
                                .and_then(|n| coordinate32(n.attr(name)?))
                                .map(|n| (n / EMU) as f32)
                                .unwrap_or(default)
                        };
                        layout.inset_left = margin("marL", 9.6);
                        layout.inset_right = margin("marR", 9.6);
                        layout.inset_top = margin("marT", 4.8);
                        layout.inset_bottom = margin("marB", 4.8);
                        layout.vertical_alignment = match props.and_then(|n| n.attr("anchor")) {
                            Some("ctr") => "center",
                            Some("b") => "bottom",
                            _ => "top",
                        }
                        .into();
                        let levels = text_levels(
                            cell.child("txBody").and_then(|b| b.child("lstStyle")),
                            &self.theme,
                        );
                        let content = runs(
                            cell,
                            Some((
                                TextCascade::local(&self.presentation_theme, self.theme.mapping),
                                None,
                            )),
                            &levels,
                            &self.theme,
                            &self.presentation_theme,
                            self.rels,
                            self.warnings,
                        );
                        let edge = |name: &str| {
                            props
                                .and_then(|n| n.child(name))
                                .filter(|n| n.child("noFill").is_none())
                                .map(|n| SlideBorder {
                                    color: paint_fill(n, &self.theme)
                                        .unwrap_or_else(|| "#000000".into()),
                                    width: (n.num("w").unwrap_or(9525.) / EMU) as f32,
                                })
                        };
                        cells.push(SlideTableCell {
                            text_levels: levels,
                            row: ri,
                            column: ci,
                            row_span: merge.rows,
                            column_span: merge.columns,
                            content,
                            background_color: props.and_then(|n| paint_fill(n, &self.theme)),
                            text_layout: layout,
                            borders: TableCellBorders {
                                top: edge("lnT"),
                                right: edge("lnR"),
                                bottom: edge("lnB"),
                                left: edge("lnL"),
                            },
                        });
                    }
                }
                let model = SlideTable {
                    id,
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                    rotation: b.rotation,
                    column_widths: columns,
                    row_heights,
                    cells,
                };
                if let Err(error) = verify_table_merges(table, &model) {
                    warn(self.warnings, error);
                    return None;
                }
                return Some(SlideElement::Table(model));
            }
            warn(
                self.warnings,
                "Unsupported graphic frame (such as SmartArt or an embedded object); the original retains it.",
            );
            return None;
        }
        let props = inheritance.layers(node).find_map(properties);
        let fill_props = inheritance.layers(node).filter_map(properties).find(|p| {
            p.children.iter().any(|n| {
                matches!(
                    n.name.as_str(),
                    "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"
                )
            })
        });
        let line_props = inheritance
            .layers(node)
            .filter_map(properties)
            .find(|p| p.child("ln").is_some());
        let placeholder_type = inheritance
            .layers(node)
            .find_map(|n| marker(n)?.attr("type"))
            .or_else(|| marker(node).map(|_| "obj"));
        let placeholder = marker(node).and_then(|ph| {
            let index = ph.attr("idx").unwrap_or("0").parse().ok()?;
            (index != u32::MAX).then(|| syntra_doc_engine::slides::Placeholder {
                index,
                kind: placeholder_type.unwrap_or("obj").to_owned(),
            })
        });
        let levels = text_levels(
            node.child("txBody").and_then(|b| b.child("lstStyle")),
            &self.theme,
        );
        let content = runs(
            node,
            Some((
                self.cascade.unwrap_or_else(|| {
                    TextCascade::local(&self.presentation_theme, self.theme.mapping)
                }),
                placeholder.as_ref(),
            )),
            &levels,
            &self.theme,
            &self.presentation_theme,
            self.rels,
            self.warnings,
        );
        if props.is_some_and(|p| {
            p.child("gradFill").is_some()
                || p.child("blipFill").is_some()
                || p.child("effectLst").is_some_and(|n| !n.children.is_empty())
        }) {
            warn(
                self.warnings,
                "Shape gradient/picture fills and visual effects are not represented exactly; original appearance remains available in the upload.",
            );
        }
        let preset = props
            .and_then(|p| p.child("prstGeom"))
            .and_then(|p| p.attr("prst"));
        if props.is_some_and(|p| p.child("custGeom").is_some()) {
            warn(
                self.warnings,
                "Custom vector paths are approximated by a rectangle; original paths remain in the uploaded file.",
            );
        }
        let text_box = node.desc("cNvSpPr").and_then(|p| p.flag("txBox")) == Some(true)
            || preset.is_none()
            || (!content.is_empty() && preset == Some("rect"));
        if text_box {
            use syntra_doc_engine::slides::TextBoxRole;
            let role = match placeholder_type {
                Some("title" | "ctrTitle") => TextBoxRole::Title,
                Some("body" | "subTitle" | "obj") => TextBoxRole::Body,
                _ => TextBoxRole::Other,
            };
            let layout = text_layout(node, inheritance);
            return Some(SlideElement::TextBox(TextBox {
                text_levels: levels,
                inherits_geometry: placeholder.is_some()
                    && transform(node).is_none()
                    && inheritance.layers(node).any(|n| transform(n).is_some()),
                placeholder,
                id,
                role: Some(role),
                x: b.x,
                y: b.y,
                width: b.width,
                height: b.height,
                flip: b.flip,
                rotation: b.rotation,
                content,
                background_color: fill_props.and_then(|p| paint_fill(p, &self.theme)),
                border: line_props.and_then(|p| border(p, &self.theme)),
                padding: layout.inset_left,
                text_layout: Some(layout),
            }));
        }
        let adjustment = match preset {
            Some("leftArrow") => 180.0,
            Some("upArrow") => -90.0,
            Some("downArrow") => 90.0,
            _ => 0.0,
        };
        if adjustment == 90.0 || adjustment == -90.0 {
            let cx = b.x + b.width / 2.;
            let cy = b.y + b.height / 2.;
            std::mem::swap(&mut b.width, &mut b.height);
            std::mem::swap(&mut b.flip.horizontal, &mut b.flip.vertical);
            b.x = cx - b.width / 2.;
            b.y = cy - b.height / 2.;
        }
        b.rotation = (b.rotation + adjustment) % 360.;
        if matches!(
            preset,
            Some("star4" | "rtTriangle" | "arc" | "curvedConnector2" | "curvedConnector3")
        ) {
            warn(
                self.warnings,
                "A shape preset is approximated by the closest supported geometry; the original retains its exact path.",
            );
        }
        let shape_type = preset.and_then(shape_type).unwrap_or_else(|| {
            warn(
                self.warnings,
                format!(
                    "Unsupported preset shape {}; approximated as a rectangle.",
                    preset.unwrap_or("custom")
                ),
            );
            ShapeType::Rectangle
        });
        Some(SlideElement::Shape(Shape {
            id,
            x: b.x,
            y: b.y,
            width: b.width,
            height: b.height,
            flip: b.flip,
            rotation: b.rotation,
            shape_type,
            fill_color: props.and_then(|p| paint_fill(p, &self.theme)).or_else(|| {
                node.child("style")
                    .and_then(|n| n.child("fillRef"))
                    .and_then(|n| n.children.iter().find_map(|c| paint(c, &self.theme)))
            }),
            border: props.and_then(|p| border(p, &self.theme)).or_else(|| {
                node.child("style")
                    .and_then(|n| n.child("lnRef"))
                    .and_then(|n| n.children.iter().find_map(|c| paint(c, &self.theme)))
                    .map(|color| SlideBorder { color, width: 1.0 })
            }),
            text_layout: (!content.is_empty()).then(|| text_layout(node, inheritance)),
            text: (!content.is_empty()).then_some(content),
        }))
    }
}
struct Timeline<'a> {
    page: usize,
    ids: &'a BTreeMap<String, Uuid>,
    out: &'a mut Vec<Animation>,
    warnings: &'a mut Vec<String>,
    path: Vec<TimingGroup>,
    next: u32,
}

impl Timeline<'_> {
    fn loss(&mut self, node: &Node, reason: &str) {
        let id = node
            .desc("spTgt")
            .and_then(|n| n.attr("spid"))
            .unwrap_or("unknown");
        warn(
            self.warnings,
            format!("Slide {}, shape {id}: {reason} ({})", self.page, node.name),
        );
    }
    fn conditions(&mut self, t: &Node, name: &str) -> Vec<TimingCondition> {
        let mut out = vec![];
        for cond in t.child(name).into_iter().flat_map(|l| &l.children) {
            let delay = match cond.attr("delay").unwrap_or("0") {
                "indefinite" => None,
                d => match d.parse() {
                    Ok(n) => Some(n),
                    Err(_) => {
                        self.loss(cond, "Unsupported event delay");
                        continue;
                    }
                },
            };
            let event = cond.attr("evt");
            if event.is_some_and(|e| !TimingCondition::valid_event(e)) {
                self.loss(cond, "Unsupported event");
                continue;
            }
            let source = if let Some(n) = cond.child("tn") {
                let Some(id) = n.attr("val").and_then(|v| v.parse().ok()) else {
                    self.loss(cond, "Missing dependency node");
                    continue;
                };
                Some(TimingSource::Node(id))
            } else if let Some(n) = cond.desc("spTgt") {
                let Some(id) = n.attr("spid").and_then(|v| self.ids.get(v)) else {
                    self.loss(cond, "Missing event shape");
                    continue;
                };
                Some(TimingSource::Shape(*id))
            } else if cond.desc("sldTgt").is_some() {
                Some(TimingSource::Slide)
            } else if !cond.children.is_empty() {
                self.loss(cond, "Unsupported event source");
                continue;
            } else {
                None
            };
            out.push(TimingCondition {
                event: event.map(str::to_owned),
                source,
                delay_ms: delay,
            });
        }
        out
    }
    fn time(&mut self, t: &Node) -> NodeTiming {
        let mut number = |key| match t.attr(key)? {
            "indefinite" => Some(TimeValue::Indefinite),
            value => match value.parse() {
                Ok(n) => Some(TimeValue::Value(n)),
                Err(_) => {
                    self.loss(t, "Invalid duration or repeat value");
                    None
                }
            },
        };
        NodeTiming {
            id: t.attr("id").and_then(|v| v.parse().ok()),
            duration_ms: number("dur"),
            repeat_count: number("repeatCount"),
            repeat_duration_ms: number("repeatDur"),
            start: self.conditions(t, "stCondLst"),
            end: self.conditions(t, "endCondLst"),
        }
    }
    fn motion(
        &mut self,
        node: &Node,
        path: Option<String>,
        vectors: AnimationVectors,
        rotation_center: Option<AnimationPoint>,
    ) -> AnimationEffect {
        let origin = match node.attr("origin") {
            Some("layout") => MotionOrigin::Layout,
            None | Some("parent") => MotionOrigin::Parent,
            _ => {
                self.loss(node, "Unknown motion origin");
                MotionOrigin::Parent
            }
        };
        let edit_mode = match node.attr("pathEditMode") {
            None => None,
            Some("fixed") => Some(MotionEditMode::Fixed),
            Some("relative") => Some(MotionEditMode::Relative),
            _ => {
                self.loss(node, "Invalid motion pathEditMode");
                None
            }
        };
        let relative_angle = node.attr("rAng").and_then(|value| {
            value
                .parse()
                .map_err(|_| self.loss(node, "Invalid motion rAng"))
                .ok()
        });
        let mut motion = MotionPath {
            path,
            origin,
            vectors,
            rotation_center,
            relative_angle,
            edit_mode,
            point_types: node.attr("ptsTypes").map(str::to_owned),
        };
        if motion.path.is_none() {
            if origin == MotionOrigin::Parent {
                self.loss(node, "Parent motion without a path. Export projects parent coordinates through all enclosing groups to slide layout offsets");
            }
            if vectors.to.is_some() && vectors.by.is_some() {
                self.loss(
                    node,
                    "Motion has both to and by; generated paths use to instead of by",
                );
            }
        } else if origin == MotionOrigin::Layout
            && motion.path == super::animation::vector_line(vectors)
        {
            // A redundant line must not override subsequent vector edits.
            motion.path = None;
        }
        AnimationEffect::Motion(motion)
    }
    fn visit(&mut self, node: &Node, parent: Option<usize>) {
        let tag = node.name.as_str();
        if matches!(tag, "par" | "seq")
            && let Some(t) = node.child("cTn")
        {
            let ty = t.attr("nodeType");
            let depth = self.path.len();
            let mut current = parent;
            if matches!(ty, Some("clickEffect" | "withEffect" | "afterEffect"))
                || t.attr("presetID").is_some()
            {
                let trigger = match ty {
                    Some("withEffect") => AnimationTrigger::WithPrevious,
                    Some("afterEffect") => AnimationTrigger::AfterPrevious,
                    _ => AnimationTrigger::OnClick,
                };
                let timing = self.time(t);
                current = Some(self.out.len());
                self.out.push(Animation {
                    timing_path: self.path.clone(),
                    timing,
                    trigger,
                    order: self.out.len() as u32,
                    behaviors: vec![],
                });
            } else if !matches!(ty, Some("tmRoot" | "mainSeq")) {
                self.next += 1;
                let timing = self.time(t);
                let kind = match (tag, ty) {
                    ("seq", Some("interactiveSeq")) => {
                        if depth != 0 || parent.is_some() || timing.start.is_empty() {
                            self.loss(t, "Unusable interactive sequence or missing trigger");
                            return;
                        }
                        TimingGroupKind::Interactive {
                            restart: t.attr("restart").map(str::to_owned),
                            event_filter: t.attr("evtFilter").map(str::to_owned),
                        }
                    }
                    ("seq", _) => TimingGroupKind::Sequence,
                    _ => TimingGroupKind::Parallel,
                };
                self.path.push(TimingGroup {
                    index: self.next,
                    kind,
                    timing,
                });
            }
            for child in t.child("childTnLst").into_iter().flat_map(|n| &n.children) {
                self.visit(child, current);
            }
            self.path.truncate(depth);
            return;
        }
        match tag {
            "animEffect" | "animScale" | "animMotion" | "set" => {
                let Some(target_id) = node
                    .child("cBhvr")
                    .and_then(|n| n.child("tgtEl"))
                    .and_then(|n| n.desc("spTgt"))
                    .and_then(|n| n.attr("spid"))
                    .and_then(|v| self.ids.get(v))
                    .copied()
                else {
                    self.loss(node, "Missing animation target");
                    return;
                };
                if node.desc("pRg").is_some() {
                    self.loss(node, "Unsupported text range");
                }
                let filter = node.attr("filter").unwrap_or_default();
                let effect = match tag {
                    "animMotion" | "animScale" => {
                        let mut point = |key| {
                            let v = node.child(key)?;
                            let coordinate = |name| percent_units(v.attr(name)?);
                            match (coordinate("x"), coordinate("y")) {
                                (Some(x), Some(y)) => Some(AnimationPoint { x, y }),
                                _ => {
                                    self.loss(v, "Invalid animation vector");
                                    None
                                }
                            }
                        };
                        let vectors = AnimationVectors {
                            by: point("by"),
                            from: point("from"),
                            to: point("to"),
                        };
                        let rotation_center = point("rCtr");
                        let path = node
                            .attr("path")
                            .filter(|v| !v.trim().is_empty())
                            .map(str::to_owned);
                        if vectors.by.is_none()
                            && vectors.to.is_none()
                            && (tag == "animScale" || path.is_none())
                        {
                            self.loss(node, "Missing animation path or destination");
                            return;
                        }
                        if tag == "animScale" {
                            let zoom_contents = match node.attr("zoomContents") {
                                Some("1" | "true") => Some(true),
                                Some("0" | "false") => Some(false),
                                None => None,
                                _ => {
                                    self.loss(node, "Invalid zoomContents");
                                    None
                                }
                            };
                            AnimationEffect::Scale {
                                vectors,
                                zoom_contents,
                            }
                        } else {
                            self.motion(node, path, vectors, rotation_center)
                        }
                    }
                    "set" => match node
                        .child("to")
                        .and_then(|n| n.child("strVal"))
                        .and_then(|v| v.attr("val"))
                    {
                        Some("visible") => AnimationEffect::Visibility(true),
                        Some("hidden") => AnimationEffect::Visibility(false),
                        _ => {
                            self.loss(node, "Unsupported set value");
                            return;
                        }
                    },
                    _ if node.attr("transition") == Some("out") => AnimationEffect::Disappear,
                    _ if filter.contains("fade") => AnimationEffect::Fade,
                    _ if filter.contains("zoom") => AnimationEffect::Zoom,
                    _ if filter.contains("fly") || filter.contains("slide") => {
                        AnimationEffect::FlyIn
                    }
                    _ if filter.contains("pulse") => AnimationEffect::Pulse,
                    _ if filter == "appear" => AnimationEffect::Appear,
                    _ => {
                        self.loss(node, "Unsupported animation approximated");
                        AnimationEffect::Appear
                    }
                };
                let timing = node
                    .child("cBhvr")
                    .and_then(|n| n.child("cTn"))
                    .map(|t| self.time(t))
                    .unwrap_or_default();
                let timing_path = parent
                    .map(|i| self.path[self.out[i].timing_path.len()..].to_vec())
                    .unwrap_or_default();
                let behavior = AnimationBehavior {
                    timing_path,
                    target_id,
                    effect,
                    timing,
                };
                if let Some(index) = parent {
                    self.out[index].behaviors.push(behavior);
                } else {
                    self.out.push(Animation {
                        timing_path: self.path.clone(),
                        timing: NodeTiming::default(),
                        trigger: AnimationTrigger::OnClick,
                        order: self.out.len() as u32,
                        behaviors: vec![behavior],
                    });
                }
            }
            "anim" | "animRot" | "animClr" | "cmd" | "audio" | "video" => {
                self.loss(node, "Unsupported timing node")
            }
            _ => {
                for child in &node.children {
                    self.visit(child, parent);
                }
            }
        }
    }
}
#[path = "pptx_background_import.rs"]
mod background_import;
use background_import::read_background;

pub(super) fn import(
    archive: &mut Archive<'_>,
    presentation: &Node,
    links: &xml::Links,
    paths: &[(u32, String)],
    title: String,
    sections: Vec<SlideSection>,
) -> Result<Presentation, String> {
    let mut result = Presentation::new(title);
    result.slides.clear();
    result.sections = sections;
    if let Some(size) = presentation.child("sldSz") {
        result.metadata.slide_width = (size.num("cx").unwrap_or(18288000.0) / EMU) as f32;
        result.metadata.slide_height = (size.num("cy").unwrap_or(10287000.0) / EMU) as f32;
    }
    if ![result.metadata.slide_width, result.metadata.slide_height]
        .iter()
        .all(|n| n.is_finite() && *n > 0.0 && *n <= 100_000.0)
    {
        return Err("Unsupported presentation page dimensions".into());
    }
    result.metadata.pptx_import_revision = 3;
    let mut budget = ImportBudget {
        media: MediaImporter::new(result.metadata.slide_width, result.metadata.slide_height),
        workbook: crate::ooxml::MAX_TOTAL_BYTES,
        points: syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / 200,
    };
    let mut templates =
        templates::Templates::read(archive, presentation, links, &mut result, &mut budget)?;
    for (page, (slide_id, path)) in paths.iter().enumerate() {
        let root = xml::part(archive, path)?;
        if root.name != "sld" {
            return Err(format!("Expected a slide at {path}"));
        }
        let rels = xml::relationships(archive, path)?;
        let templates::Layers {
            layout_id,
            layout,
            master,
            mut theme,
            theme_part,
        } = templates.layers(archive, &rels, &mut result, &mut budget)?;
        let color_map = read_override(&root)?;
        let linked = layout_id.and_then(|id| {
            result
                .masters
                .iter()
                .find_map(|m| Some((m, m.layouts.iter().find(|l| l.id == id)?)))
        });
        theme.mapping =
            linked.map_or_else(|| color_map.standalone(), |(m, l)| m.colors(l, color_map));
        let mut slide = Slide::new(SlideLayout::from_pptx(
            layout.and_then(|n| n.attr("type")).unwrap_or("blank"),
        ));
        slide.color_map = color_map;
        slide.layout_id = layout_id;
        slide.pptx_id = Some(*slide_id);
        slide.background = read_background(
            archive,
            &root,
            &rels,
            &theme,
            theme_part.as_deref(),
            &mut result.metadata.import_warnings,
            &mut budget.media,
        )?;
        slide.hide_master_shapes = root.flag("showMasterSp") == Some(false);
        let tree = root
            .desc("spTree")
            .ok_or("Presentation slide has no shape tree")?;
        let mut context = Context {
            archive,
            rels: &rels,
            presentation_theme: theme.presentation(),
            theme,
            cascade: linked.map(|(m, l)| TextCascade::new(m, l, &result.theme, color_map)),
            placeholders: Placeholders::new(layout, master),
            warnings: &mut result.metadata.import_warnings,
            ids: BTreeMap::new(),
            budget: &mut budget,
        };
        slide.elements = context.objects(tree);
        if let Some(timing) = root.desc("timing") {
            warn(
                context.warnings,
                "Representable animation timing is preserved for export; the editing canvas does not play the full PowerPoint animation timeline.",
            );
            Timeline {
                page: page + 1,
                ids: &context.ids,
                out: &mut slide.animations,
                warnings: context.warnings,
                path: vec![],
                next: 0,
            }
            .visit(timing, None);
            slide.animations.retain(|a| !a.behaviors.is_empty());
            if slide.animations.is_empty() {
                warn(
                    context.warnings,
                    "Slide animation timing is outside the supported subset; use the original for its exact playback.",
                );
            }
        }
        slide.transition = super::transition::read(&root, context.warnings, |rid, warnings| {
            let rel = rels.get(rid)?;
            if !matches!(
                rel.kind.as_str(),
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/audio"
                    | "http://purl.oclc.org/ooxml/officeDocument/relationships/audio"
            ) || !rel.target.to_ascii_lowercase().ends_with(".wav")
            {
                return None;
            }
            media(context.archive, rel, warnings, &mut context.budget.media)
        });
        if let Some(notes) = rels
            .values()
            .find(|r| r.kind.ends_with("/notesSlide") && !r.external)
            && let Some(notes) = xml::optional(context.archive, &notes.target)?
        {
            slide.notes = super::notes::read(&notes);
        }
        if !root.descendants("oleObj").is_empty() || !root.descendants("custDataLst").is_empty() {
            warn(
                context.warnings,
                "Embedded OLE/custom application content is not editable in this model; download the original to preserve it.",
            );
        }
        result.slides.push(slide);
    }
    result.pptx_slide_ids()?;
    Ok(result)
}

#[cfg(test)]
#[path = "pptx_text_background_tests.rs"]
mod text_background_tests;
