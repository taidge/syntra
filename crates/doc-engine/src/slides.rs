#[path = "slide_colors.rs"]
mod colors;
#[path = "drawing_color.rs"]
mod drawing_color;
pub use colors::*;
pub use drawing_color::{ColorTransform, DrawingColor};
#[path = "slide_order.rs"]
mod order;
pub use order::{SlideEdit, SlideSection};
#[path = "slide_geometry.rs"]
mod geometry;
pub use geometry::{Flip, GroupTransform, SlideRect};
#[path = "slide_paint.rs"]
mod slide_paint;
use serde::{Deserialize, Serialize};
pub use slide_paint::*;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Presentation
// ---------------------------------------------------------------------------

/// A Slides presentation — similar to PowerPoint / Google Slides.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Presentation {
    pub id: Uuid,
    pub title: String,
    pub slides: Vec<Slide>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<SlideSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masters: Vec<SlideMaster>,
    #[serde(default)]
    pub theme: PresentationTheme,
    pub metadata: PresentationMetadata,
}

/// Presentation-level metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresentationMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_properties: Option<Box<crate::ExtendedProperties>>,
    pub author: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub modified_at: chrono::DateTime<chrono::Utc>,
    /// Slide width in pixels (default 1920).
    pub slide_width: f32,
    /// Slide height in pixels (default 1080).
    pub slide_height: f32,
    /// Fidelity limitations of a non-native import; the uploaded original remains available.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_warnings: Vec<String>,
    /// Revision of the external PPTX importer used to create this document.
    #[serde(default)]
    pub pptx_import_revision: u32,
}

impl Default for PresentationMetadata {
    fn default() -> Self {
        let now = chrono::Utc::now();
        Self {
            extended_properties: None,
            author: None,
            created_at: now,
            modified_at: now,
            slide_width: 1920.0,
            slide_height: 1080.0,
            import_warnings: Vec::new(),
            pptx_import_revision: 0,
        }
    }
}

impl Presentation {
    /// Create a new presentation with one blank title slide.
    pub fn new(title: String) -> Self {
        let title_slide = Slide::new(SlideLayout::TitleSlide);
        Self {
            id: Uuid::new_v4(),
            title,
            slides: vec![title_slide],
            sections: Vec::new(),
            masters: Vec::new(),
            theme: PresentationTheme::default(),
            metadata: PresentationMetadata::default(),
        }
    }

    /// Preserve imported page numbers. Native pages use their stable UUID,
    /// with deterministic collision resolution independent of display order.
    pub fn pptx_slide_ids(&self) -> Result<Vec<u32>, String> {
        self.validate_layouts()?;
        order::validate(&self.sections, self.slides.len())?;
        const FIRST: u32 = 256;
        const LIMIT: u32 = 1 << 31;
        let mut claimed = std::collections::HashSet::new();
        let mut result = vec![0; self.slides.len()];
        let mut native = Vec::new();
        for (i, slide) in self.slides.iter().enumerate() {
            if let Some(id) = slide.pptx_id {
                if !(FIRST..LIMIT).contains(&id) || !claimed.insert(id) {
                    return Err(format!("Invalid or duplicate presentation slide ID {id}"));
                }
                result[i] = id;
            } else {
                native.push((slide.id, i));
            }
        }
        native.sort_unstable();
        let mut spare = FIRST;
        for (uuid, i) in native {
            let preferred = FIRST + (uuid.as_u128() as u32) % (LIMIT - FIRST);
            result[i] = if claimed.insert(preferred) {
                preferred
            } else {
                while !claimed.insert(spare) {
                    spare += 1;
                }
                spare
            };
        }
        Ok(result)
    }

    /// Get the total number of elements across all slides (counting
    /// elements inside groups recursively).
    pub fn total_elements(&self) -> usize {
        self.slides
            .iter()
            .map(|s| count_slide_elements(&s.elements))
            .sum()
    }

    /// Apply a transition to all slides in the presentation.
    pub fn apply_transition_all(&mut self, transition: Transition) {
        for slide in &mut self.slides {
            slide.transition = Some(transition.clone());
        }
    }

    /// Get speaker notes for all slides as `(slide_index, notes_text)`.
    ///
    /// Only includes slides that have non-empty notes.
    pub fn all_notes(&self) -> Vec<(usize, &str)> {
        self.slides
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.notes.is_empty())
            .map(|(i, s)| (i, s.notes.as_str()))
            .collect()
    }

    /// Find all slides that contain the given text query.
    ///
    /// Returns the indices of matching slides.
    pub fn find_text(&self, query: &str) -> Vec<usize> {
        self.slides
            .iter()
            .enumerate()
            .filter(|(_, slide)| slide_contains_text(slide, query))
            .map(|(i, _)| i)
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Slide
// ---------------------------------------------------------------------------

/// A single slide in a presentation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Slide {
    #[serde(default, skip_serializing_if = "ColorOverride::inherited")]
    pub color_map: ColorOverride,
    pub id: Uuid,
    /// The numeric identifier from p:sldIdLst, independent of the part URI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pptx_id: Option<u32>,
    pub elements: Vec<SlideElement>,
    #[serde(default, skip_serializing_if = "Background::inherited")]
    pub background: Background,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_master_shapes: bool,
    pub transition: Option<Transition>,
    #[serde(default)]
    pub animations: Vec<Animation>,
    pub notes: String,
    pub layout: SlideLayout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_id: Option<u32>,
}

impl Slide {
    /// Create a new empty slide with the given layout.
    pub fn new(layout: SlideLayout) -> Self {
        Self {
            color_map: ColorOverride::Inherit,
            pptx_id: None,
            id: Uuid::new_v4(),
            elements: Vec::new(),
            hide_master_shapes: false,
            background: Background::Solid("#FFFFFF".into()),
            transition: None,
            animations: Vec::new(),
            notes: String::new(),
            layout,
            layout_id: None,
        }
    }

    /// Add a text box and return its id.
    pub fn add_text_box(&mut self, x: f32, y: f32, width: f32, height: f32, text: &str) -> Uuid {
        let body = TextBox::new(x, y, width, height, text);
        let id = body.id;
        self.elements.push(SlideElement::TextBox(body));
        id
    }

    /// Add an image element and return its id.
    pub fn add_image(&mut self, x: f32, y: f32, width: f32, height: f32, url: &str) -> Uuid {
        let id = Uuid::new_v4();
        self.elements.push(SlideElement::Image(SlideImage {
            alpha_modifiers: Vec::new(),
            flip: Default::default(),
            id,
            x,
            y,
            width,
            height,
            rotation: 0.0,
            url: url.to_owned(),
            alt_text: String::new(),
            crop: None,
        }));
        id
    }

    /// Add a shape element and return its id.
    pub fn add_shape(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        shape_type: ShapeType,
    ) -> Uuid {
        let id = Uuid::new_v4();
        self.elements.push(SlideElement::Shape(Shape {
            text_layout: None,
            flip: Default::default(),
            id,
            x,
            y,
            width,
            height,
            rotation: 0.0,
            shape_type,
            fill_color: None,
            border: None,
            text: None,
        }));
        id
    }
}

// ---------------------------------------------------------------------------
// Slide elements
// ---------------------------------------------------------------------------

/// A visual element placed on a slide.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
#[allow(
    clippy::large_enum_variant,
    reason = "SlideElement constructors expose the owned element types in the public API"
)]
pub enum SlideElement {
    TextBox(TextBox),
    Image(SlideImage),
    Shape(Shape),
    Chart(SlideChart),
    Table(SlideTable),
    Video(SlideVideo),
    Group(ElementGroup),
}

/// Explicit editing targets. Imported annotations and free text are not placeholders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextBoxRole {
    Title,
    Body,
    Other,
}

/// A placeholder slot is scoped to its slide layout, not to the shape tree.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Placeholder {
    pub index: u32,
    pub kind: String,
}

/// A text box on a slide.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextBox {
    #[serde(
        default,
        deserialize_with = "crate::index_map::<_, u8, TextStyle, _>",
        skip_serializing_if = "TextLevels::is_empty"
    )]
    pub text_levels: TextLevels,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<Placeholder>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inherits_geometry: bool,
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TextBoxRole>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default, skip_serializing_if = "Flip::is_none")]
    pub flip: Flip,
    pub rotation: f32,
    pub content: Vec<SlideTextRun>,
    pub background_color: Option<SlideColor>,
    pub border: Option<SlideBorder>,
    pub padding: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_layout: Option<SlideTextLayout>,
}

impl TextBox {
    fn new(x: f32, y: f32, width: f32, height: f32, text: &str) -> Self {
        Self {
            id: Uuid::new_v4(),
            text_levels: TextLevels::new(),
            role: Some(TextBoxRole::Other),
            placeholder: None,
            inherits_geometry: false,
            x,
            y,
            width,
            height,
            flip: Flip::default(),
            rotation: 0.0,
            content: vec![SlideTextRun::plain(text)],
            background_color: None,
            border: None,
            padding: 8.0,
            text_layout: None,
        }
    }
}

impl SlideElement {
    pub fn id(&self) -> Uuid {
        match self {
            Self::TextBox(v) => v.id,
            Self::Image(v) => v.id,
            Self::Shape(v) => v.id,
            Self::Chart(v) => v.id,
            Self::Table(v) => v.id,
            Self::Video(v) => v.id,
            Self::Group(v) => v.id,
        }
    }

    fn collect_ids(&self, ids: &mut std::collections::HashSet<Uuid>) {
        ids.insert(self.id());
        if let Self::Group(group) = self {
            for child in &group.elements {
                child.collect_ids(ids);
            }
        }
    }

    /// Default geometry and typography for a newly inserted slide text field.
    pub fn text_field(role: TextBoxRole, text: &str) -> Self {
        let title = role == TextBoxRole::Title;
        let (y, height, size) = if title {
            (100., 160., 44.)
        } else {
            (300., 600., 24.)
        };
        let mut body = TextBox::new(120., y, 1680., height, text);
        body.role = Some(role);
        body.content[0].bold = title;
        body.content[0].font_size = Some(size);
        Self::TextBox(body)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum VerticalOverflow {
    #[default]
    Overflow,
    Clip,
    Ellipsis,
}

/// Text-body properties that cannot be represented by styled runs alone.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideTextLayout {
    #[serde(default)]
    pub clip_horizontal: bool,
    #[serde(default)]
    pub vertical_overflow: VerticalOverflow,
    pub wrap: bool,
    pub vertical_alignment: String,
    pub inset_left: f32,
    pub inset_right: f32,
    pub inset_top: f32,
    pub inset_bottom: f32,
}

/// DrawingML paragraph properties; point sizes retain the same unit as fonts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideParagraphStyle {
    pub index: u32,
    pub alignment: String,
    /// Base writing direction, independent of physical paragraph alignment.
    #[serde(default)]
    pub rtl: bool,
    pub line_height: Option<f32>,
    pub line_height_points: Option<f32>,
    pub space_before_points: Option<f32>,
    pub space_after_points: Option<f32>,
}

/// An image placed on a slide.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideImage {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alpha_modifiers: Vec<u32>,
    pub id: Uuid,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default, skip_serializing_if = "Flip::is_none")]
    pub flip: Flip,
    pub rotation: f32,
    pub url: String,
    pub alt_text: String,
    pub crop: Option<Crop>,
}

/// A geometric shape, optionally containing text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shape {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_layout: Option<SlideTextLayout>,
    pub id: Uuid,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default, skip_serializing_if = "Flip::is_none")]
    pub flip: Flip,
    pub rotation: f32,
    pub shape_type: ShapeType,
    pub fill_color: Option<SlideColor>,
    pub border: Option<SlideBorder>,
    pub text: Option<Vec<SlideTextRun>>,
}

/// Supported geometric shape types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeType {
    Rectangle,
    RoundedRectangle,
    Circle,
    Ellipse,
    Triangle,
    Arrow,
    Star,
    Diamond,
    Pentagon,
    Hexagon,
    Line,
    CurvedLine,
}

/// Normalized rightArrow preset vertices with the DrawingML default
/// adjustment: the arrowhead is half the shape height, bounded by its width.
pub fn default_right_arrow_points(width: f64, height: f64) -> Vec<(f64, f64)> {
    if !width.is_finite() || !height.is_finite() {
        return Vec::new();
    }
    let width = width.max(0.);
    let head = (height.max(0.) / 2.).min(width);
    let shoulder = if width > 0. {
        (width - head) / width
    } else {
        0.
    };
    vec![
        (0., 0.25),
        (shoulder, 0.25),
        (shoulder, 0.),
        (1., 0.5),
        (shoulder, 1.),
        (shoulder, 0.75),
        (0., 0.75),
    ]
}

/// A chart embedded on a slide.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideChart {
    #[serde(default)]
    pub rotation: f32,
    #[serde(default, skip_serializing_if = "Flip::is_none")]
    pub flip: Flip,
    pub id: Uuid,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub chart_type: ChartType,
    pub data: ChartData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workbook: Option<Box<crate::calc::ChartWorkbook>>,
}

impl SlideChart {
    /// Recompute the preview after a workbook edit. Commit only a complete
    /// projection so a rejected edit cannot leave stale caches in the deck.
    pub fn edit_workbook(
        &mut self,
        edit: impl FnOnce(&mut crate::calc::Workbook),
    ) -> Result<(), String> {
        let mut source = self
            .workbook
            .clone()
            .ok_or("Chart has no embedded workbook")?;
        edit(&mut source.book);
        self.data = source.refresh(self.chart_type, &self.data, 100_000)?.data;
        self.workbook = Some(source);
        Ok(())
    }
}

/// Supported chart types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChartType {
    Bar,
    Line,
    Pie,
    Doughnut,
    Scatter,
    Area,
}

/// Chart data: labels (x-axis) + one or more datasets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartData {
    pub labels: Vec<String>,
    pub datasets: Vec<Dataset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<ChartPresentation>,
}

/// Native chart presentation, kept separate from numeric data for recalculation.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChartPresentation {
    pub title: Option<String>,
    pub show_legend: bool,
    pub legend_position: String,
    pub labels: ChartLabels,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub series_labels: Vec<ChartLabels>,
    /// Per-series numeric cache format, or one format per point when the
    /// source cells have different formats.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub value_formats: Vec<Vec<String>>,
    pub date1904: bool,
    pub category_axis: ChartAxis,
    pub value_axis: ChartAxis,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub title_font_size: Option<f32>,
    pub point_colors: Vec<Vec<Option<SlideColor>>>,
    pub vary_colors: bool,
    pub scatter_style: Option<String>,
    pub horizontal: bool,
    pub grouping: Option<String>,
    pub gap_width: Option<f32>,
    pub first_slice_angle: Option<f32>,
    pub hole_size: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChartLabels {
    pub defaults: ChartLabelStyle,
    #[serde(
        deserialize_with = "crate::index_map::<_, u32, ChartLabelStyle, _>",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub points: std::collections::BTreeMap<u32, ChartLabelStyle>,
}

/// Unspecified attributes inherit from the series or chart, including
/// explicitly disabled flags. A deleted point still occupies its index.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct ChartLabelStyle {
    pub delete: Option<bool>,
    pub show_value: Option<bool>,
    pub show_percent: Option<bool>,
    pub show_category: Option<bool>,
    pub show_series: Option<bool>,
    pub position: Option<String>,
    pub number_format: Option<String>,
    pub source_linked: bool,
    pub separator: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChartAxis {
    pub reversed: bool,
    pub title: Option<String>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub major_unit: Option<f64>,
    pub hidden: bool,
    pub number_format: Option<String>,
    pub major_gridlines: bool,
    pub grid_color: Option<SlideColor>,
    pub grid_width: Option<f32>,
}

/// A DrawingML table retains a rectangular grid and explicit merged cells.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideTable {
    pub id: Uuid,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub column_widths: Vec<f32>,
    pub row_heights: Vec<f32>,
    pub cells: Vec<SlideTableCell>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideTableCell {
    #[serde(
        default,
        deserialize_with = "crate::index_map::<_, u8, TextStyle, _>",
        skip_serializing_if = "TextLevels::is_empty"
    )]
    pub text_levels: TextLevels,
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub column_span: usize,
    pub content: Vec<SlideTextRun>,
    pub background_color: Option<SlideColor>,
    pub text_layout: SlideTextLayout,
    #[serde(default)]
    pub borders: TableCellBorders,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TableCellBorders {
    pub top: Option<SlideBorder>,
    pub right: Option<SlideBorder>,
    pub bottom: Option<SlideBorder>,
    pub left: Option<SlideBorder>,
}

#[path = "slide_table.rs"]
mod slide_table;
pub use slide_table::*;

pub fn table_borders_svg(
    value: &serde_json::Value,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> String {
    let mut svg = String::new();
    for (edge, (x1, y1, x2, y2)) in [
        ("top", (x, y, x + width, y)),
        ("right", (x + width, y, x + width, y + height)),
        ("bottom", (x, y + height, x + width, y + height)),
        ("left", (x, y, x, y + height)),
    ] {
        let border = &value["cell_borders"][edge];
        let Some(color) = border["color"]
            .as_str()
            .and_then(DrawingColor::from_css)
            .map(DrawingColor::css)
        else {
            continue;
        };
        let stroke = border["width"]
            .as_f64()
            .filter(|n| n.is_finite())
            .unwrap_or(1.)
            .clamp(0., 1000.);
        svg.push_str(&format!("<line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" stroke=\"{color}\" stroke-width=\"{stroke}\"/>"));
    }
    svg
}

/// A single series within a chart.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dataset {
    pub name: String,
    /// Numeric X coordinates in point order. An omitted axis is ordinal.
    /// A missing individual coordinate is a gap and never shifts later points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_values: Option<Vec<Option<f64>>>,
    pub values: Vec<f64>,
    pub color: Option<SlideColor>,
}

/// A video element on a slide.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideVideo {
    #[serde(default)]
    pub rotation: f32,
    #[serde(default, skip_serializing_if = "Flip::is_none")]
    pub flip: Flip,
    pub id: Uuid,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub url: String,
    /// The poster is an independent picture fill, never the video stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alpha_modifiers: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<Crop>,
    pub autoplay: bool,
}

/// A group of slide elements treated as a single unit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ElementGroup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<GroupTransform>,
    pub id: Uuid,
    pub elements: Vec<SlideElement>,
}

// ---------------------------------------------------------------------------
// Styling & layout helpers
// ---------------------------------------------------------------------------

/// A styled run of text used inside slide elements.
///
/// This mirrors [`crate::writer::TextRun`] but is a standalone type to keep
/// the modules decoupled.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SlideTextRun {
    /// Sparse declarations, independent of the resolved fields used by renderers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Box<RunSource>>,
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub color: Option<String>,
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraph: Option<SlideParagraphStyle>,
    /// A separator retained in plain text but replaced by a paragraph in layout.
    #[serde(default)]
    pub paragraph_break: bool,
}

impl SlideTextRun {
    /// Create a plain (unformatted) text run.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }
}

/// A border used on slide elements.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlideBorder {
    pub color: SlideColor,
    pub width: f32,
}

/// Crop insets (fractions 0.0 – 1.0 from each edge).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Crop {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

#[path = "slide_background.rs"]
mod backgrounds;
pub use backgrounds::*;

#[path = "slide_transition.rs"]
mod transition;
pub use transition::*;

#[path = "slide_animation.rs"]
mod animation;
#[path = "slide_objects.rs"]
mod objects;
pub use animation::*;
#[path = "slide_motion.rs"]
mod motion;
pub use motion::motion_projector;

#[path = "slide_masters.rs"]
mod masters;
pub use masters::*;
#[path = "slide_text_styles.rs"]
mod text_styles;
pub use text_styles::*;

/// Theme colours/fonts persisted with the presentation and emitted as an
/// OOXML theme part.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PresentationTheme {
    pub name: String,
    pub primary_color: String,
    pub secondary_color: String,
    pub accent_colors: [String; 6],
    pub light1: String,
    pub light2: String,
    pub hyperlink: String,
    pub followed_hyperlink: String,
    pub heading_font: String,
    pub body_font: String,
}

impl Default for PresentationTheme {
    fn default() -> Self {
        Self {
            name: "syntra Light".to_string(),
            primary_color: "#2563EB".to_string(),
            secondary_color: "#0F172A".to_string(),
            light1: "#FFFFFF".into(),
            light2: "#F1F5F9".into(),
            hyperlink: "#0563C1".into(),
            followed_hyperlink: "#954F72".into(),
            accent_colors: [
                "#2563EB".to_string(),
                "#7C3AED".to_string(),
                "#059669".to_string(),
                "#D97706".to_string(),
                "#DC2626".to_string(),
                "#0891B2".to_string(),
            ],
            heading_font: "Aptos Display".to_string(),
            body_font: "Aptos".to_string(),
        }
    }
}

/// Pre-defined slide layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlideLayout {
    Blank,
    TitleSlide,
    TitleAndContent,
    TwoColumn,
    SectionHeader,
    TitleOnly,
}

// ---------------------------------------------------------------------------
// Helpers for Presentation operations
// ---------------------------------------------------------------------------

/// Recursively count elements (groups contain nested elements).
fn count_slide_elements(elements: &[SlideElement]) -> usize {
    elements
        .iter()
        .map(|e| match e {
            SlideElement::Group(group) => 1 + count_slide_elements(&group.elements),
            _ => 1,
        })
        .sum()
}

/// Check whether a slide contains the query text in any text element.
fn slide_contains_text(slide: &Slide, query: &str) -> bool {
    let lower_query = query.to_lowercase();
    // Check notes.
    if slide.notes.to_lowercase().contains(&lower_query) {
        return true;
    }
    // Check elements recursively.
    elements_contain_text(&slide.elements, &lower_query)
}

fn elements_contain_text(elements: &[SlideElement], lower_query: &str) -> bool {
    for element in elements {
        match element {
            SlideElement::TextBox(tb) => {
                for run in &tb.content {
                    if run.text.to_lowercase().contains(lower_query) {
                        return true;
                    }
                }
            }
            SlideElement::Shape(shape) => {
                if let Some(ref runs) = shape.text {
                    for run in runs {
                        if run.text.to_lowercase().contains(lower_query) {
                            return true;
                        }
                    }
                }
            }
            SlideElement::Group(group) if elements_contain_text(&group.elements, lower_query) => {
                return true;
            }
            SlideElement::Table(table)
                if table
                    .cells
                    .iter()
                    .flat_map(|cell| &cell.content)
                    .any(|run| run.text.to_lowercase().contains(lower_query)) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_arrow_default_head_depends_on_height_instead_of_width() {
        let wide = default_right_arrow_points(310., 90.);
        assert!((wide[2].0 * 310. - 265.).abs() < 1e-9);
        let square = default_right_arrow_points(100., 100.);
        assert_eq!(square[2], (0.5, 0.));
        let tall = default_right_arrow_points(90., 310.);
        assert_eq!(tall[2], (0., 0.));
    }

    fn make_sample_presentation() -> Presentation {
        let mut pres = Presentation::new("Test Pres".into());
        // The first slide is already a TitleSlide.
        pres.slides[0].add_text_box(10.0, 10.0, 400.0, 50.0, "Welcome");
        pres.slides[0].notes = "Opening notes".into();

        let slide1 = pres.add_slide(SlideLayout::TitleAndContent);
        slide1.add_text_box(10.0, 10.0, 400.0, 50.0, "Slide Two Content");

        let slide2 = pres.add_slide(SlideLayout::Blank);
        slide2.add_text_box(20.0, 20.0, 300.0, 40.0, "Hello world");
        slide2.notes = "Blank slide notes".into();

        pres
    }

    #[test]
    fn test_duplicate_slide() {
        let mut pres = make_sample_presentation();
        let original_len = pres.slides.len();
        let new_index = pres.duplicate_slide(0).unwrap();
        assert_eq!(new_index, 1);
        assert_eq!(pres.slides.len(), original_len + 1);
        // The duplicated slide should have a different id.
        assert_ne!(pres.slides[0].id, pres.slides[1].id);
    }

    #[test]
    fn pptx_ids_reserve_imported_values_and_resolve_collisions_before_reorder() {
        let mut deck = make_sample_presentation();
        deck.slides[0].pptx_id = Some(256);
        deck.slides[1].id = Uuid::from_u128(2 << 32);
        deck.slides[2].id = Uuid::from_u128(1 << 32);
        assert_eq!(deck.pptx_slide_ids().unwrap(), [256, 258, 257]);
        deck.reorder_slide(1, 2);
        assert_eq!(deck.pptx_slide_ids().unwrap(), [256, 257, 258]);
    }

    #[test]
    fn test_duplicate_slide_out_of_bounds() {
        let mut pres = make_sample_presentation();
        assert!(pres.duplicate_slide(100).is_none());
    }

    #[test]
    fn test_total_elements() {
        let pres = make_sample_presentation();
        let total = pres.total_elements();
        // 1 element on first slide + 1 on second + 1 on third = 3
        assert_eq!(total, 3);
    }

    #[test]
    fn editing_presets_roundtrip_as_typed_slide_elements_and_transitions() {
        for (role, size, y) in [
            (TextBoxRole::Title, 44., 100.),
            (TextBoxRole::Body, 24., 300.),
        ] {
            let json = serde_json::to_value(SlideElement::text_field(role, "Typed")).unwrap();
            let SlideElement::TextBox(body) = serde_json::from_value(json).unwrap() else {
                panic!()
            };
            assert_eq!(body.role, Some(role));
            assert_eq!(body.y, y);
            assert_eq!(body.content[0].font_size, Some(size));
            assert_eq!(body.content[0].bold, role == TextBoxRole::Title);
        }
        for key in Transition::EFFECTS {
            let preset = Transition::preset(key).unwrap();
            assert_eq!(preset.duration_ms, Some(500));
            assert_eq!(serde_json::to_value(preset.effect).unwrap()["kind"], key);
        }
        assert!(Transition::preset("none").is_none());
    }

    #[test]
    fn test_apply_transition_all() {
        let mut pres = make_sample_presentation();
        let fade = Transition::preset("fade").unwrap();
        pres.apply_transition_all(fade.clone());
        for slide in &pres.slides {
            assert_eq!(slide.transition.as_ref(), Some(&fade));
        }
    }

    #[test]
    fn test_all_notes() {
        let pres = make_sample_presentation();
        let notes = pres.all_notes();
        // Slides 0 and 2 have notes.
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].0, 0);
        assert_eq!(notes[0].1, "Opening notes");
        assert_eq!(notes[1].0, 2);
        assert_eq!(notes[1].1, "Blank slide notes");
    }

    #[test]
    fn test_find_text() {
        let pres = make_sample_presentation();
        let results = pres.find_text("welcome");
        assert_eq!(results, vec![0]);

        let results2 = pres.find_text("Hello world");
        assert_eq!(results2, vec![2]);

        let results3 = pres.find_text("nonexistent");
        assert!(results3.is_empty());
    }

    #[test]
    fn test_find_text_in_notes() {
        let pres = make_sample_presentation();
        let results = pres.find_text("Opening");
        assert_eq!(results, vec![0]);
    }
}
