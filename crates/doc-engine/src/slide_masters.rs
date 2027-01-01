//! Layout identity is independent of page order and the effective appearance.
use super::*;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideMaster {
    #[serde(default)]
    pub color_map: ColorMap,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub text_styles: std::collections::BTreeMap<String, TextLevels>,
    pub id: u32,
    pub name: String,
    /// None shares the presentation theme.
    pub theme: Option<PresentationTheme>,
    #[serde(default, skip_serializing_if = "Background::inherited")]
    pub background: Background,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decorations: Vec<SlideElement>,
    pub slots: Vec<LayoutSlot>,
    pub layouts: Vec<MasterLayout>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MasterLayout {
    #[serde(default, skip_serializing_if = "ColorOverride::inherited")]
    pub color_map: ColorOverride,
    pub id: u32,
    pub name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_master_shapes: bool,
    #[serde(default, skip_serializing_if = "Background::inherited")]
    pub background: Background,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decorations: Vec<SlideElement>,
    pub slots: Vec<LayoutSlot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutSlot {
    #[serde(
        default,
        deserialize_with = "crate::index_map::<_, u8, TextStyle, _>",
        skip_serializing_if = "TextLevels::is_empty"
    )]
    pub text_levels: TextLevels,
    pub placeholder: Placeholder,
    pub geometry: Option<SlotGeometry>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct SlotGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub flip: Flip,
}

impl SlotGeometry {
    fn valid(self) -> bool {
        self.width >= 0.
            && self.height >= 0.
            && [self.x, self.y, self.width, self.height, self.rotation]
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 10_000_000.)
    }
}

impl TextBox {
    fn inherit_geometry(&mut self, old: Option<SlotGeometry>, new: Option<SlotGeometry>) {
        if !self.inherits_geometry {
            return;
        }
        let Some(g) = new.filter(|_| old == Some(self.geometry())) else {
            // A direct move or resize takes precedence even before the next save.
            self.inherits_geometry = false;
            return;
        };
        (
            self.x,
            self.y,
            self.width,
            self.height,
            self.rotation,
            self.flip,
        ) = (g.x, g.y, g.width, g.height, g.rotation, g.flip);
    }

    pub fn geometry(&self) -> SlotGeometry {
        SlotGeometry {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            rotation: self.rotation,
            flip: self.flip,
        }
    }
}

impl SlideLayout {
    pub fn from_pptx(kind: &str) -> Self {
        match kind {
            "title" => Self::TitleSlide,
            "obj" | "tx" => Self::TitleAndContent,
            "twoObj" | "twoColTx" => Self::TwoColumn,
            "secHead" => Self::SectionHeader,
            "titleOnly" => Self::TitleOnly,
            _ => Self::Blank,
        }
    }
}

pub fn master_slot_kind(kind: &str) -> &str {
    match kind {
        "ctrTitle" => "title",
        "obj" | "subTitle" | "chart" | "tbl" | "clipArt" | "pic" | "dgm" | "media" => "body",
        _ => kind,
    }
}

impl SlideMaster {
    pub fn geometry(&self, layout: &MasterLayout, index: u32) -> Option<SlotGeometry> {
        let slot = layout.slots.iter().find(|s| s.placeholder.index == index)?;
        slot.geometry.or_else(|| {
            let kind = master_slot_kind(&slot.placeholder.kind);
            self.slots
                .iter()
                .find(|s| s.placeholder.kind == kind)?
                .geometry
        })
    }
}

fn lookup(masters: &[SlideMaster], id: u32) -> Option<(&SlideMaster, &MasterLayout)> {
    masters
        .iter()
        .find_map(|m| Some((m, m.layouts.iter().find(|l| l.id == id)?)))
}

/// The editor and print renderer read JSON documents without converting media
/// or allocating a typed copy of the entire presentation.
pub fn layout_nodes<'a>(
    doc: &'a serde_json::Value,
    slide: &serde_json::Value,
) -> Option<(&'a serde_json::Value, &'a serde_json::Value)> {
    let id = slide["layout_id"].as_u64()?;
    doc["masters"].as_array()?.iter().find_map(|master| {
        let layout = master["layouts"]
            .as_array()?
            .iter()
            .find(|l| l["id"].as_u64() == Some(id))?;
        Some((master, layout))
    })
}

pub fn slide_background<'a>(
    doc: &'a serde_json::Value,
    slide: &'a serde_json::Value,
) -> &'a serde_json::Value {
    if !slide["background"].is_null() {
        return &slide["background"];
    }
    let Some((master, layout)) = layout_nodes(doc, slide) else {
        return &serde_json::Value::Null;
    };
    if layout["background"].is_null() {
        &master["background"]
    } else {
        &layout["background"]
    }
}

impl Slide {
    pub fn effective_background<'a>(&'a self, masters: &'a [SlideMaster]) -> &'a Background {
        if !self.background.inherited() {
            return &self.background;
        }
        let Some((master, layout)) = self.layout_id.and_then(|id| lookup(masters, id)) else {
            return &self.background;
        };
        if layout.background.inherited() {
            &master.background
        } else {
            &layout.background
        }
    }

    pub fn switch_layout(
        &mut self,
        masters: &[SlideMaster],
        theme: &PresentationTheme,
        id: u32,
    ) -> Result<(), String> {
        let (master, layout) = lookup(masters, id).ok_or("Missing slide layout")?;
        let old = self.layout_id.and_then(|old| lookup(masters, old));
        let before = old.map_or_else(
            || TextCascade::local(theme, self.color_map.standalone()),
            |(m, l)| TextCascade::new(m, l, theme, self.color_map),
        );
        before.rebase(
            &mut self.elements,
            TextCascade::new(master, layout, theme, self.color_map),
        );
        for element in &mut self.elements {
            let SlideElement::TextBox(tb) = element else {
                continue;
            };
            let Some(slot) = &tb.placeholder else {
                continue;
            };
            let idx = slot.index;
            tb.inherit_geometry(
                old.and_then(|(m, l)| m.geometry(l, idx)),
                master.geometry(layout, idx),
            );
        }
        self.layout = SlideLayout::from_pptx(&layout.kind);
        self.layout_id = Some(id);
        Ok(())
    }
}

impl Presentation {
    pub fn template_trees(&self) -> impl Iterator<Item = &[SlideElement]> {
        self.masters.iter().flat_map(|master| {
            std::iter::once(master.decorations.as_slice())
                .chain(master.layouts.iter().map(|l| l.decorations.as_slice()))
        })
    }

    /// A layout transform shields its pages from edits to the master.
    pub fn set_master_geometry(
        &mut self,
        id: u32,
        kind: &str,
        geometry: SlotGeometry,
    ) -> Result<(), String> {
        let master = self
            .masters
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or("Missing slide master")?;
        let slot = master
            .slots
            .iter_mut()
            .find(|s| s.placeholder.kind == kind)
            .ok_or("Missing master placeholder")?;
        if !geometry.valid() {
            return Err("Invalid master geometry".into());
        }
        let previous = slot.geometry.replace(geometry);
        let inherited = master
            .layouts
            .iter()
            .flat_map(|l| {
                l.slots
                    .iter()
                    .filter(|s| {
                        s.geometry.is_none() && master_slot_kind(&s.placeholder.kind) == kind
                    })
                    .map(|s| (l.id, s.placeholder.index))
            })
            .collect::<HashSet<_>>();
        for slide in &mut self.slides {
            let Some(layout) = slide.layout_id else {
                continue;
            };
            for element in &mut slide.elements {
                if let SlideElement::TextBox(tb) = element
                    && tb
                        .placeholder
                        .as_ref()
                        .is_some_and(|ph| inherited.contains(&(layout, ph.index)))
                {
                    tb.inherit_geometry(previous, Some(geometry));
                }
            }
        }
        Ok(())
    }

    pub(super) fn validate_layouts(&self) -> Result<(), String> {
        for slide in &self.slides {
            slide.background.validate()?;
        }
        for master in &self.masters {
            master.background.validate()?;
            for layout in &master.layouts {
                layout.background.validate()?;
            }
        }
        let mut ids = HashSet::new();
        let mut layouts = HashSet::new();
        for master in &self.masters {
            if master
                .text_styles
                .keys()
                .any(|k| !matches!(k.as_str(), "title" | "body" | "other"))
                || master
                    .text_styles
                    .values()
                    .chain(master.slots.iter().map(|s| &s.text_levels))
                    .chain(
                        master
                            .layouts
                            .iter()
                            .flat_map(|l| l.slots.iter().map(|s| &s.text_levels)),
                    )
                    .any(|levels| levels.iter().any(|(i, s)| *i > 9 || !s.valid()))
            {
                return Err("Invalid template text style".into());
            }
            if master.id < 1 << 31 || !ids.insert(master.id) {
                return Err("Invalid or duplicate slide master ID".into());
            }
            if master
                .slots
                .iter()
                .chain(master.layouts.iter().flat_map(|l| &l.slots))
                .any(|s| s.geometry.is_some_and(|g| !g.valid()))
            {
                return Err("Invalid template geometry".into());
            }
            for layout in &master.layouts {
                if layout.id < 1 << 31 || !layouts.insert(layout.id) {
                    return Err("Invalid or duplicate slide layout ID".into());
                }
                let mut used = HashSet::new();
                if layout
                    .slots
                    .iter()
                    .any(|s| s.placeholder.index == u32::MAX || !used.insert(s.placeholder.index))
                {
                    return Err("Invalid or duplicate layout placeholder index".into());
                }
            }
        }
        if self
            .slides
            .iter()
            .filter_map(|s| s.layout_id)
            .any(|id| !layouts.contains(&id))
        {
            return Err("Missing slide layout".into());
        }
        Ok(())
    }
}
