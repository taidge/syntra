//! PPTX export and import for Slides presentations.
//!
//! Converts a [`Presentation`] into a `.pptx` byte vector (ZIP archive with
//! Open XML) and parses a `.pptx` byte slice back into a [`Presentation`].

use std::collections::HashMap;
#[cfg(test)]
use std::io::Cursor;
#[cfg(test)]
use std::io::Read;
use std::io::Write;

use crate::ooxml_import as opc;
use crate::package::PackageWriter;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use syntra_doc_engine::slides::{
    ColorMap, ColorOverride, DrawingColor, ElementGroup, Flip, Presentation, PresentationTheme,
    RunSource, Shape, ShapeType, Slide, SlideChart, SlideColor, SlideElement, SlideImage,
    SlideRect, SlideTable, SlideTextLayout, SlideTextRun, SlideVideo, THEME_SLOTS,
    TableCellBorders, TextBox, TextBoxRole, TextCascade, TextLevels, TextStyle, is_scheme_color,
};
use uuid::Uuid;
#[cfg(test)]
use zip::ZipArchive;

#[path = "chart.rs"]
pub(crate) mod chart;
#[path = "pptx_import.rs"]
pub(crate) mod external_import;
#[path = "pptx_layout.rs"]
mod layout_export;
#[path = "pptx_notes.rs"]
mod notes;
#[path = "pptx_sections.rs"]
mod sections;
#[path = "pptx_table.rs"]
mod table_export;

const MAX_MEDIA_BYTES: usize = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES * 3 / 4;

#[derive(Clone)]
struct MediaPart {
    relationship_id: String,
    target: String,
    external: bool,
}

/// Media bytes belong to the package. Positions, crops and alpha belong to
/// individual objects and never enter the key. Borrowing avoids another copy
/// of each data URL (including shared slide backgrounds).
#[derive(Default)]
struct MediaPool<'a> {
    targets: HashMap<&'a str, String>,
    parts: Vec<(String, Vec<u8>)>,
}

impl<'a> MediaPool<'a> {
    fn embedded(&mut self, url: &'a str, kind: &str) -> Option<String> {
        if let Some(target) = self.targets.get(url) {
            return Some(target.clone());
        }
        let (extension, bytes) = decode_data_url(url)?;
        let name = format!("{kind}{}.{extension}", self.parts.len() + 1);
        let target = format!("../media/{name}");
        self.parts.push((name, bytes));
        self.targets.insert(url, target.clone());
        Some(target)
    }

    fn link(&mut self, url: &'a str, kind: &str, next: &mut usize) -> Option<MediaPart> {
        let external = url.starts_with("https://") || url.starts_with("http://");
        let target = if external {
            url.to_owned()
        } else {
            self.embedded(url, kind)?
        };
        *next += 1;
        Some(MediaPart {
            relationship_id: format!("rId{next}"),
            target,
            external,
        })
    }
}

#[derive(Default)]
struct SlideResources<'a> {
    cascade: Option<TextCascade<'a>>,
    images: HashMap<Uuid, MediaPart>,
    videos: HashMap<Uuid, MediaPart>,
    charts: HashMap<Uuid, (String, usize)>,
    links: HashMap<String, String>,
    background: Option<MediaPart>,
    sound: Option<MediaPart>,
    layout: usize,
    inherited: std::collections::HashSet<Uuid>,
    slots: HashMap<Uuid, syntra_doc_engine::slides::Placeholder>,
}

// Promote before multiplying so large, whole-pixel frames retain every EMU.
fn emu(pixels: impl Into<f64>) -> i64 {
    (pixels.into() * 9525.).round() as i64
}

/// Convert a [`Presentation`] to a `.pptx` byte vector (ZIP archive with Open XML).
pub fn presentation_to_pptx(pres: &Presentation) -> Result<Vec<u8>, String> {
    table_export::validate_tables(pres)?;
    crate::ooxml_import::model_budget(pres)?;
    let mut zip = PackageWriter::new();
    let to_emu = |pixels: f32| -> Result<i64, String> {
        if !pixels.is_finite() || pixels <= 0.0 || pixels > 100_000.0 {
            return Err("Unsupported presentation page dimensions".into());
        }
        Ok(emu(pixels))
    };
    let slide_width = to_emu(pres.metadata.slide_width)?;
    let slide_height = to_emu(pres.metadata.slide_height)?;

    let mut pool = MediaPool::default();
    let mut chart_index = 0usize;
    let mut resources: Vec<SlideResources> = pres
        .slides
        .iter()
        .map(|slide| {
            let mut resources = collect_resources(
                &slide.elements,
                &slide.background,
                &mut pool,
                &mut chart_index,
            );
            if let Some(syntra_doc_engine::slides::TransitionSound::Start { url, .. }) =
                slide.transition.as_ref().and_then(|t| t.sound.as_ref())
            {
                if !url.starts_with("data:audio/wav;base64,") {
                    return Err("Transition sound must be embedded WAV audio".into());
                }
                resources.sound = Some(MediaPart {
                    relationship_id: transition::SOUND_ID.into(),
                    target: pool
                        .embedded(url, "audio")
                        .ok_or("Invalid transition WAV data")?,
                    external: false,
                });
            }
            Ok::<_, String>(resources)
        })
        .collect::<Result<_, _>>()?;

    let layouts = layout_export::collect(pres, &mut resources)?;
    layout_export::write_layouts(&mut zip, pres, &layouts, &mut pool, &mut chart_index)?;

    let mut ct = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Default Extension="jpg" ContentType="image/jpeg"/>
  <Default Extension="jpeg" ContentType="image/jpeg"/>
  <Default Extension="gif" ContentType="image/gif"/>
  <Default Extension="webm" ContentType="video/webm"/>
  <Default Extension="ogv" ContentType="video/ogg"/>
  <Default Extension="webp" ContentType="image/webp"/>
  <Default Extension="bmp" ContentType="image/bmp"/>
  <Default Extension="xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/>
  <Default Extension="mp4" ContentType="video/mp4"/>

  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>"#,
    );
    if resources.iter().any(|r| r.sound.is_some()) {
        ct.push_str(r#"<Default Extension="wav" ContentType="audio/wav"/>"#);
    }
    for i in 1..=layouts.masters.len() {
        ct.push_str(&format!(r#"  <Override PartName="/ppt/theme/theme{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
"#));
    }
    for i in 1..=layouts.parts.len() {
        ct.push_str(&format!(r#"<Override PartName="/ppt/slideLayouts/slideLayout{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>"#));
    }
    let has_notes = pres.slides.iter().any(|s| !s.notes.is_empty());
    if has_notes {
        ct.push_str(r#"<Override PartName="/ppt/notesMasters/notesMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml"/>"#);
    }
    for (i, slide) in pres.slides.iter().enumerate() {
        ct.push_str(&format!(
            "\n  <Override PartName=\"/ppt/slides/slide{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>",
            i + 1
        ));
        if !slide.notes.is_empty() {
            ct.push_str(&format!(
                "\n  <Override PartName=\"/ppt/notesSlides/notesSlide{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml\"/>",
                i + 1
            ));
        }
    }
    for chart_number in 1..=chart_index {
        ct.push_str(&format!(
            "\n  <Override PartName=\"/ppt/charts/chart{chart_number}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\"/>"
        ));
    }
    zip.manifest(&ct, crate::package::Document::Slides(pres))?;

    if has_notes {
        notes::write_master(&mut zip)?;
    }

    // ppt/_rels/presentation.xml.rels
    zip.start_file("ppt/_rels/presentation.xml.rels")?;
    let mut rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (i, _) in pres.slides.iter().enumerate() {
        rels.push_str(&format!(
            "\n  <Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{}.xml\"/>",
            i + 1,
            i + 1
        ));
    }
    let mut master_ids = String::new();
    for (index, id) in layouts.masters.iter().enumerate() {
        let i = index + 1;
        master_ids.push_str(&format!(
            r#"<p:sldMasterId id="{id}" r:id="rIdMaster{i}"/>"#
        ));
        rels.push_str(&format!(r#"<Relationship Id="rIdMaster{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster{i}.xml"/>"#));
    }
    if has_notes {
        rels.push_str(r#"<Relationship Id="rIdNotesMaster" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster" Target="notesMasters/notesMaster1.xml"/>"#);
    }
    rels.push_str("\n</Relationships>");
    write!(zip, "{}", rels).map_err(|e| e.to_string())?;

    // ppt/presentation.xml
    zip.start_file("ppt/presentation.xml")?;
    let mut p = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst>{master_ids}</p:sldMasterIdLst>
"#,
    );
    if has_notes {
        p.push_str(
            r#"<p:notesMasterIdLst><p:notesMasterId r:id="rIdNotesMaster"/></p:notesMasterIdLst>"#,
        );
    }
    p.push_str("<p:sldIdLst>");
    let page_ids = pres.pptx_slide_ids()?;
    for (i, id) in page_ids.iter().enumerate() {
        p.push_str(&format!(
            "\n    <p:sldId id=\"{}\" r:id=\"rId{}\"/>",
            id,
            i + 1
        ));
    }
    p.push_str(&format!("\n  </p:sldIdLst>\n  <p:sldSz cx=\"{slide_width}\" cy=\"{slide_height}\" type=\"custom\"/>\n  <p:notesSz cx=\"6858000\" cy=\"9144000\"/>\n"));
    sections::write(&mut p, &pres.sections, &page_ids);
    p.push_str("</p:presentation>");
    write!(zip, "{}", p).map_err(|e| e.to_string())?;

    // ppt/slides/slide{N}.xml
    for (i, (slide, slide_resources)) in pres.slides.iter().zip(resources.iter()).enumerate() {
        zip.start_file(format!("ppt/slides/_rels/slide{}.xml.rels", i + 1))?;
        write!(
            zip,
            "{}",
            slide_relationships_xml(slide_resources, !slide.notes.is_empty(), i + 1)
        )
        .map_err(|e| e.to_string())?;

        zip.start_file(format!("ppt/slides/slide{}.xml", i + 1))?;
        let xml = slide_to_xml(slide, slide_resources, &pres.metadata)?;
        if xml.len() as u64 > crate::ooxml::MAX_PART_BYTES {
            return Err("Native slide XML exceeds the Office part expansion budget".into());
        }
        write!(zip, "{}", xml).map_err(|e| e.to_string())?;

        if !slide.notes.is_empty() {
            notes::write_slide(&mut zip, i + 1, &slide.notes)?;
        }
    }

    for (name, bytes) in pool.parts {
        zip.start_file(format!("ppt/media/{name}"))?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    for (slide, slide_resources) in pres.slides.iter().zip(resources.iter()) {
        write_chart_parts(&mut zip, &slide.elements, slide_resources)?;
    }

    zip.finish()
}

fn decode_data_url(url: &str) -> Option<(&'static str, Vec<u8>)> {
    let (metadata, encoded) = url.strip_prefix("data:")?.split_once(',')?;
    if !metadata.ends_with(";base64") {
        return None;
    }
    let extension = match metadata
        .trim_end_matches(";base64")
        .to_ascii_lowercase()
        .as_str()
    {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "audio/wav" => "wav",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/ogg" => "ogv",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        _ => return None,
    };
    let bytes = BASE64.decode(encoded).ok()?;
    if extension == "wav" && !transition::wave(&bytes) {
        return None;
    }
    (!bytes.is_empty() && bytes.len() <= MAX_MEDIA_BYTES).then_some((extension, bytes))
}

fn collect_resources<'a>(
    elements: &'a [SlideElement],
    background: &'a syntra_doc_engine::slides::Background,
    pool: &mut MediaPool<'a>,
    chart_index: &mut usize,
) -> SlideResources<'a> {
    fn visit<'a>(
        elements: &'a [SlideElement],
        resources: &mut SlideResources,
        relationship_index: &mut usize,
        pool: &mut MediaPool<'a>,
        chart_index: &mut usize,
    ) {
        for element in elements {
            let runs: Vec<&SlideTextRun> = match element {
                SlideElement::TextBox(t) => t.content.iter().collect(),
                SlideElement::Shape(s) => s.text.iter().flatten().collect(),
                SlideElement::Table(t) => t.cells.iter().flat_map(|c| &c.content).collect(),
                _ => Vec::new(),
            };
            for run in runs {
                if let Some(url) = run
                    .link
                    .as_ref()
                    .filter(|url| crate::ooxml_import::safe_url(url))
                    && !resources.links.contains_key(url)
                {
                    *relationship_index += 1;
                    resources
                        .links
                        .insert(url.clone(), format!("rId{relationship_index}"));
                }
            }
            match element {
                SlideElement::Image(image) => {
                    if let Some(part) = pool.link(&image.url, "image", relationship_index) {
                        resources.images.insert(image.id, part);
                    }
                }
                SlideElement::Video(video) => {
                    if let Some(poster) = &video.poster
                        && let Some(part) = pool.link(poster, "image", relationship_index)
                    {
                        resources.images.insert(video.id, part);
                    }
                    if let Some(part) = pool.link(&video.url, "video", relationship_index) {
                        resources.videos.insert(video.id, part);
                    }
                }
                SlideElement::Chart(chart) => {
                    *relationship_index += 1;
                    *chart_index += 1;
                    resources
                        .charts
                        .insert(chart.id, (format!("rId{relationship_index}"), *chart_index));
                }
                SlideElement::Group(group) => visit(
                    &group.elements,
                    resources,
                    relationship_index,
                    pool,
                    chart_index,
                ),
                SlideElement::TextBox(_) | SlideElement::Shape(_) | SlideElement::Table(_) => {}
            }
        }
    }

    let mut resources = SlideResources::default();
    let mut relationship_index = 0usize;
    visit(
        elements,
        &mut resources,
        &mut relationship_index,
        pool,
        chart_index,
    );
    if let syntra_doc_engine::slides::Background::Image(fill) = background {
        resources.background = pool.link(&fill.url, "image", &mut relationship_index);
    }
    resources
}

fn media_relationship(xml: &mut String, kind: &str, media: &MediaPart) {
    let mode = if media.external {
        r#" TargetMode="External""#
    } else {
        ""
    };
    if kind == "video" && !media.external {
        xml.push_str(&format!(r#"<Relationship Id="{}Media" Type="http://schemas.microsoft.com/office/2007/relationships/media" Target="{}"/>"#, media.relationship_id,escape_xml(&media.target)));
    }
    xml.push_str(&format!(r#"<Relationship Id="{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{}"{mode}/>"#, media.relationship_id,escape_xml(&media.target)));
}

fn drawing_relationships(xml: &mut String, resources: &SlideResources) {
    for (kind, media) in resources
        .images
        .values()
        .chain(resources.background.iter())
        .map(|m| ("image", m))
        .chain(resources.videos.values().map(|m| ("video", m)))
    {
        media_relationship(xml, kind, media);
    }
    for (relationship_id, chart_number) in resources.charts.values() {
        xml.push_str(&format!(
            "<Relationship Id=\"{relationship_id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart\" Target=\"../charts/chart{chart_number}.xml\"/>"
        ));
    }
    for (url, id) in &resources.links {
        xml.push_str(&format!("<Relationship Id=\"{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",escape_xml(id),escape_xml(url)));
    }
}

fn slide_relationships_xml(
    resources: &SlideResources,
    has_notes: bool,
    slide_number: usize,
) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    xml.push_str(&format!(r#"<Relationship Id="rIdLayout" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout{}.xml"/>"#,resources.layout));
    drawing_relationships(&mut xml, resources);
    if let Some(sound) = &resources.sound {
        media_relationship(&mut xml, "audio", sound);
    }
    if has_notes {
        xml.push_str(&format!(
            "<Relationship Id=\"rIdNotes\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide\" Target=\"../notesSlides/notesSlide{slide_number}.xml\"/>"
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

fn color_xml(value: &SlideColor) -> String {
    match value {
        SlideColor::Plain(value) => plain_color_xml(value),
        SlideColor::Adjusted { scheme, transforms } if value.valid() => {
            let mut xml = format!(r#"<a:schemeClr val="{scheme}">"#);
            for op in transforms {
                let (name, v) = op.parts();
                xml.push_str(&format!(r#"<a:{name} val="{v}"/>"#));
            }
            xml.push_str("</a:schemeClr>");
            xml
        }
        _ => plain_color_xml("#000000"),
    }
}

fn plain_color_xml(value: &str) -> String {
    if is_scheme_color(value) {
        return format!(r#"<a:schemeClr val="{value}"/>"#);
    }

    let Some(color) = DrawingColor::from_css(value) else {
        return format!(
            r#"<a:srgbClr val="{}"/>"#,
            escape_xml(value.trim_start_matches('#'))
        );
    };
    let rgb = color.hex();
    if color.alpha == DrawingColor::OPAQUE {
        format!(r#"<a:srgbClr val="{rgb}"/>"#)
    } else {
        format!(
            r#"<a:srgbClr val="{rgb}"><a:alpha val="{}"/></a:srgbClr>"#,
            color.alpha
        )
    }
}

fn solid_fill_xml(value: &SlideColor) -> String {
    format!("<a:solidFill>{}</a:solidFill>", color_xml(value))
}

fn color_attrs(map: ColorMap) -> String {
    map.entries()
        .map(|(role, slot)| format!(r#" {role}="{slot}""#))
        .collect()
}

fn color_override_xml(map: ColorOverride) -> String {
    let child = match map {
        ColorOverride::Inherit => return String::new(),
        ColorOverride::Master => "<a:masterClrMapping/>".to_owned(),
        ColorOverride::Override(map) => format!("<a:overrideClrMapping{}/>", color_attrs(map)),
    };
    format!("<p:clrMapOvr>{child}</p:clrMapOvr>")
}

fn theme_xml(theme: &PresentationTheme) -> String {
    let palette: String = THEME_SLOTS
        .into_iter()
        .zip(theme.palette())
        .map(|(name, value)| format!("<a:{name}>{}</a:{name}>", plain_color_xml(value)))
        .collect();
    let fonts = format!(
        r#"<a:majorFont><a:latin typeface="{}"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="{}"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont>"#,
        escape_xml(&theme.heading_font),
        escape_xml(&theme.body_font)
    );
    crate::drawing_theme::xml(&escape_xml(&theme.name), &palette, &fonts)
}

fn visibility(hidden: bool) -> &'static str {
    if hidden { r#" showMasterSp="0""# } else { "" }
}

fn slide_to_xml(
    slide: &Slide,
    resources: &SlideResources,
    page: &syntra_doc_engine::slides::PresentationMetadata,
) -> Result<String, String> {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld{} xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
<p:cSld>"#,
        visibility(slide.hide_master_shapes),
    );
    background_to_xml(&slide.background, resources.background.as_ref(), &mut xml);
    xml.push_str(
        r#"<p:spTree>
<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
<p:grpSpPr/>"#,
    );

    let mut next_id = 2u32;
    let mut shape_ids = HashMap::new();
    for element in &slide.elements {
        element_to_xml(element, resources, &mut next_id, &mut shape_ids, &mut xml)?;
    }

    xml.push_str("</p:spTree></p:cSld>");
    xml.push_str(&color_override_xml(slide.color_map));
    if let Some(t) = &slide.transition {
        transition::write(t, &mut xml);
    }
    animation::write(slide, page, &shape_ids, &mut xml)?;
    xml.push_str("</p:sld>");
    Ok(xml)
}

fn element_to_xml(
    element: &SlideElement,
    resources: &SlideResources,
    next_id: &mut u32,
    shape_ids: &mut HashMap<Uuid, u32>,
    xml: &mut String,
) -> Result<(), String> {
    let sp_id = *next_id;
    *next_id = next_id.saturating_add(1);
    shape_ids.insert(element.id(), sp_id);
    match element {
        SlideElement::TextBox(value) => text_box_to_xml(value, sp_id, resources, xml),
        SlideElement::Shape(value) => shape_to_xml(value, sp_id, resources, xml),
        SlideElement::Image(value) => {
            image_to_xml(value, resources.images.get(&value.id), sp_id, xml)
        }
        SlideElement::Chart(value) => {
            chart_to_xml(value, resources.charts.get(&value.id), sp_id, xml)
        }
        SlideElement::Table(value) => table_export::table_to_xml(value, sp_id, resources, xml)?,
        SlideElement::Video(value) => video_to_xml(value, resources, sp_id, xml),
        SlideElement::Group(value) => {
            group_to_xml(value, resources, sp_id, next_id, shape_ids, xml)?
        }
    }
    Ok(())
}

/// Map an internal [`ShapeType`] to an OOXML preset geometry name.
fn shape_preset(shape_type: ShapeType) -> &'static str {
    match shape_type {
        ShapeType::Rectangle => "rect",
        ShapeType::RoundedRectangle => "roundRect",
        ShapeType::Circle | ShapeType::Ellipse => "ellipse",
        ShapeType::Triangle => "triangle",
        ShapeType::Arrow => "rightArrow",
        ShapeType::Star => "star5",
        ShapeType::Diamond => "diamond",
        ShapeType::Pentagon => "pentagon",
        ShapeType::Hexagon => "hexagon",
        ShapeType::Line => "line",
        ShapeType::CurvedLine => "curvedConnector3",
    }
}

fn slide_border_to_xml(border: Option<&syntra_doc_engine::slides::SlideBorder>, xml: &mut String) {
    if let Some(border) = border {
        xml.push_str(&format!(
            "<a:ln w=\"{}\"><a:solidFill>{}</a:solidFill></a:ln>",
            emu(border.width),
            color_xml(&border.color)
        ));
    }
}
fn shape_to_xml(shape: &Shape, sp_id: u32, resources: &SlideResources, xml: &mut String) {
    let flip = flip_attributes(shape.flip);
    let rotation = (shape.rotation * 60000.0).round() as i64;
    let x_emu = emu(shape.x);
    let y_emu = emu(shape.y);
    let w_emu = emu(shape.width);
    let h_emu = emu(shape.height);
    let prst = shape_preset(shape.shape_type);

    xml.push_str(&format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{sp_id}\" name=\"Shape {sp_id}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>"
    ));
    xml.push_str(&format!(
        "<p:spPr><a:xfrm rot=\"{rotation}\"{flip}><a:off x=\"{x_emu}\" y=\"{y_emu}\"/><a:ext cx=\"{w_emu}\" cy=\"{h_emu}\"/></a:xfrm><a:prstGeom prst=\"{prst}\"><a:avLst/></a:prstGeom>"
    ));
    if let Some(ref fill) = shape.fill_color {
        xml.push_str(&solid_fill_xml(fill));
    }
    slide_border_to_xml(shape.border.as_ref(), xml);
    xml.push_str("</p:spPr>");
    if let Some(runs) = &shape.text {
        table_export::text_body_to_xml(
            runs,
            shape.text_layout.as_ref(),
            0.,
            "p:txBody",
            None,
            resources,
            xml,
        );
    }
    xml.push_str("</p:sp>");
}

fn image_to_xml(img: &SlideImage, media: Option<&MediaPart>, sp_id: u32, xml: &mut String) {
    let Some(media) = media else {
        placeholder_box_to_xml(
            img.x,
            img.y,
            img.width,
            img.height,
            &format!("[Image: {}]", img.alt_text),
            sp_id,
            xml,
        );
        return;
    };
    let x = emu(img.x);
    let y = emu(img.y);
    let width = emu(img.width.max(1.0));
    let height = emu(img.height.max(1.0));
    xml.push_str(&format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{sp_id}" name="Image {sp_id}" descr="{}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>"#,
        escape_xml(&img.alt_text)
    ));
    picture_fill(xml, Some(media), &img.alpha_modifiers, img.crop.as_ref());
    let transform = frame_transform("a", x, y, width, height, img.rotation, img.flip);
    xml.push_str(&format!(
        r#"<p:spPr>{transform}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
    ));
}

fn frame_transform(
    prefix: &str,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    rotation: f32,
    flip: Flip,
) -> String {
    format!(
        r#"<{prefix}:xfrm rot="{}"{}><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/></{prefix}:xfrm>"#,
        (rotation * 60_000.).round() as i64,
        flip_attributes(flip)
    )
}

fn write_blip(xml: &mut String, part: Option<&MediaPart>, alpha: &[u32]) {
    xml.push_str("<a:blip");
    if let Some(part) = part {
        let attr = if part.external { "link" } else { "embed" };
        xml.push_str(&format!(r#" r:{attr}="{}""#, part.relationship_id));
    }
    xml.push('>');
    for amount in alpha {
        xml.push_str(&format!(r#"<a:alphaModFix amt="{amount}"/>"#));
    }
    xml.push_str("</a:blip>");
}
fn picture_fill(
    xml: &mut String,
    part: Option<&MediaPart>,
    alpha: &[u32],
    crop: Option<&syntra_doc_engine::slides::Crop>,
) {
    xml.push_str("<p:blipFill>");
    write_blip(xml, part, alpha);
    if let Some(crop) = crop {
        xml.push_str(&format!(
            "<a:srcRect t=\"{}\" r=\"{}\" b=\"{}\" l=\"{}\"/>",
            (crop.top.clamp(0.0, 1.0) * 100_000.0) as u32,
            (crop.right.clamp(0.0, 1.0) * 100_000.0) as u32,
            (crop.bottom.clamp(0.0, 1.0) * 100_000.0) as u32,
            (crop.left.clamp(0.0, 1.0) * 100_000.0) as u32,
        ));
    }
    xml.push_str("<a:stretch><a:fillRect/></a:stretch></p:blipFill>");
}

fn chart_to_xml(
    chart: &SlideChart,
    resource: Option<&(String, usize)>,
    sp_id: u32,
    xml: &mut String,
) {
    let Some((relationship_id, _)) = resource else {
        placeholder_box_to_xml(
            chart.x,
            chart.y,
            chart.width,
            chart.height,
            "[Chart]",
            sp_id,
            xml,
        );
        return;
    };
    let x = emu(chart.x);
    let y = emu(chart.y);
    let width = emu(chart.width.max(1.0));
    let height = emu(chart.height.max(1.0));
    let transform = frame_transform("p", x, y, width, height, chart.rotation, chart.flip);
    xml.push_str(&format!(
        "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{sp_id}\" name=\"Chart {sp_id}\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>{transform}<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" r:id=\"{relationship_id}\"/></a:graphicData></a:graphic></p:graphicFrame>"
    ));
}

fn video_to_xml(video: &SlideVideo, resources: &SlideResources, sp_id: u32, xml: &mut String) {
    let Some(media) = resources.videos.get(&video.id) else {
        placeholder_box_to_xml(
            video.x,
            video.y,
            video.width,
            video.height,
            "[Video]",
            sp_id,
            xml,
        );
        return;
    };
    let x = emu(video.x);
    let y = emu(video.y);
    let width = emu(video.width.max(1.0));
    let height = emu(video.height.max(1.0));
    let rid = &media.relationship_id;
    xml.push_str(&format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{sp_id}" name="Video {sp_id}"><a:hlinkClick r:id="" action="ppaction://media"/></p:cNvPr><p:cNvPicPr/><p:nvPr><a:videoFile r:link="{rid}"/>"#));
    if !media.external {
        xml.push_str(&format!(r#"<p:extLst><p:ext uri="{{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}}"><p14:media xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" r:embed="{rid}Media"/></p:ext></p:extLst>"#));
    }
    xml.push_str("</p:nvPr></p:nvPicPr>");
    picture_fill(
        xml,
        resources.images.get(&video.id),
        &video.alpha_modifiers,
        video.crop.as_ref(),
    );
    let transform = frame_transform("a", x, y, width, height, video.rotation, video.flip);
    xml.push_str(&format!(
        r#"<p:spPr>{transform}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
    ));
}

fn flip_attributes(flip: Flip) -> &'static str {
    match (flip.horizontal, flip.vertical) {
        (true, true) => r#" flipH="1" flipV="1""#,
        (true, false) => r#" flipH="1""#,
        (false, true) => r#" flipV="1""#,
        (false, false) => "",
    }
}

fn group_to_xml(
    group: &ElementGroup,
    resources: &SlideResources,
    sp_id: u32,
    next_id: &mut u32,
    shape_ids: &mut HashMap<Uuid, u32>,
    xml: &mut String,
) -> Result<(), String> {
    let t = group.resolved_transform();
    let units = |r: SlideRect| [r.x, r.y, r.width, r.height].map(emu);
    let [x, y, w, h] = units(t.frame);
    let [ox, oy, cw, ch] = units(t.child);
    let rot = (t.rotation * 60000.).round() as i64;
    let flip = flip_attributes(t.flip);
    xml.push_str(&format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{sp_id}" name="Group {sp_id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot="{rot}"{flip}><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{ox}" y="{oy}"/><a:chExt cx="{cw}" cy="{ch}"/></a:xfrm></p:grpSpPr>"#
    ));
    for element in &group.elements {
        element_to_xml(element, resources, next_id, shape_ids, xml)?;
    }
    xml.push_str("</p:grpSp>");
    Ok(())
}

const TILE_ANCHORS: [(&str, [syntra_doc_engine::slides::TileAxis; 2]); 9] = {
    use syntra_doc_engine::slides::TileAxis::*;
    [
        ("tl", [Start, Start]),
        ("t", [Center, Start]),
        ("tr", [End, Start]),
        ("l", [Start, Center]),
        ("ctr", [Center, Center]),
        ("r", [End, Center]),
        ("bl", [Start, End]),
        ("b", [Center, End]),
        ("br", [End, End]),
    ]
};
fn tile_flip(flip: syntra_doc_engine::slides::TileFlip) -> &'static str {
    use syntra_doc_engine::slides::TileFlip;
    match flip {
        TileFlip::None => "none",
        TileFlip::X => "x",
        TileFlip::Y => "y",
        TileFlip::XY => "xy",
    }
}
fn offsets(name: &str, rect: syntra_doc_engine::slides::RelativeRect) -> String {
    format!(
        r#"<a:{name} l="{}" t="{}" r="{}" b="{}"/>"#,
        rect.l, rect.t, rect.r, rect.b
    )
}
fn background_to_xml(
    background: &syntra_doc_engine::slides::Background,
    media: Option<&MediaPart>,
    xml: &mut String,
) {
    use syntra_doc_engine::slides::Background;
    match background {
        Background::Inherit => {}
        Background::None => xml.push_str("<p:bg><p:bgPr><a:noFill/></p:bgPr></p:bg>"),
        Background::Solid(color) => xml.push_str(&format!(
            "<p:bg><p:bgPr><a:solidFill>{}</a:solidFill><a:effectLst/></p:bgPr></p:bg>",
            color_xml(color)
        )),
        Background::Pattern(fill) => {
            xml.push_str("<p:bg><p:bgPr><a:pattFill");
            if let Some(name) = &fill.preset {
                xml.push_str(&format!(r#" prst="{}""#, escape_xml(name)));
            }
            xml.push('>');
            for (tag, color) in [("fgClr", &fill.foreground), ("bgClr", &fill.background)] {
                if let Some(value) = color {
                    xml.push_str(&format!("<a:{tag}>{}</a:{tag}>", color_xml(value)));
                }
            }
            xml.push_str("</a:pattFill><a:effectLst/></p:bgPr></p:bg>");
        }
        Background::Gradient(fill) => {
            use syntra_doc_engine::slides::{GradientGeometry, GradientPath};
            let flip = tile_flip(fill.flip);
            xml.push_str(&format!(
                r#"<p:bg><p:bgPr><a:gradFill flip="{flip}"><a:gsLst>"#
            ));
            for stop in &fill.stops {
                xml.push_str(&format!(
                    r#"<a:gs pos="{}">{}</a:gs>"#,
                    stop.position,
                    color_xml(&stop.color)
                ));
            }
            xml.push_str("</a:gsLst>");
            match fill.geometry {
                GradientGeometry::Linear { angle, scaled } => xml.push_str(&format!(
                    r#"<a:lin ang="{angle}" scaled="{}"/>"#,
                    u8::from(scaled)
                )),
                GradientGeometry::Path { path, focus } => {
                    let kind = match path {
                        GradientPath::Circle => "circle",
                        GradientPath::Shape => "shape",
                        GradientPath::Rect => "rect",
                    };
                    xml.push_str(&format!(r#"<a:path path="{kind}">"#));
                    if let Some(rect) = focus {
                        xml.push_str(&offsets("fillToRect", rect));
                    }
                    xml.push_str("</a:path>");
                }
            }
            if let Some(rect) = fill.tile {
                xml.push_str(&offsets("tileRect", rect));
            }
            xml.push_str("</a:gradFill><a:effectLst/></p:bgPr></p:bg>");
        }
        Background::Image(fill) => {
            use syntra_doc_engine::slides::ImagePlacement;
            if media.is_none() {
                return;
            }
            xml.push_str("<p:bg><p:bgPr><a:blipFill");
            if fill.dpi != 0 {
                xml.push_str(&format!(r#" dpi="{}""#, fill.dpi));
            }
            xml.push('>');
            write_blip(xml, media, &fill.alpha_modifiers);
            if fill.source != Default::default() {
                xml.push_str(&offsets("srcRect", fill.source));
            }
            match fill.placement {
                ImagePlacement::Stretch(dest) => {
                    xml.push_str("<a:stretch>");
                    xml.push_str(&offsets("fillRect", dest));
                    xml.push_str("</a:stretch>");
                }
                ImagePlacement::Tile(tile) => {
                    let anchor = TILE_ANCHORS
                        .iter()
                        .find(|(_, axes)| *axes == tile.anchor)
                        .unwrap()
                        .0;
                    let [tx, ty] = tile.offset;
                    let [sx, sy] = tile.scale;
                    let flip = tile_flip(tile.flip);
                    xml.push_str(&format!(r#"<a:tile tx="{tx}" ty="{ty}" sx="{sx}" sy="{sy}" flip="{flip}" algn="{anchor}"/>"#));
                }
            }
            xml.push_str("</a:blipFill><a:effectLst/></p:bgPr></p:bg>");
        }
    }
}

#[path = "pptx_transition.rs"]
mod transition;

#[path = "pptx_animation.rs"]
mod animation;

/// Emit a simple rectangle text box used as a placeholder for elements that are
/// not yet fully serialised to OOXML, so their position and a label survive.
fn placeholder_box_to_xml(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    label: &str,
    sp_id: u32,
    xml: &mut String,
) {
    let x_emu = emu(x);
    let y_emu = emu(y);
    let w_emu = emu(width.max(1.0));
    let h_emu = emu(height.max(1.0));

    xml.push_str(&format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{sp_id}\" name=\"Placeholder {sp_id}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>"
    ));
    xml.push_str(&format!(
        "<p:spPr><a:xfrm><a:off x=\"{x_emu}\" y=\"{y_emu}\"/><a:ext cx=\"{w_emu}\" cy=\"{h_emu}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>"
    ));
    xml.push_str("<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/>");
    xml.push_str(&format!("<a:t>{}</a:t>", escape_xml(label)));
    xml.push_str("</a:r></a:p></p:txBody></p:sp>");
}

fn write_chart_parts(
    zip: &mut PackageWriter,
    elements: &[SlideElement],
    resources: &SlideResources,
) -> Result<(), String> {
    for element in elements {
        match element {
            SlideElement::Chart(chart) => {
                if let Some((_, chart_number)) = resources.charts.get(&chart.id) {
                    chart::write_embedded(zip, *chart_number, chart)?;
                }
            }
            SlideElement::Group(group) => {
                write_chart_parts(zip, &group.elements, resources)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn text_box_to_xml(tb: &TextBox, sp_id: u32, resources: &SlideResources, xml: &mut String) {
    xml.push_str(&format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{sp_id}" name="TextBox {sp_id}"/><p:cNvSpPr txBox="1"/>"#
    ));
    if let Some(slot) = resources.slots.get(&tb.id) {
        xml.push_str(&layout_export::marker(slot));
    } else {
        xml.push_str("<p:nvPr/>");
    }
    xml.push_str("</p:nvSpPr><p:spPr>");
    if !resources.inherited.contains(&tb.id) {
        xml.push_str(&layout_export::transform(tb.geometry()));
    }
    xml.push_str(r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#);
    if let Some(color) = &tb.background_color {
        xml.push_str(&solid_fill_xml(color));
    }
    slide_border_to_xml(tb.border.as_ref(), xml);
    xml.push_str("</p:spPr>");
    table_export::text_body_to_xml(
        &tb.content,
        tb.text_layout.as_ref(),
        tb.padding,
        "p:txBody",
        Some((tb.placeholder.as_ref(), &tb.text_levels)),
        resources,
        xml,
    );
    xml.push_str("</p:sp>");
}

#[path = "pptx_text_styles.rs"]
mod text_styles;
use text_styles::*;
fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Parse a `.pptx` byte slice into a [`Presentation`].
pub fn pptx_to_presentation(
    bytes: &[u8],
) -> Result<Presentation, syntra_doc_engine::diagnostic::Diagnostic> {
    use syntra_doc_engine::diagnostic::{Category, Diagnostic};
    let mut package = crate::ooxml::validate(bytes, crate::ExportFormat::Pptx)?;
    let (presentation, links) = package.read_main()?;
    let crate::ooxml::Package {
        mut archive,
        root,
        main,
        strict,
        extended_properties,
    } = package;
    let title = opc::target(&root, "core-properties")
        .map_err(|msg| {
            Diagnostic::new(
                Category::InvalidRelationship,
                "_rels/.rels",
                "core-properties",
                msg,
            )
        })?
        .map(|path| {
            opc::part(&mut archive, path)
                .map_err(|msg| Diagnostic::new(Category::InvalidXml, path, "coreProperties", msg))
        })
        .transpose()?
        .and_then(|props| props.child("title").map(opc::Node::all_text))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| "Imported Presentation".into());
    let slide_names = ordered_slide_parts(&links, &presentation)
        .map_err(|msg| Diagnostic::new(Category::InvalidRelationship, &main, "sldIdLst", msg))?;
    let sections = sections::read(&presentation, &slide_names)
        .map_err(|msg| Diagnostic::new(Category::InvalidModel, &main, "sectionLst", msg))?;
    let mut deck = external_import::import(
        &mut archive,
        &presentation,
        &links,
        &slide_names,
        title,
        sections,
    )
    .map_err(|msg| Diagnostic::new(Category::InvalidModel, &main, "slides", msg))?;
    deck.metadata.extended_properties = extended_properties;
    if strict {
        deck.metadata
            .import_warnings
            .insert(0, crate::ooxml::STRICT_CONVERSION.into());
    }
    opc::model_budget(&deck)
        .map_err(|msg| Diagnostic::new(Category::ResourceLimit, &main, "/", msg))?;
    Ok(deck)
}

/// The presentation relationship list defines slide order, independently of ZIP names.
fn ordered_slide_parts(
    links: &opc::Links,
    presentation: &opc::Node,
) -> Result<Vec<(u32, String)>, String> {
    let mut slides = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    // Sections and custom shows can also contain sldId nodes. Only the
    // direct children of the main list participate in the presentation.
    use crate::ooxml_import::Namespace;
    let mut lists = presentation
        .children
        .iter()
        .filter(|n| n.name == "sldIdLst" && n.namespace == Namespace::Presentation);
    let list = lists.next();
    if presentation.name != "presentation" || lists.next().is_some() {
        return Err("Invalid presentation or ambiguous slide list".into());
    }
    for slide in list
        .into_iter()
        .flat_map(|list| &list.children)
        .filter(|n| n.name == "sldId" && n.namespace == Namespace::Presentation)
    {
        let id = slide
            .attrs
            .get("id")
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|id| (256..=2147483647).contains(id) && ids.insert(*id))
            .ok_or("Invalid or duplicate slide ID")?;
        let relation = slide
            .attr("r:id")
            .and_then(|id| links.get(id))
            .filter(|r| !r.external && r.kind.ends_with("/slide"))
            .ok_or_else(|| format!("Unresolved slide relationship for {id}"))?;
        if !seen.insert(&relation.target) {
            return Err(format!("Duplicate slide part {}", relation.target));
        }
        slides.push((id, relation.target.clone()));
    }
    Ok(slides)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_doc_engine::slides::SlideLayout;

    #[test]
    fn test_pptx_starts_with_zip_magic() {
        let pres = Presentation::new("Magic".into());
        let bytes = presentation_to_pptx(&pres).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_pptx_contains_expected_parts() {
        let mut pres = Presentation::new("Parts".into());
        pres.slides[0].add_text_box(10.0, 10.0, 400.0, 50.0, "Hello");
        let bytes = presentation_to_pptx(&pres).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        for name in [
            "[Content_Types].xml",
            "_rels/.rels",
            "ppt/presentation.xml",
            "ppt/_rels/presentation.xml.rels",
            "ppt/slides/slide1.xml",
            "ppt/slideMasters/slideMaster1.xml",
            "ppt/slideLayouts/slideLayout1.xml",
            "ppt/theme/theme1.xml",
        ] {
            assert!(archive.by_name(name).is_ok(), "missing: {}", name);
        }
    }

    #[test]
    fn test_pptx_round_trip() {
        let mut pres = Presentation::new("Trip".into());
        // Replace default first slide content with our text.
        pres.slides[0].elements.clear();
        pres.slides[0].add_text_box(10.0, 10.0, 400.0, 50.0, "First slide text");

        let slide2 = pres.add_slide(SlideLayout::Blank);
        slide2.add_text_box(20.0, 20.0, 300.0, 40.0, "Second slide text");
        // The default constructor adds a TitleSlide; remove it so we have exactly 2.
        let bytes = presentation_to_pptx(&pres).unwrap();

        let parsed = pptx_to_presentation(&bytes).unwrap();
        assert_eq!(parsed.slides.len(), pres.slides.len());
        assert_eq!(parsed.slides.len(), 2);

        let first_texts: Vec<String> = parsed.slides[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                SlideElement::TextBox(tb) => Some(
                    tb.content
                        .iter()
                        .map(|r| r.text.clone())
                        .collect::<String>(),
                ),
                _ => None,
            })
            .collect();
        assert!(
            first_texts.iter().any(|t| t.contains("First slide text")),
            "first slide text not preserved, got: {:?}",
            first_texts
        );
    }

    #[test]
    fn test_pptx_title_round_trip() {
        let pres = Presentation::new("My Title".into());
        let bytes = presentation_to_pptx(&pres).unwrap();
        let parsed = pptx_to_presentation(&bytes).unwrap();
        assert_eq!(parsed.title, "My Title");
    }

    #[test]
    fn media_charts_groups_and_animation_are_real_ooxml_and_round_trip() {
        use syntra_doc_engine::slides::{
            Animation, ChartData, Dataset, ElementGroup, SlideChart, SlideVideo,
        };
        let mut pres = Presentation::new("Rich".into());
        let slide = &mut pres.slides[0];
        slide.elements.clear();
        let image_id = slide.add_image(
            10.0,
            20.0,
            120.0,
            80.0,
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Y9ZpK0AAAAASUVORK5CYII=",
        );
        slide.elements.push(SlideElement::Chart(SlideChart {
            workbook: None,
            rotation: 0.,
            flip: Default::default(),
            id: Uuid::new_v4(),
            x: 150.0,
            y: 20.0,
            width: 300.0,
            height: 180.0,
            chart_type: syntra_doc_engine::slides::ChartType::Bar,
            data: ChartData {
                presentation: None,
                labels: vec!["Q1".into(), "Q2".into()],
                datasets: vec![Dataset {
                    x_values: None,
                    name: "Revenue".into(),
                    values: vec![10.0, 12.0],
                    color: Some("#2563EB".into()),
                }],
            },
        }));
        slide.elements.push(SlideElement::Group(ElementGroup {
            transform: None,
            id: Uuid::new_v4(),
            elements: vec![SlideElement::Shape(Shape {
                text_layout: None,
                flip: Default::default(),
                id: Uuid::new_v4(),
                x: 20.0,
                y: 220.0,
                width: 100.0,
                height: 40.0,
                rotation: 0.0,
                shape_type: ShapeType::RoundedRectangle,
                fill_color: Some("#22C55E".into()),
                border: None,
                text: Some(vec![SlideTextRun::plain("Grouped")]),
            })],
        }));
        slide.elements.push(SlideElement::Video(SlideVideo {
            rotation: 0.,
            flip: Default::default(),
            poster: None,
            crop: None,
            alpha_modifiers: vec![],
            id: Uuid::new_v4(),
            x: 150.0,
            y: 220.0,
            width: 200.0,
            height: 120.0,
            url: "https://cdn.example.com/demo.mp4".into(),
            autoplay: false,
        }));
        slide.animations.push(Animation::fade(image_id, 1));
        slide.notes = "Presenter note".into();

        let bytes = presentation_to_pptx(&pres).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        assert!(archive.by_name("ppt/media/image1.png").is_ok());
        assert!(archive.by_name("ppt/charts/chart1.xml").is_ok());
        assert!(archive.by_name("ppt/notesSlides/notesSlide1.xml").is_ok());
        let mut slide_xml = String::new();
        archive
            .by_name("ppt/slides/slide1.xml")
            .unwrap()
            .read_to_string(&mut slide_xml)
            .unwrap();
        assert!(slide_xml.contains("<p:pic>"));
        assert!(slide_xml.contains("<c:chart"));
        assert!(slide_xml.contains("<p:grpSp>"));
        assert!(slide_xml.contains("<p:timing>"));
        drop(archive);

        let imported = pptx_to_presentation(&bytes).unwrap();
        assert_eq!(imported.slides[0].elements.len(), 4);
        assert!(
            matches!(&imported.slides[0].elements[3],SlideElement::Video(v) if v.url=="https://cdn.example.com/demo.mp4")
        );
        assert_eq!(imported.slides[0].notes, "Presenter note");
        assert_eq!(imported.slides[0].animations.len(), 1);
        let path = &imported.slides[0].animations[0].timing_path;
        assert_eq!(path.len(), 2);
        assert_eq!(path[0].timing.start[0].delay_ms, None);
        assert_eq!(path[1].timing.start[0].delay_ms, Some(0));
        let reopened = pptx_to_presentation(&presentation_to_pptx(&imported).unwrap()).unwrap();
        assert_eq!(&reopened.slides[0].animations[0].timing_path, path);
    }

    #[test]
    fn test_escape_xml() {
        assert_eq!(escape_xml("<a&b>"), "&lt;a&amp;b&gt;");
    }
}
