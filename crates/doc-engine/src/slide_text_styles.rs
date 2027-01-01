//! DrawingML text defaults are sparse: explicit false and absent are distinct.
use super::*;
use std::collections::BTreeMap;

/// 0 denotes defPPr. The remaining keys correspond to lvl1pPr .. lvl9pPr.
pub type TextLevels = BTreeMap<u8, TextStyle>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<SlideColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height_points: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_before_points: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_after_points: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunSource {
    /// Zero-based paragraph level, as in a:pPr.
    pub level: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraph: Option<Box<TextStyle>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct: Option<Box<TextStyle>>,
}

impl TextStyle {
    pub fn valid(&self) -> bool {
        self.font_size
            .is_none_or(|size| (1.0..=4000.).contains(&size))
            && !(self.line_height.is_some() && self.line_height_points.is_some())
            && [
                self.line_height,
                self.line_height_points,
                self.space_before_points,
                self.space_after_points,
            ]
            .into_iter()
            .flatten()
            .all(|n| n.is_finite() && n >= 0.)
    }

    pub fn overlay(&mut self, upper: &Self) {
        if upper.line_height.is_some() || upper.line_height_points.is_some() {
            self.line_height = None;
            self.line_height_points = None;
        }
        macro_rules! take {
            ($($field:ident),+) => { $( if upper.$field.is_some() { self.$field.clone_from(&upper.$field); } )+ };
        }
        take!(
            bold,
            italic,
            underline,
            strikethrough,
            font_size,
            font_family,
            color,
            alignment,
            rtl,
            line_height,
            line_height_points,
            space_before_points,
            space_after_points
        );
    }

    pub fn apply_levels(&mut self, levels: &TextLevels, level: u8) {
        for key in [0, level.saturating_add(1)] {
            if let Some(style) = levels.get(&key) {
                self.overlay(style);
            }
        }
    }

    /// Only the final projection resolves theme tokens.
    pub fn project(
        &self,
        run: &mut SlideTextRun,
        theme: &PresentationTheme,
        colors: ColorMap,
        index: u32,
    ) {
        run.bold = self.bold.unwrap_or(false);
        run.italic = self.italic.unwrap_or(false);
        run.underline = self.underline.unwrap_or(false);
        run.strikethrough = self.strikethrough.unwrap_or(false);
        run.font_size = self.font_size;
        run.font_family = Some(match self.font_family.as_deref() {
            Some("+mj-lt") => theme.heading_font.clone(),
            Some("+mn-lt") | None => theme.body_font.clone(),
            Some(f) => f.to_owned(),
        });
        run.color = self.color.as_ref().map(|c| c.project(theme, colors));
        run.paragraph = Some(SlideParagraphStyle {
            index,
            rtl: self.rtl.unwrap_or(false),
            alignment: self.alignment.clone().unwrap_or_else(|| "left".into()),
            line_height: self.line_height,
            line_height_points: self.line_height_points,
            space_before_points: self.space_before_points,
            space_after_points: self.space_after_points,
        });
    }
}

#[derive(Clone, Copy)]
pub struct TextCascade<'a> {
    colors: ColorMap,
    template: Option<Template<'a>>,
    theme: &'a PresentationTheme,
}

#[derive(Clone, Copy)]
struct Template<'a> {
    styles: &'a BTreeMap<String, TextLevels>,
    slots: &'a [LayoutSlot],
    layout: &'a MasterLayout,
}

impl<'a> TextCascade<'a> {
    pub fn local(theme: &'a PresentationTheme, colors: ColorMap) -> Self {
        Self {
            template: None,
            colors,
            theme,
        }
    }

    pub fn new(
        master: &'a SlideMaster,
        layout: &'a MasterLayout,
        theme: &'a PresentationTheme,
        page: ColorOverride,
    ) -> Self {
        Self {
            colors: master.colors(layout, page),
            template: Some(Template {
                styles: &master.text_styles,
                slots: &master.slots,
                layout,
            }),
            theme: master.theme.as_ref().unwrap_or(theme),
        }
    }

    pub fn local_only(self) -> Self {
        Self::local(self.theme, self.colors)
    }

    pub fn resolved(
        self,
        slot: Option<&Placeholder>,
        local: &TextLevels,
        source: &RunSource,
    ) -> TextStyle {
        let mut style = TextStyle::default();
        if let Some(template) = self.template {
            let layout_slot = slot.and_then(|ph| {
                template
                    .layout
                    .slots
                    .iter()
                    .find(|s| s.placeholder.index == ph.index)
            });
            let base = layout_slot
                .map(|s| &s.placeholder)
                .or(slot)
                .map(|ph| master_slot_kind(&ph.kind));
            let kind = base
                .filter(|kind| matches!(*kind, "title" | "body"))
                .unwrap_or("other");
            if let Some(levels) = template.styles.get(kind) {
                style.apply_levels(levels, source.level);
            }
            if let Some(s) =
                base.and_then(|kind| template.slots.iter().find(|s| s.placeholder.kind == kind))
            {
                style.apply_levels(&s.text_levels, source.level);
            }
            if let Some(s) = layout_slot {
                style.apply_levels(&s.text_levels, source.level);
            }
        }
        style.apply_levels(local, source.level);
        for entry in [source.paragraph.as_deref(), source.direct.as_deref()]
            .into_iter()
            .flatten()
        {
            style.overlay(entry);
        }
        style
    }

    /// Borrow unchanged declarations. Only edited properties need a private copy
    /// during export, regardless of the amount of text in this box.
    pub fn source_for<'r>(
        self,
        slot: Option<&Placeholder>,
        local: &TextLevels,
        run: &'r SlideTextRun,
    ) -> Option<std::borrow::Cow<'r, RunSource>> {
        let mut source = std::borrow::Cow::Borrowed(run.source.as_deref()?);
        let mut expected = SlideTextRun::default();
        self.resolved(slot, local, &source)
            .project(&mut expected, self.theme, self.colors, 0);
        macro_rules! capture {
            ($layer:ident, $actual:ident, $baseline:ident; $($field:ident),+) => {
                $(if $actual.$field != $baseline.$field {
                    let style = source.to_mut().$layer.get_or_insert_with(Default::default);
                    style.$field = $actual.$field.clone().into();
                })+
            };
        }
        capture!(direct, run, expected;
            bold,
            italic,
            underline,
            strikethrough,
            font_size,
            font_family
        );
        if run.color != expected.color {
            source
                .to_mut()
                .direct
                .get_or_insert_with(Default::default)
                .color = run.color.clone().map(Into::into);
        }
        if let (Some(p), Some(e)) = (&run.paragraph, &expected.paragraph) {
            capture!(paragraph, p, e; alignment, rtl, space_before_points, space_after_points);
            // Fixed and proportional line heights replace one another.
            if (p.line_height, p.line_height_points) != (e.line_height, e.line_height_points) {
                let paragraph = source
                    .to_mut()
                    .paragraph
                    .get_or_insert_with(Default::default);
                paragraph.line_height = p.line_height;
                paragraph.line_height_points = p.line_height_points;
            }
        }
        Some(source)
    }

    fn rebase_runs(
        self,
        runs: &mut [SlideTextRun],
        slot: Option<&Placeholder>,
        levels: &TextLevels,
        after: Self,
    ) {
        for run in runs {
            let Some(source) = self.source_for(slot, levels, run) else {
                continue;
            };
            let style = after.resolved(slot, levels, &source);
            if let std::borrow::Cow::Owned(updated) = source {
                run.source = Some(Box::new(updated));
            }
            let index = run.paragraph.as_ref().map_or(0, |p| p.index);
            style.project(run, after.theme, after.colors, index);
        }
    }
    pub(super) fn rebase_cells(self, cells: &mut [SlideTableCell], after: Self) {
        for cell in cells {
            self.local_only().rebase_runs(
                &mut cell.content,
                None,
                &cell.text_levels,
                after.local_only(),
            );
        }
    }
    pub(super) fn rebase(self, elements: &mut [SlideElement], after: Self) {
        for element in elements {
            match element {
                SlideElement::Group(g) => self.rebase(&mut g.elements, after),
                SlideElement::TextBox(tb) => self.rebase_runs(
                    &mut tb.content,
                    tb.placeholder.as_ref(),
                    &tb.text_levels,
                    after,
                ),
                SlideElement::Table(table) => self.rebase_cells(&mut table.cells, after),
                _ => {}
            }
        }
    }
}

impl Presentation {
    pub fn set_master_text_style(
        &mut self,
        id: u32,
        kind: &str,
        level: u8,
        style: TextStyle,
    ) -> Result<(), String> {
        if !matches!(kind, "title" | "body" | "other") || level > 9 || !style.valid() {
            return Err("Invalid master text style".into());
        }
        let master = self
            .masters
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or("Missing slide master")?;
        let old = master.text_styles.clone();
        let levels = master.text_styles.entry(kind.into()).or_default();
        if style == TextStyle::default() {
            levels.remove(&level);
            if levels.is_empty() {
                master.text_styles.remove(kind);
            }
        } else {
            levels.insert(level, style);
        }
        let layouts: BTreeMap<_, _> = master.layouts.iter().map(|l| (l.id, l)).collect();
        for page in &mut self.slides {
            let Some(layout) = page.layout_id.and_then(|id| layouts.get(&id)) else {
                continue;
            };
            let after = TextCascade::new(master, layout, &self.theme, page.color_map);
            let mut before = after;
            if let Some(template) = &mut before.template {
                template.styles = &old;
            }
            before.rebase(&mut page.elements, after);
        }
        Ok(())
    }

    pub fn set_theme(&mut self, theme: PresentationTheme) {
        let old = std::mem::replace(&mut self.theme, theme);
        for page in &mut self.slides {
            let linked = page.layout_id.and_then(|id| {
                self.masters
                    .iter()
                    .find_map(|m| Some((m, m.layouts.iter().find(|l| l.id == id)?)))
            });
            if linked.is_some_and(|(m, _)| m.theme.is_some()) {
                continue;
            }
            let before = linked.map_or_else(
                || TextCascade::local(&old, page.color_map.standalone()),
                |(m, l)| TextCascade::new(m, l, &old, page.color_map),
            );
            before.rebase(
                &mut page.elements,
                TextCascade {
                    theme: &self.theme,
                    ..before
                },
            );
        }
        for master in self.masters.iter_mut().filter(|m| m.theme.is_none()) {
            let rebase = |elements: &mut [SlideElement], colors| {
                TextCascade::local(&old, colors)
                    .rebase(elements, TextCascade::local(&self.theme, colors));
            };
            rebase(&mut master.decorations, master.color_map);
            for layout in &mut master.layouts {
                rebase(
                    &mut layout.decorations,
                    layout.color_map.resolve(master.color_map, master.color_map),
                );
            }
        }
    }
}

impl TextBox {
    pub fn validate_text_sources(&self) -> Result<(), String> {
        if self.text_levels.iter().any(|(i, s)| *i > 9 || !s.valid())
            || self
                .content
                .iter()
                .filter_map(|r| r.source.as_ref())
                .any(|source| {
                    source.level > 8
                        || [source.paragraph.as_deref(), source.direct.as_deref()]
                            .into_iter()
                            .flatten()
                            .any(|s| !s.valid())
                })
        {
            return Err("Invalid slide text style".into());
        }
        Ok(())
    }
}
