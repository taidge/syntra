use super::super::TILE_ANCHORS;
use super::*;
fn fixed(node: &Node, key: &str) -> Result<i32, String> {
    let n = node
        .attr(key)
        .and_then(percentage)
        .ok_or("Invalid background percentage")?;
    i32::try_from((n * 100000.).round() as i64)
        .map_err(|_| "Background percentage out of range".into())
}
fn offsets(node: &Node) -> Result<RelativeRect, String> {
    let edge = |key| {
        if node.attr(key).is_some() {
            fixed(node, key)
        } else {
            Ok(0)
        }
    };
    Ok(RelativeRect {
        l: edge("l")?,
        t: edge("t")?,
        r: edge("r")?,
        b: edge("b")?,
    })
}
fn read_flip(node: &Node) -> Result<TileFlip, String> {
    match node.attr("flip").unwrap_or("none") {
        "none" => Ok(TileFlip::None),
        "x" => Ok(TileFlip::X),
        "y" => Ok(TileFlip::Y),
        "xy" => Ok(TileFlip::XY),
        _ => Err("Unknown background tile flip".into()),
    }
}

fn read_image_fill(
    node: &Node,
    blip: &Node,
    media: ImportedMedia,
    warnings: &mut Vec<String>,
) -> Result<Background, String> {
    let mut dpi = node
        .attr("dpi")
        .unwrap_or("0")
        .parse::<u32>()
        .map_err(|_| "Invalid background DPI")?;
    let source = node
        .child("srcRect")
        .map(offsets)
        .transpose()?
        .unwrap_or_default();
    let placement = if let Some(tile) = node.child("tile") {
        if node.child("stretch").is_some() {
            return Err("Conflicting background image modes".into());
        }
        let Some(size) = media.bitmap else {
            warn(
                warnings,
                "Background tile requires an image with known dimensions. The original retains the source image.",
            );
            return Ok(Background::None);
        };
        let origin = tile.attr("algn").unwrap_or("tl");
        let anchor = TILE_ANCHORS
            .iter()
            .find(|(key, _)| *key == origin)
            .ok_or("Invalid background tile alignment")?
            .1;
        let offset = |key| {
            tile.attr(key)
                .unwrap_or("0")
                .parse::<i64>()
                .map_err(|_| "Invalid background tile offset")
        };
        // Resolve intrinsic density once. Image optimization can both downsample
        // and remove DPI metadata. Compensate each axis against the stored bitmap.
        let density = if dpi == 0 { size.dpi } else { [dpi, dpi] };
        // Prefer the actual output resolution when the source did not
        // specify a DPI. Encode any lost density in the physical tile scales.
        if dpi == 0 {
            dpi = size.stored_dpi;
        }
        let scale = |key, axis: usize| -> Result<u32, String> {
            let amount = if tile.attr(key).is_some() {
                fixed(tile, key)?
            } else {
                100000
            };
            if amount <= 0 || size.stored[axis] == 0 {
                return Err("Invalid background image tile scale".into());
            }
            let corrected = f64::from(amount) * f64::from(size.original[axis]) * f64::from(dpi)
                / (f64::from(size.stored[axis]) * f64::from(density[axis]));
            Ok(corrected.round() as u32)
        };
        ImagePlacement::Tile(ImageTile {
            pixels: size.stored,
            anchor,
            offset: [offset("tx")?, offset("ty")?],
            scale: [scale("sx", 0)?, scale("sy", 1)?],
            flip: read_flip(tile)?,
        })
    } else {
        let rect = node
            .child("stretch")
            .and_then(|n| n.child("fillRect"))
            .map(offsets)
            .transpose()?
            .unwrap_or_default();
        ImagePlacement::Stretch(rect)
    };
    let fill = ImageFill {
        url: media.url,
        source,
        dpi,
        placement,
        alpha_modifiers: picture_alpha(Some(blip), &"background", warnings),
    };
    fill.validate()?;
    Ok(Background::Image(fill))
}

fn read_gradient(fill: &Node, theme: &Theme) -> Result<GradientFill, String> {
    let mut stops = Vec::new();
    for node in fill.descendants("gs") {
        let position = fixed(node, "pos")?
            .try_into()
            .map_err(|_| "Negative gradient position")?;
        let color = node
            .children
            .iter()
            .find_map(|c| paint(c, theme))
            .ok_or("Unsupported gradient stop color")?;
        stops.push(GradientStop { position, color });
    }
    let geometry = if let Some(node) = fill.child("path") {
        let path = match node.attr("path").unwrap_or("shape") {
            "circle" => GradientPath::Circle,
            "rect" => GradientPath::Rect,
            "shape" => GradientPath::Shape,
            _ => return Err("Unknown gradient path".into()),
        };
        GradientGeometry::Path {
            path,
            focus: node.child("fillToRect").map(offsets).transpose()?,
        }
    } else {
        let lin = fill.child("lin");
        GradientGeometry::Linear {
            angle: lin
                .and_then(|n| n.num("ang"))
                .unwrap_or(0.)
                .round()
                .rem_euclid(21600000.) as u32,
            scaled: lin.and_then(|n| n.flag("scaled")).unwrap_or(true),
        }
    };
    let tile = fill.child("tileRect").map(offsets).transpose()?;
    let flip = read_flip(fill)?;
    let gradient = GradientFill {
        stops,
        geometry,
        tile,
        flip,
    };
    gradient.validate()?;
    Ok(gradient)
}

fn read_pattern(node: &Node, theme: &Theme) -> Option<PatternFill> {
    let mut fill = PatternFill {
        preset: node.attr("prst").map(str::to_owned),
        ..Default::default()
    };
    for tag in &node.children {
        let slot = match tag.name.as_str() {
            "fgClr" if fill.background.is_none() => &mut fill.foreground,
            "bgClr" => &mut fill.background,
            _ => return None,
        };
        // Only absent colors default. Never hide an unrecognized declaration.
        let [value] = tag.children.as_slice() else {
            return None;
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(paint(value, theme)?);
    }
    fill.validate().ok()?;
    Some(fill)
}

pub(super) fn read_background(
    archive: &mut Archive<'_>,
    root: &Node,
    rels: &BTreeMap<String, Relationship>,
    theme: &Theme,
    theme_part: Option<&str>,
    warnings: &mut Vec<String>,
    importer: &mut MediaImporter,
) -> Result<Background, String> {
    let Some(bg) = root.child("cSld").and_then(|c| c.child("bg")) else {
        return Ok(Background::Inherit);
    };
    let resolved = theme_background(bg, theme);
    let (fill, colors) = resolved
        .as_ref()
        .map(|(node, t)| (node, t))
        .unwrap_or((bg, theme));
    if let Some(node) = fill.desc("blipFill")
        && let Some(blip) = node.child("blip")
    {
        let theme_links = if resolved.is_some() {
            theme_part
                .map(|p| xml::relationships(archive, p))
                .transpose()?
        } else {
            None
        };
        let links = theme_links.as_ref().unwrap_or(rels);
        let link = blip
            .attr("r:embed")
            .or_else(|| blip.attr("r:link"))
            .and_then(|id| links.get(id));
        if let Some(link) = link {
            if let Some(media) = read_media(archive, link, warnings, importer) {
                return read_image_fill(node, blip, media, warnings);
            }
        } else {
            warn(
                warnings,
                "Background image relationship is missing; the original retains the image.",
            );
        }
        return Ok(Background::None);
    }
    if let Some(value) = fill.desc("solidFill").and_then(|n| paint(n, colors)) {
        return Ok(Background::Solid(value));
    }
    if let Some(node) = fill.desc("pattFill") {
        if let Some(pattern) = read_pattern(node, colors) {
            warn(
                warnings,
                "Slide background pattern spacing is approximate. The PPTX retains the preset and colors.",
            );
            return Ok(Background::Pattern(pattern));
        }
        warn(
            warnings,
            "Unsupported background pattern omitted. Download the original for the exact background.",
        );
        return Ok(Background::None);
    }
    if let Some(gradient) = fill.desc("gradFill") {
        return read_gradient(gradient, colors).map(Background::Gradient);
    }
    if fill.desc("noFill").is_none() {
        warn(
            warnings,
            "Unsupported background fill omitted. Download the original for the exact background.",
        );
    }
    Ok(Background::None)
}
