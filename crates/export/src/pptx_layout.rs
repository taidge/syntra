//! Preserve declared layouts. Only native slides need synthesized templates.
use super::*;
use std::collections::HashSet;
use syntra_doc_engine::slides::{
    Background, LayoutSlot, MasterLayout, Placeholder, SlideLayout, SlideMaster, SlotGeometry,
};

pub(super) fn marker(slot: &Placeholder) -> String {
    format!(
        r#"<p:nvPr><p:ph type="{}" idx="{}"/></p:nvPr>"#,
        escape_xml(&slot.kind),
        slot.index
    )
}

fn template(
    kind: &str,
    name: &str,
    shapes: &str,
    background: &str,
    hidden: bool,
    colors: ColorOverride,
) -> String {
    let mapping = color_override_xml(colors);
    let visibility = visibility(hidden);
    let kind = escape_xml(kind);
    let name = escape_xml(name);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="{kind}" preserve="1"{visibility}><p:cSld name="{name}">{background}<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld>{mapping}</p:sldLayout>"#
    )
}

pub(super) fn transform(g: SlotGeometry) -> String {
    format!(
        r#"<a:xfrm rot="{}"{}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm>"#,
        (g.rotation * 60000.).round() as i64,
        flip_attributes(g.flip),
        emu(g.x),
        emu(g.y),
        emu(g.width),
        emu(g.height)
    )
}

fn shape(
    id: usize,
    slot: &Placeholder,
    geometry: Option<SlotGeometry>,
    levels: Option<&TextLevels>,
) -> String {
    let styles = levels_xml(levels, "a:lstStyle");
    let xfrm = geometry.map(transform).unwrap_or_default();
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Slot {id}"/><p:cNvSpPr/>{}</p:nvSpPr><p:spPr>{xfrm}</p:spPr><p:txBody><a:bodyPr/>{styles}<a:p/></p:txBody></p:sp>"#,
        marker(slot)
    )
}

#[derive(Default)]
struct Drawing {
    background: String,
    shapes: String,
    rels: String,
}

fn drawing<'a>(
    zip: &mut PackageWriter,
    pool: &mut MediaPool<'a>,
    chart_index: &mut usize,
    slots: &[LayoutSlot],
    background: &'a Background,
    elements: &'a [SlideElement],
    cascade: TextCascade<'a>,
) -> Result<Drawing, String> {
    let mut resources = collect_resources(elements, background, pool, chart_index);
    resources.cascade = Some(cascade);
    if matches!(background, Background::Image(_)) && resources.background.is_none() {
        return Err("Invalid template background image".into());
    }
    write_chart_parts(zip, elements, &resources)?;
    let mut result = Drawing::default();
    background_to_xml(
        background,
        resources.background.as_ref(),
        &mut result.background,
    );
    drawing_relationships(&mut result.rels, &resources);
    for (i, slot) in slots.iter().enumerate() {
        result.shapes.push_str(&shape(
            i + 2,
            &slot.placeholder,
            slot.geometry,
            Some(&slot.text_levels),
        ));
    }
    let mut next_id = 2 + slots.len() as u32;
    let mut ids = HashMap::new();
    for element in elements {
        element_to_xml(
            element,
            &resources,
            &mut next_id,
            &mut ids,
            &mut result.shapes,
        )?;
    }
    Ok(result)
}

pub(super) enum Part<'a> {
    Declared(&'a MasterLayout),
    Generated(String),
}

pub(super) struct Layouts<'a> {
    pub masters: Vec<u32>,
    pub parts: Vec<Part<'a>>,
    by_master: Vec<Vec<(u32, usize)>>,
}

pub(super) fn collect<'a>(
    deck: &'a Presentation,
    resources: &mut [SlideResources<'a>],
) -> Result<Layouts<'a>, String> {
    let mut result = Layouts {
        masters: vec![],
        parts: vec![],
        by_master: vec![],
    };
    let mut references = HashMap::new();
    for master in &deck.masters {
        result.masters.push(master.id);
        let mut links = vec![];
        for layout in &master.layouts {
            let n = result.parts.len() + 1;
            result.parts.push(Part::Declared(layout));
            references.insert(layout.id, (n, master, layout));
            links.push((layout.id, n));
        }
        result.by_master.push(links);
    }
    if result.masters.is_empty() {
        result.masters.push(1 << 31);
        result.by_master.push(vec![]);
    }
    let mut used_ids: HashSet<_> = references.keys().chain(&result.masters).copied().collect();
    let mut next_id = 1 << 31;
    let mut native = HashMap::new();
    let mut add_native = |xml: String| {
        *native.entry(xml).or_insert_with_key(|xml| {
            while !used_ids.insert(next_id) {
                next_id += 1;
            }
            result.parts.push(Part::Generated(xml.clone()));
            let n = result.parts.len();
            result.by_master[0].push((next_id, n));
            n
        })
    };
    for (slide, resources) in deck.slides.iter().zip(resources) {
        let kind = match slide.layout {
            SlideLayout::Blank => "blank",
            SlideLayout::TitleSlide => "title",
            SlideLayout::TitleAndContent => "obj",
            SlideLayout::TwoColumn => "twoObj",
            SlideLayout::SectionHeader => "secHead",
            SlideLayout::TitleOnly => "titleOnly",
        };
        let boxes = slide.elements.iter().filter_map(|e| {
            if let SlideElement::TextBox(tb) = e {
                Some(tb)
            } else {
                None
            }
        });
        let mut used = HashSet::new();
        for slot in boxes.clone().filter_map(|b| b.placeholder.as_ref()) {
            if slot.index == u32::MAX || !used.insert(slot.index) {
                return Err(format!(
                    "Duplicate or invalid placeholder index {}",
                    slot.index
                ));
            }
        }
        let mut next = 0;
        let mut shapes = String::new();
        let linked = slide
            .layout_id
            .map(|id| references.get(&id).copied().ok_or("Unknown slide layout"))
            .transpose()?;
        resources.cascade = Some(linked.map_or_else(
            || TextCascade::local(&deck.theme, slide.color_map.standalone()),
            |(_, m, l)| TextCascade::new(m, l, &deck.theme, slide.color_map),
        ));
        for tb in boxes {
            let slot = if let Some(slot) = &tb.placeholder {
                slot.clone()
            } else {
                let kind = match tb.role {
                    Some(TextBoxRole::Title) => "title",
                    Some(TextBoxRole::Body) => "body",
                    _ => continue,
                };
                while !used.insert(next) {
                    next += 1;
                }
                Placeholder {
                    index: next,
                    kind: kind.into(),
                }
            };
            if let Some((_, master, layout)) = linked {
                if tb.inherits_geometry
                    && master.geometry(layout, slot.index) == Some(tb.geometry())
                {
                    resources.inherited.insert(tb.id);
                }
            } else {
                shapes.push_str(&shape(
                    resources.slots.len() + 2,
                    &slot,
                    Some(tb.geometry()),
                    None,
                ));
            }
            resources.slots.insert(tb.id, slot);
        }
        resources.layout = linked.map(|(n, _, _)| n).unwrap_or_else(|| {
            add_native(template(
                kind,
                kind,
                &shapes,
                "",
                false,
                ColorOverride::Inherit,
            ))
        });
    }
    if deck.slides.is_empty() && deck.masters.is_empty() {
        add_native(template(
            "blank",
            "blank",
            "",
            "",
            false,
            ColorOverride::Inherit,
        ));
    }
    Ok(result)
}

pub(super) fn write_layouts<'a>(
    zip: &mut PackageWriter,
    pres: &'a Presentation,
    layouts: &Layouts<'a>,
    pool: &mut MediaPool<'a>,
    chart_index: &mut usize,
) -> Result<(), String> {
    const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
    for (index, links) in layouts.by_master.iter().enumerate() {
        let m = index + 1;
        let master = pres.masters.get(index);
        let theme = master.and_then(|m| m.theme.as_ref()).unwrap_or(&pres.theme);
        zip.start_file(format!("ppt/theme/theme{m}.xml"))?;
        write!(zip, "{}", theme_xml(theme)).map_err(|e| e.to_string())?;
        let mut ids = String::new();
        let mut rels = format!(
            r#"{RELS}<Relationship Id="rIdTheme" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme{m}.xml"/>"#
        );
        for &(id, i) in links {
            ids.push_str(&format!(
                r#"<p:sldLayoutId id="{id}" r:id="rIdLayout{i}"/>"#
            ));
            rels.push_str(&format!(r#"<Relationship Id="rIdLayout{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout{i}.xml"/>"#));
            let (xml, links) = match &layouts.parts[i - 1] {
                Part::Generated(xml) => (std::borrow::Cow::Borrowed(xml.as_str()), String::new()),
                Part::Declared(l) => {
                    let d = drawing(
                        zip,
                        pool,
                        chart_index,
                        &l.slots,
                        &l.background,
                        &l.decorations,
                        TextCascade::local(
                            theme,
                            master.unwrap().colors(l, ColorOverride::Inherit),
                        ),
                    )?;
                    (
                        std::borrow::Cow::Owned(template(
                            &l.kind,
                            &l.name,
                            &d.shapes,
                            &d.background,
                            l.hide_master_shapes,
                            l.color_map,
                        )),
                        d.rels,
                    )
                }
            };
            zip.start_file(format!("ppt/slideLayouts/slideLayout{i}.xml"))?;
            zip.write_all(xml.as_bytes()).map_err(|e| e.to_string())?;
            zip.start_file(format!("ppt/slideLayouts/_rels/slideLayout{i}.xml.rels"))?;
            write!(zip,r#"{RELS}<Relationship Id="rIdMaster" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster{m}.xml"/>{links}</Relationships>"#).map_err(|e|e.to_string())?;
        }
        let d = master
            .map(|m| {
                drawing(
                    zip,
                    pool,
                    chart_index,
                    &m.slots,
                    &m.background,
                    &m.decorations,
                    TextCascade::local(theme, m.color_map),
                )
            })
            .transpose()?
            .unwrap_or_default();
        rels.push_str(&d.rels);
        zip.start_file(format!("ppt/slideMasters/slideMaster{m}.xml"))?;
        zip.write_all(slide_master_xml(master, &ids, &d.background, &d.shapes).as_bytes())
            .map_err(|e| e.to_string())?;
        zip.start_file(format!("ppt/slideMasters/_rels/slideMaster{m}.xml.rels"))?;
        write!(zip, "{rels}</Relationships>").map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn slide_master_xml(
    master: Option<&SlideMaster>,
    ids: &str,
    background: &str,
    shapes: &str,
) -> String {
    let name = escape_xml(master.map_or("", |m| m.name.as_str()));
    let styles = ["title", "body", "other"]
        .map(|kind| {
            levels_xml(
                master.and_then(|m| m.text_styles.get(kind)),
                &format!("p:{kind}Style"),
            )
        })
        .concat();
    let mapping = color_attrs(master.map(|m| m.color_map).unwrap_or_default());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld name="{name}">{background}<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld><p:clrMap{mapping}/><p:sldLayoutIdLst>{ids}</p:sldLayoutIdLst><p:txStyles>{styles}</p:txStyles></p:sldMaster>"#,
    )
}
