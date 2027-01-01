//! Map a logical role once, directly to a physical slot in the theme.
use super::*;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Simple CSS colors and unmodified scheme names stay compact. Adjusted
/// scheme colors retain the ordered operations, never a cached display value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SlideColor {
    Plain(String),
    Adjusted {
        scheme: String,
        transforms: Vec<ColorTransform>,
    },
}

impl From<String> for SlideColor {
    fn from(value: String) -> Self {
        Self::Plain(value)
    }
}
impl From<&str> for SlideColor {
    fn from(value: &str) -> Self {
        Self::Plain(value.into())
    }
}
impl SlideColor {
    pub fn base(&self) -> &str {
        match self {
            Self::Plain(value) => value,
            Self::Adjusted { scheme, .. } => scheme,
        }
    }
    pub fn literal(&self) -> Option<DrawingColor> {
        match self {
            Self::Plain(value) => DrawingColor::from_css(value),
            _ => None,
        }
    }
    pub fn valid(&self) -> bool {
        match self {
            Self::Plain(v) => is_scheme_color(v) || DrawingColor::from_css(v).is_some(),
            Self::Adjusted { scheme, transforms } => {
                is_scheme_color(scheme)
                    && (1..=64).contains(&transforms.len())
                    && transforms.iter().all(|t| t.valid())
            }
        }
    }
    pub fn project(&self, theme: &PresentationTheme, map: ColorMap) -> String {
        let value = theme.resolve(map, self.base());
        match self {
            Self::Plain(_) => value.to_owned(),
            Self::Adjusted { transforms, .. } => DrawingColor::from_css(value)
                .filter(|_| self.valid())
                .map(|c| c.transform(transforms).css())
                .unwrap_or_else(|| "#000000".into()),
        }
    }
}

pub const THEME_SLOTS: [&str; 12] = [
    "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];
const ROLES: [&str; 12] = [
    "tx1", "bg1", "tx2", "bg2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

pub fn is_scheme_color(name: &str) -> bool {
    ROLES.contains(&name) || THEME_SLOTS[..4].contains(&name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BTreeMap<String,String>", into = "BTreeMap<String,String>")]
pub struct ColorMap([u8; 12]);

impl Default for ColorMap {
    fn default() -> Self {
        Self(std::array::from_fn(|i| i as u8))
    }
}

impl TryFrom<BTreeMap<String, String>> for ColorMap {
    type Error = String;
    fn try_from(attrs: BTreeMap<String, String>) -> Result<Self, String> {
        let mut result = Self::default();
        for (slot, role) in result.0.iter_mut().zip(ROLES) {
            let name = attrs
                .get(role)
                .ok_or_else(|| format!("Missing color mapping for {role}"))?;
            *slot = THEME_SLOTS
                .iter()
                .position(|v| v == name)
                .ok_or_else(|| format!("Invalid color mapping for {role}"))?
                as u8;
        }
        Ok(result)
    }
}

impl From<ColorMap> for BTreeMap<String, String> {
    fn from(map: ColorMap) -> Self {
        map.entries().map(|(k, v)| (k.into(), v.into())).collect()
    }
}

impl ColorMap {
    pub fn entries(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        ROLES
            .into_iter()
            .zip(self.0.map(|idx| THEME_SLOTS[idx as usize]))
    }
    pub fn target(self, role: &str) -> &str {
        self.entries()
            .find(|(key, _)| *key == role)
            .map_or(role, |(_, slot)| slot)
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorOverride {
    #[default]
    Inherit,
    Master,
    Override(ColorMap),
}

impl ColorOverride {
    pub fn inherited(&self) -> bool {
        matches!(self, Self::Inherit)
    }
    pub fn resolve(self, master: ColorMap, inherited: ColorMap) -> ColorMap {
        match self {
            Self::Master => master,
            Self::Inherit => inherited,
            Self::Override(map) => map,
        }
    }
    pub fn standalone(self) -> ColorMap {
        self.resolve(ColorMap::default(), ColorMap::default())
    }
}

impl SlideMaster {
    pub fn colors(&self, layout: &MasterLayout, page: ColorOverride) -> ColorMap {
        page.resolve(
            self.color_map,
            layout.color_map.resolve(self.color_map, self.color_map),
        )
    }
}

/// Resolve the selected page once. Keep large image and group values borrowed.
#[derive(Default)]
pub struct SlideColors {
    theme: PresentationTheme,
    master: ColorMap,
    layout: ColorMap,
    page: ColorMap,
}

#[derive(Clone, Copy)]
pub struct LayerColors<'a> {
    colors: &'a SlideColors,
    owner: ColorMap,
}

impl SlideColors {
    pub fn new(doc: &Value, slide: &Value) -> Self {
        let (m, l) = layout_nodes(doc, slide).unwrap_or((&Value::Null, &Value::Null));
        let theme = PresentationTheme::deserialize(&m["theme"])
            .or_else(|_| PresentationTheme::deserialize(&doc["theme"]))
            .unwrap_or_default();
        let master = ColorMap::deserialize(&m["color_map"]).unwrap_or_default();
        let layout = ColorOverride::deserialize(&l["color_map"])
            .unwrap_or_default()
            .resolve(master, master);
        let page = ColorOverride::deserialize(&slide["color_map"])
            .unwrap_or_default()
            .resolve(master, layout);
        Self {
            theme,
            master,
            layout,
            page,
        }
    }

    pub fn resolve<'a>(&'a self, value: &'a str) -> &'a str {
        self.theme.resolve(self.page, value)
    }

    fn project(&self, value: &Value) -> Option<String> {
        if let Some(name) = value.as_str() {
            return is_scheme_color(name).then(|| self.resolve(name).to_owned());
        }
        if value.is_object() {
            let color = SlideColor::deserialize(value).ok()?;
            return color.valid().then(|| color.project(&self.theme, self.page));
        }
        None
    }

    pub fn background<'a>(&self, bg: &'a Value) -> Cow<'a, Value> {
        let mut result = Cow::Borrowed(bg);
        if let Some(color) = self.project(&bg["Solid"]) {
            result.to_mut()["Solid"] = color.into();
        }
        for key in ["foreground", "background"] {
            if let Some(color) = self.project(&bg["Pattern"][key]) {
                result.to_mut()["Pattern"][key] = color.into();
            }
        }
        for (i, stop) in bg["Gradient"]["stops"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(color) = self.project(&stop["color"]) {
                result.to_mut()["Gradient"]["stops"][i]["color"] = color.into();
            }
        }
        result
    }

    pub fn page(&self) -> LayerColors<'_> {
        LayerColors {
            colors: self,
            owner: self.page,
        }
    }

    // Shared drawings never become page objects or animation targets.
    pub fn elements<'a>(
        &'a self,
        doc: &'a Value,
        slide: &'a Value,
        include_page: bool,
    ) -> impl Iterator<Item = (&'a Value, LayerColors<'a>)> {
        let (m, l) = layout_nodes(doc, slide).unwrap_or((&Value::Null, &Value::Null));
        let templates = slide["hide_master_shapes"] != true;
        [
            (
                templates && l["hide_master_shapes"] != true,
                &m["decorations"],
                self.master,
            ),
            (templates, &l["decorations"], self.layout),
            (include_page, &slide["elements"], self.page),
        ]
        .into_iter()
        .filter(|(visible, _, _)| *visible)
        .flat_map(move |(_, objects, owner)| {
            objects.as_array().into_iter().flatten().map(move |obj| {
                (
                    obj,
                    LayerColors {
                        colors: self,
                        owner,
                    },
                )
            })
        })
    }
}

impl LayerColors<'_> {
    pub fn chart_color(self, value: &Value) -> Option<String> {
        self.colors.project(value)
    }
    pub(super) fn table_text(self, cells: &mut [SlideTableCell]) {
        if self.owner != self.colors.page {
            let t = &self.colors.theme;
            TextCascade::local(t, self.owner)
                .rebase_cells(cells, TextCascade::local(t, self.colors.page))
        }
    }

    pub fn element<'a>(self, node: &'a Value) -> Cow<'a, Value> {
        let mut result = Cow::Borrowed(node);
        if self.owner != self.colors.page
            && node["type"] == "TextBox"
            && let Ok(mut text) = SlideElement::deserialize(node)
        {
            let theme = &self.colors.theme;
            TextCascade::local(theme, self.owner).rebase(
                std::slice::from_mut(&mut text),
                TextCascade::local(theme, self.colors.page),
            );
            if let Ok(value) = serde_json::to_value(text) {
                result = Cow::Owned(value);
            }
        }
        for path in [
            "/fill_color",
            "/background_color",
            "/border/color",
            "/cell_borders/top/color",
            "/cell_borders/right/color",
            "/cell_borders/bottom/color",
            "/cell_borders/left/color",
        ] {
            if let Some(color) = node.pointer(path).and_then(|c| self.colors.project(c))
                && let Some(v) = result.to_mut().pointer_mut(path)
            {
                *v = color.into();
            }
        }
        result
    }
}

impl PresentationTheme {
    pub fn palette(&self) -> [&str; 12] {
        let [a, b, c, d, e, f] = &self.accent_colors;
        [
            &self.secondary_color,
            &self.light1,
            &self.primary_color,
            &self.light2,
            a,
            b,
            c,
            d,
            e,
            f,
            &self.hyperlink,
            &self.followed_hyperlink,
        ]
    }
    pub fn resolve<'a>(&'a self, colors: ColorMap, value: &'a str) -> &'a str {
        if value.starts_with('#') {
            return value;
        }
        let slot = colors.target(value);
        THEME_SLOTS
            .iter()
            .position(|s| *s == slot)
            .map_or(value, |i| self.palette()[i])
    }
}
