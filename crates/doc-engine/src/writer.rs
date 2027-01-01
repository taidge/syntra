use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Core document
// ---------------------------------------------------------------------------

/// A Writer document — rich text document similar to Word / Google Docs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriterDocument {
    pub id: Uuid,
    pub title: String,
    pub body: Vec<Block>,
    pub page_settings: PageSettings,
    #[serde(default)]
    pub professional: ProfessionalLayout,
    pub styles: Vec<Style>,
    pub metadata: DocumentMetadata,
}

// ---------------------------------------------------------------------------
// Blocks
// ---------------------------------------------------------------------------

/// Top-level content block inside a document.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Block {
    Paragraph(Paragraph),
    Heading(Heading),
    List(List),
    Table(Table),
    Image(ImageBlock),
    HorizontalRule,
    PageBreak,
    ColumnBreak {
        /// A break paragraph must not be joined to the next section's text.
        #[serde(default)]
        standalone: bool,
    },
    CodeBlock(CodeBlock),
    Blockquote(Blockquote),
}

/// Split explicit Word run breaks without discarding the style on either side.
/// A pending revision keeps the whole run until its decision is known.
pub fn split_run_breaks(
    runs: Vec<TextRun>,
    mut paragraph: impl FnMut(Vec<TextRun>) -> Block,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut segment = Vec::new();
    for mut run in runs {
        if !run.text.contains(['\u{000b}', '\u{000c}']) {
            segment.push(run);
            continue;
        }
        let text = std::mem::take(&mut run.text);
        for chunk in text.split_inclusive(['\u{000b}', '\u{000c}']) {
            let part = chunk.trim_end_matches(['\u{000b}', '\u{000c}']);
            if !part.is_empty() {
                let mut piece = run.clone();
                piece.text = part.to_owned();
                segment.push(piece);
            }
            if part != chunk {
                if !segment.is_empty() {
                    blocks.push(paragraph(std::mem::take(&mut segment)));
                }
                blocks.push(if chunk.ends_with('\u{000b}') {
                    Block::ColumnBreak { standalone: false }
                } else {
                    Block::PageBreak
                });
            }
        }
    }
    if !segment.is_empty() {
        blocks.push(paragraph(segment));
    }
    if let [Block::ColumnBreak { standalone }] = blocks.as_mut_slice() {
        *standalone = true;
    }
    blocks
}

/// A paragraph — one or more styled text runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Paragraph {
    pub id: Uuid,
    pub runs: Vec<TextRun>,
    pub alignment: Alignment,
    pub spacing: Spacing,
}

/// A heading (h1–h6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Heading {
    pub id: Uuid,
    pub level: u8,
    pub runs: Vec<TextRun>,
}

impl Heading {
    /// Point sizes for heading runs without an inherited or explicit size.
    pub const SIZES_PT: [u8; 6] = [24, 20, 18, 16, 14, 12];
}

/// An ordered or unordered list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct List {
    pub id: Uuid,
    pub ordered: bool,
    pub items: Vec<ListItem>,
}

/// A single item inside a [`List`]; may contain nested children.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListItem {
    pub runs: Vec<TextRun>,
    pub children: Vec<ListItem>,
    /// Imported list paragraphs have spacing/indentation just like body text.
    /// Old native lists retain their existing default appearance.
    #[serde(default)]
    pub layout: Option<ListItemLayout>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListItemLayout {
    pub spacing: Spacing,
    pub format: ParagraphFormat,
    pub label_font_family: Option<String>,
    pub label_font_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numbering: Option<ListPosition>,
}

/// A series can continue across multiple blocks and resume at a nested level.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ListPosition {
    pub series: usize,
    pub level: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListLevel {
    pub level: u32,
    pub start: u32,
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub legal: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub half_points: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<TabStop>,
    /// Zero-based ancestor that restarts this level. None means continuous.
    pub restart_after: Option<u32>,
    pub text: String,
}

/// A table (rows × columns).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub id: Uuid,
    pub rows: Vec<TableRow>,
    pub column_widths: Vec<f32>,
    #[serde(default, skip_serializing_if = "table::Sizing::is_empty")]
    pub sizing: table::Sizing,
    #[serde(default, skip_serializing_if = "table::Borders::is_empty")]
    pub borders: table::Borders,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
    /// Leading/trailing grid columns omitted from this row, not editable cells.
    #[serde(default)]
    pub grid_before: u32,
    #[serde(default)]
    pub grid_after: u32,
    #[serde(default)]
    pub keep_together: bool,
    #[serde(default)]
    pub repeat_header: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<RowHeight>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RowHeight {
    pub twips: u32,
    pub exact: bool,
}

/// Inline and line progression are independent of paragraph bidi direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFlow {
    Horizontal,
    VerticalRl,
    BottomUp,
    HorizontalRotated,
    VerticalRlRotated,
    VerticalLrRotated,
}

impl TextFlow {
    pub fn css(self) -> &'static str {
        match self {
            Self::Horizontal | Self::HorizontalRotated => "writing-mode:horizontal-tb;",
            Self::VerticalRl => "writing-mode:vertical-rl;",
            Self::BottomUp => "writing-mode:sideways-lr;",
            Self::VerticalRlRotated => "writing-mode:vertical-rl;text-orientation:sideways;",
            Self::VerticalLrRotated => "writing-mode:vertical-lr;text-orientation:sideways;",
        }
    }
}

pub mod table;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableCell {
    pub blocks: Vec<Block>,
    pub col_span: u32,
    pub row_span: u32,
    pub background_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<TableCellLayout>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableCellLayout {
    #[serde(default, skip_serializing_if = "table::Borders::is_empty")]
    pub borders: table::Borders,
    /// Physical rows below a vertical merge owner can have different edges.
    #[serde(
        default,
        deserialize_with = "crate::index_map::<_, u32, table::Borders, _>",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub continuation_borders: std::collections::BTreeMap<u32, table::Borders>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_flow: Option<TextFlow>,
    /// Top, right, bottom, left cell margins in points. None inherits the table.
    pub padding: [Option<f32>; 4],
    #[serde(default)]
    pub vertical_alignment: CellVerticalAlignment,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub enum CellVerticalAlignment {
    #[default]
    Top,
    Center,
    Bottom,
}

/// An inline/block image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageBlock {
    pub id: Uuid,
    pub url: String,
    pub alt_text: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub alignment: Alignment,
}

mod picture;
pub use picture::*;

/// A fenced code block with optional language tag.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeBlock {
    pub id: Uuid,
    pub language: Option<String>,
    pub code: String,
}

/// A blockquote containing nested blocks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Blockquote {
    pub id: Uuid,
    pub blocks: Vec<Block>,
}

// ---------------------------------------------------------------------------
// Inline styling
// ---------------------------------------------------------------------------

/// A contiguous run of text sharing the same formatting.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextRun {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<Box<InlineStyle>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rtl: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub complex_script: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Box<Picture>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<Box<DocumentNote>>,
    /// A field occupies one OBJECT regardless of the length of its label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<Box<FieldRun>>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub color: Option<String>,
    pub background_color: Option<String>,
    pub link: Option<String>,
    pub superscript: bool,
    pub subscript: bool,
}

impl TextRun {
    pub fn is_object(&self) -> bool {
        self.picture.is_some() || self.note.is_some() || self.field.is_some()
    }

    /// Create a plain (unformatted) text run.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Page & style settings
// ---------------------------------------------------------------------------

/// Physical page dimensions and margins (in millimetres).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageSettings {
    pub width_mm: f32,
    pub height_mm: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub margin_left: f32,
    pub orientation: Orientation,
}

impl PageSettings {
    /// A negative Word top/bottom margin fixes the body edge even if a running
    /// header/footer overlaps it. Keep the sign for export, use distance for layout.
    pub fn body_margins_mm(&self) -> [f32; 4] {
        [
            self.margin_top.abs(),
            self.margin_right,
            self.margin_bottom.abs(),
            self.margin_left,
        ]
    }
}

impl Default for PageSettings {
    /// ISO A4 (210 × 297 mm) with 25.4 mm (1 in) margins, portrait.
    fn default() -> Self {
        Self {
            width_mm: 210.0,
            height_mm: 297.0,
            margin_top: 25.4,
            margin_right: 25.4,
            margin_bottom: 25.4,
            margin_left: 25.4,
            orientation: Orientation::Portrait,
        }
    }
}

/// Page orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    Portrait,
    Landscape,
}

/// Text alignment within a block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Alignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Vertical spacing around a block (in points).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spacing {
    pub before: f32,
    pub after: f32,
    pub line_height: f32,
}

impl Default for Spacing {
    fn default() -> Self {
        Self {
            before: 0.0,
            after: 8.0,
            line_height: 1.15,
        }
    }
}

/// A named text style (e.g. "Normal", "Heading 1").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Style {
    pub name: String,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<String>,
}

/// Document-wide layout and field evaluation settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfessionalLayout {
    #[serde(default, skip_serializing_if = "FieldSymbols::is_empty")]
    pub field_symbols: FieldSymbols,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_tab_twips: Option<u32>,
    #[serde(default)]
    pub ignore_numbering_indent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<Box<WriterStyles>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub east_asia_language: Option<String>,
    /// Measured font line metrics used by Office proportional line spacing.
    /// Empty for older/native documents, which retain their existing defaults.
    #[serde(default)]
    pub font_metrics: std::collections::BTreeMap<String, FontMetrics>,
    /// Layout details not represented by the compact legacy paragraph model.
    /// Entries refer to stable block identities and remain optional in old JSON.
    #[serde(default)]
    pub paragraph_formats: Vec<ParagraphFormat>,
    /// Reused by every paragraph of the same numbering instance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub list_series: Vec<Vec<ListLevel>>,
    #[serde(default)]
    pub first_section: SectionLayout,
    #[serde(default)]
    pub even_and_odd_headers: bool,
    pub sections: Vec<DocumentSection>,
    pub table_of_contents: bool,
    pub bibliography: Vec<BibliographyEntry>,
    pub mail_merge_fields: Vec<MailMergeField>,
    pub revisions: Vec<DocumentRevision>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<DocumentComment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<DocumentBookmark>,
}

/// Positions are signed twips from the leading margin, including in RTL paragraphs.
/// Keep clear entries so a direct cancellation survives changes to an inherited stop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabStop {
    pub position: i32,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leader: Option<String>,
}

/// A paragraph base direction never sets the complex-script flag on its runs.
/// Keep the source so that re-export does not freeze a style on the paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ParagraphDirection {
    pub rtl: bool,
    pub inherited: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParagraphFormat {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<TabStop>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<ParagraphDirection>,
    pub block_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_id: Option<String>,
    pub first_line_indent_pt: Option<f32>,
    pub first_line_indent_chars: Option<f32>,
    pub start_indent_pt: Option<f32>,
    pub end_indent_pt: Option<f32>,
    /// Character units override point distances on each logical side independently.
    /// Preserve both values when supplied, including explicit zero overrides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_indent_chars: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_indent_chars: Option<f32>,
    /// True when the preview height was resolved from automatic grid spacing.
    /// False explicitly opts out. Fixed and minimum spacing are independent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snap_to_grid: Option<bool>,
    pub line_height_pt: Option<f32>,
    /// DOCX atLeast spacing allows each line to expand for the text it contains.
    pub line_height_at_least: bool,
    pub numbering_label: Option<String>,
    pub alignment: Option<Alignment>,
    pub contextual_spacing: Option<bool>,
    /// Keep the paragraph with its successor. An explicit false overrides
    /// the default heading behavior and any inherited paragraph style.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_next: Option<bool>,
    /// Headings do not carry the legacy Paragraph's Spacing record.
    pub spacing: Option<Spacing>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    /// OS/2 reports CP932/936/949/950; Word compatibility expands the font's
    /// ascent and height to 127% before adding its external leading.
    pub cjk: bool,
}

#[derive(Debug, Clone)]
pub struct FontLineBox {
    pub font_family: String,
    pub font_size: f32,
    pub line_height_pt: f32,
    pub baseline_pt: f32,
}

/// Resolve Office auto line spacing using font metrics, in integer twips.
/// Explicit/exact line spacing wins. No metrics means the legacy renderer
/// remains in charge, instead of guessing an arbitrary font-height ratio.
pub fn office_line_box(
    runs: &[TextRun],
    spacing: Spacing,
    format: Option<&ParagraphFormat>,
    metrics: &std::collections::BTreeMap<String, FontMetrics>,
) -> Option<FontLineBox> {
    if metrics.is_empty() || format.is_some_and(|format| format.line_height_at_least) {
        return None;
    }
    let mut selected: Option<(u64, String, f32)> = None;
    let mut max_descent = 0;
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        let family = run.font_family.as_deref()?;
        let raw_size = run.font_size.unwrap_or(12.);
        if !raw_size.is_finite() {
            return None;
        }
        let size = raw_size.clamp(1., 1000.);
        let normalized = family.trim().trim_matches(['\'', '"']).to_lowercase();
        let metric = metrics.get(&normalized).or_else(|| metrics.get(family))?;
        if ![metric.ascent, metric.descent, metric.line_gap]
            .iter()
            .all(|value| value.is_finite() && (0. ..=4.).contains(value))
        {
            return None;
        }
        let ascent = (metric.ascent * size * 20.).round() as u64;
        let descent = (metric.descent * size * 20.).round() as u64;
        let gap = (metric.line_gap * size * 20.).round() as u64;
        let height = if metric.cjk {
            (ascent + descent) * 127 / 100
        } else {
            ascent + descent
        } + gap;
        let ascent = if metric.cjk {
            ascent * 127 / 100
        } else {
            ascent
        } + gap;
        max_descent = max_descent.max(height - ascent);
        if selected
            .as_ref()
            .is_none_or(|(current, _, _)| ascent > *current)
        {
            selected = Some((ascent, family.to_owned(), size));
        }
    }
    let (ascent, font_family, font_size) = selected?;
    let height = ascent + max_descent;
    let spacing = format.and_then(|format| format.spacing).unwrap_or(spacing);
    let exact = format
        .and_then(|format| format.line_height_pt)
        .filter(|value| value.is_finite() && *value > 0.)
        .map(|value| value.clamp(1., 1000.));
    let line_height_pt = exact.unwrap_or_else(|| {
        let multiplier = if spacing.line_height.is_finite() {
            spacing.line_height.clamp(0.5, 10.)
        } else {
            1.15
        };
        let units = (multiplier * 240.).round() as u64;
        ((height * units / 240).max(20) as f32 / 20.).min(1000.)
    });
    let baseline_pt = if exact.is_some() {
        ascent as f32 / 20.
    } else {
        (ascent as f32 + line_height_pt * 20. - height as f32) / 20.
    }
    .clamp(0., line_height_pt);
    Some(FontLineBox {
        font_family,
        font_size,
        line_height_pt,
        baseline_pt,
    })
}

/// Drawing runs are top-aligned to the shared line box so browser font struts
/// cannot enlarge its height. Their relative offset restores one common Office
/// baseline without moving the line boxes or changing wrapping.
pub fn office_run_offset(
    run: &TextRun,
    line: &FontLineBox,
    metrics: &std::collections::BTreeMap<String, FontMetrics>,
) -> Option<f32> {
    let family = run.font_family.as_deref()?;
    let normalized = family.trim().trim_matches(['\'', '"']).to_lowercase();
    let metric = metrics.get(&normalized).or_else(|| metrics.get(family))?;
    if ![metric.ascent, metric.descent]
        .iter()
        .all(|v| v.is_finite() && (0. ..=4.).contains(v))
    {
        return None;
    }
    let size = run.font_size.unwrap_or(line.font_size);
    if !size.is_finite() {
        return None;
    }
    let size = size.clamp(1., 1000.);
    let browser_baseline =
        metric.ascent * size + (line.line_height_pt - (metric.ascent + metric.descent) * size) / 2.;
    Some((line.baseline_pt - browser_baseline).clamp(-8000., 8000.))
}

#[cfg(test)]
mod office_font_line_tests {
    use super::*;
    fn metrics() -> std::collections::BTreeMap<String, FontMetrics> {
        [
            (
                "simsun".into(),
                FontMetrics {
                    ascent: 220. / 256.,
                    descent: 36. / 256.,
                    line_gap: 36. / 256.,
                    cjk: true,
                },
            ),
            (
                "times new roman".into(),
                FontMetrics {
                    ascent: 1825. / 2048.,
                    descent: 443. / 2048.,
                    line_gap: 87. / 2048.,
                    cjk: false,
                },
            ),
        ]
        .into()
    }
    fn run(text: &str, family: &str) -> TextRun {
        TextRun {
            text: text.into(),
            font_family: Some(family.into()),
            font_size: Some(12.),
            ..Default::default()
        }
    }
    #[test]
    fn office_auto_spacing_uses_twips_and_per_run_ascent_descent_maxima() {
        let spacing = Spacing {
            before: 0.,
            after: 6.,
            line_height: 1.2,
        };
        assert_eq!(
            office_line_box(&[run("中文", "SimSun")], spacing, None, &metrics())
                .unwrap()
                .line_height_pt,
            20.25
        );
        assert_eq!(
            office_line_box(&[run("中文", "SimSun")], spacing, None, &metrics())
                .unwrap()
                .baseline_pt,
            18.1
        );
        assert_eq!(
            office_line_box(
                &[run("Latin", "Times New Roman")],
                spacing,
                None,
                &metrics()
            )
            .unwrap()
            .line_height_pt,
            16.55
        );
        assert_eq!(
            office_line_box(
                &[run("中文", "SimSun"), run("1.", "Times New Roman")],
                spacing,
                None,
                &metrics()
            )
            .unwrap()
            .line_height_pt,
            20.8
        );
        let exact = ParagraphFormat {
            line_height_pt: Some(20.),
            ..Default::default()
        };
        assert_eq!(
            office_line_box(&[run("中文", "SimSun")], spacing, Some(&exact), &metrics())
                .unwrap()
                .line_height_pt,
            20.
        );
        assert_eq!(
            office_line_box(&[run("中文", "SimSun")], spacing, Some(&exact), &metrics())
                .unwrap()
                .baseline_pt,
            14.75
        );
    }
    #[test]
    fn unknown_native_and_invalid_metric_data_use_the_legacy_fallback() {
        let run = run("中文", "SimSun");
        assert!(
            office_line_box(
                std::slice::from_ref(&run),
                Spacing::default(),
                None,
                &Default::default()
            )
            .is_none()
        );
        for value in [-1., 5., f32::INFINITY, f32::NAN] {
            let mut metrics = metrics();
            metrics.get_mut("simsun").unwrap().ascent = value;
            assert!(
                office_line_box(
                    std::slice::from_ref(&run),
                    Spacing::default(),
                    None,
                    &metrics
                )
                .is_none()
            );
        }
        let huge = ParagraphFormat {
            line_height_pt: Some(1e30),
            ..Default::default()
        };
        assert_eq!(
            office_line_box(&[run], Spacing::default(), Some(&huge), &metrics())
                .unwrap()
                .line_height_pt,
            1000.
        );
    }

    #[test]
    fn symbol_bullet_with_cjk_text_keeps_the_office_line_box() {
        let mut metrics = metrics();
        metrics.insert(
            "symbol".into(),
            FontMetrics {
                ascent: 2059. / 2048.,
                descent: 450. / 2048.,
                line_gap: 0.,
                cjk: false,
            },
        );
        let line = office_line_box(
            &[run("中文", "SimSun"), run("•", "Symbol")],
            Spacing {
                before: 0.,
                after: 6.,
                line_height: 1.2,
            },
            None,
            &metrics,
        )
        .unwrap();
        assert_eq!(line.line_height_pt, 20.85);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentSection {
    pub start_block: usize,
    pub page_settings: PageSettings,
    pub layout: SectionLayout,
}

mod running;
pub use running::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceContext {
    Current,
    Relative,
    Full,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceNumber {
    pub context: ReferenceContext,
    pub trim: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldRun {
    Text(String),
    Reference {
        name: String,
        position: bool,
        number: Option<ReferenceNumber>,
    },
    Sequence {
        name: String,
        action: SequenceAction,
        hidden: bool,
        format: Option<PageFormat>,
    },
    If(Box<PageCondition>),
    Formula {
        parts: Vec<FieldRun>,
        format: Option<PageFormat>,
    },
    Field {
        kind: PageField,
        format: Option<PageFormat>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PageField {
    Page,
    NumPages,
    SectionPages,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SectionLayout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_flow: Option<TextFlow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<DocumentGrid>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub note_numbering: NoteSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<TextColumns>,
    pub page_number_start: Option<u32>,
    pub page_number_format: Option<String>,
    pub different_first_page: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header_distance_twips: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footer_distance_twips: Option<u32>,
    pub header: Option<RunningText>,
    pub footer: Option<RunningText>,
    pub break_kind: Option<String>,
    pub first_header: Option<RunningText>,
    pub first_footer: Option<RunningText>,
    pub even_header: Option<RunningText>,
    pub even_footer: Option<RunningText>,
}

/// Section columns use integer twips to avoid accumulating layout drift when
/// a document is repeatedly reopened. Explicit widths are in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TextColumns {
    Equal {
        count: u16,
        gap: u32,
        separator: bool,
    },
    Explicit {
        columns: Vec<TextColumn>,
        separator: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextColumn {
    pub width: u32,
    pub gap: u32,
}

impl TextColumns {
    pub const MAX_COUNT: usize = 45;
    pub const SINGLE: Self = Self::Equal {
        count: 1,
        gap: 0,
        separator: false,
    };

    pub fn validate(&self) -> Result<(), String> {
        let count = match self {
            Self::Equal { count, .. } => usize::from(*count),
            Self::Explicit { columns, .. } => {
                if columns.iter().any(|c| c.width == 0) {
                    return Err("A section column cannot have zero width".into());
                }
                columns.len()
            }
        };
        if !(1..=Self::MAX_COUNT).contains(&count) {
            return Err("Unsupported section column count".into());
        }
        Ok(())
    }

    pub fn count(&self) -> usize {
        self.definition().0
    }

    fn definition(&self) -> (usize, bool) {
        match self {
            Self::Equal {
                count, separator, ..
            } => (usize::from(*count), *separator),
            Self::Explicit { columns, separator } => (columns.len(), *separator),
        }
    }

    fn track(&self, i: usize) -> (u32, u32) {
        match self {
            Self::Equal { gap, .. } => (1, *gap),
            Self::Explicit { columns, .. } => (columns[i].width, columns[i].gap),
        }
    }

    /// Whether all columns have the same width and interior spacing.
    pub fn uniform(&self) -> bool {
        let count = self.count();
        if count < 2 {
            return true;
        }
        let (width, gap) = self.track(0);
        (1..count).all(|i| {
            let (w, g) = self.track(i);
            w == width && (i + 1 == count || g == gap)
        })
    }

    /// Match the rendered grid, including rules and gutters. Explicit widths
    /// are weights after subtracting the gutters. The last gap is unused.
    pub(super) fn same_grid(&self, other: &Self) -> bool {
        let count = self.definition().0;
        if self.definition() != other.definition()
            || self.validate().is_err()
            || other.validate().is_err()
        {
            return false;
        }
        let a = u64::from(self.track(0).0);
        let b = u64::from(other.track(0).0);
        (0..count).all(|i| {
            let (w, g) = self.track(i);
            let (v, h) = other.track(i);
            u64::from(w) * b == u64::from(v) * a && (i + 1 == count || g == h)
        })
    }

    /// Only uniform grids have a predictable remaining width after a
    /// forced break. Variable tracks need the physical cursor after wrapping.
    pub fn flow(&self, breaks: usize) -> Result<ColumnFlow, String> {
        self.resolve_flow(breaks, !self.uniform())
    }

    /// A continuous section can share a sheet and its footer with a
    /// different grid. Let the same physical cursor assign every column.
    pub fn measured_flow(&self) -> Result<ColumnFlow, String> {
        self.resolve_flow(0, true)
    }

    fn resolve_flow(&self, breaks: usize, measured: bool) -> Result<ColumnFlow, String> {
        use std::fmt::Write;
        self.validate()?;
        let (count, separator) = self.definition();
        let mut flow = ColumnFlow::default();
        if count == 1 && !measured {
            return Ok(flow);
        }
        if measured {
            flow.balance = count;
            flow.forced = breaks;
        } else if breaks < count {
            flow.forced = breaks;
        }
        let remaining = count.saturating_sub(flow.forced);
        if flow.grid() {
            flow.css.push_str("display:grid;grid-template-columns:");
            for i in 0..count {
                let (width, gap) = self.track(i);
                write!(flow.css, "minmax(0,{width}fr)").unwrap();
                if i + 1 < count {
                    write!(flow.css, " {}pt ", f64::from(gap) / 20.).unwrap();
                }
            }
            flow.css.push(';');
            if separator {
                flow.css.push_str("--writer-rule:currentColor;");
            }
        }
        if remaining > 1 && flow.balance == 0 {
            let gap = f64::from(self.track(flow.forced).1) / 20.;
            let css = if flow.forced == 0 {
                &mut flow.css
            } else {
                write!(flow.tail, "grid-column:span {};", 2 * remaining - 1).unwrap();
                &mut flow.tail
            };
            write!(
                css,
                "display:block;column-count:{remaining};column-gap:{gap}pt;"
            )
            .unwrap();
            if separator {
                css.push_str("column-rule:1px solid currentColor;");
            }
        }
        Ok(flow)
    }
}

#[derive(Debug, Default, Serialize)]
pub struct ColumnFlow {
    pub css: String,
    pub forced: usize,
    pub tail: String,
    pub balance: usize,
}

impl ColumnFlow {
    pub fn grid(&self) -> bool {
        self.forced > 0 || self.balance > 0
    }

    pub fn balance_attribute(&self) -> String {
        if self.balance == 0 {
            String::new()
        } else {
            format!(r#"data-writer-balance="{}" "#, self.balance)
        }
    }
}

impl DocumentSection {
    pub fn continues_on(&self, previous: &PageSettings) -> bool {
        self.layout.break_kind.as_deref() == Some("continuous") && self.same_sheet(previous)
    }

    fn same_sheet(&self, previous: &PageSettings) -> bool {
        let next = &self.page_settings;
        next.orientation == previous.orientation
            && next.width_mm == previous.width_mm
            && next.height_mm == previous.height_mm
            && next.body_margins_mm() == previous.body_margins_mm()
    }
}

impl SectionLayout {
    pub fn flow_style(&self) -> String {
        match self.text_flow {
            None | Some(TextFlow::Horizontal | TextFlow::HorizontalRotated) => String::new(),
            Some(flow) => format!(
                "display:flow-root;{}width:100%;height:calc(var(--writer-page-height) - var(--writer-margin-top) - var(--writer-margin-bottom));",
                flow.css()
            ),
        }
    }

    pub fn blank_before(&self, physical_page: usize) -> bool {
        physical_page > 1
            && match self.break_kind.as_deref() {
                Some("oddPage") => physical_page.is_multiple_of(2),
                Some("evenPage") => !physical_page.is_multiple_of(2),
                _ => false,
            }
    }
}

/// The input indices omit parity sheets. Physical positions are one-based.
/// Blank sheets advance PAGE and NUMPAGES but never carry running text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionPageSpan {
    pub page: usize,
    pub number: u64,
    pub count: usize,
    pub blank: bool,
    /// The preceding section owns running text on a shared first sheet.
    pub shared: bool,
}

impl SectionPageSpan {
    pub fn owned_offsets(&self) -> std::ops::Range<usize> {
        usize::from(self.shared)..self.count
    }

    pub fn last_page(&self) -> usize {
        self.page + self.count - 1
    }

    pub fn counters(
        self,
        offset: usize,
        layout: &SectionLayout,
        total: usize,
        symbols: FieldSymbols,
    ) -> PageCounters<'_> {
        debug_assert!(offset < self.count);
        PageCounters {
            physical: self.page + offset,
            sequences: None,
            page: self.number + offset as u64,
            section: self.count,
            total,
            symbols,
            page_format: layout.page_number_format.as_deref(),
        }
    }
}

pub fn section_page_spans<'a>(
    pages: usize,
    starts: impl Iterator<Item = (usize, &'a SectionLayout, bool)>,
    limit: usize,
) -> Option<Vec<SectionPageSpan>> {
    let mut starts = starts.peekable();
    if pages > limit || starts.peek()?.0 != 0 {
        return None;
    }
    let mut spans = Vec::new();
    let mut physical = 1usize;
    let mut logical = 1u64;
    while let Some((start, layout, shared)) = starts.next() {
        if shared
            && (spans.is_empty()
                || !matches!(
                    layout.break_kind.as_deref(),
                    Some("continuous" | "nextColumn")
                ))
        {
            return None;
        }
        let end = starts.peek().map_or(pages, |s| s.0);
        let advance = end.checked_sub(start)?;
        // A shared sheet counts toward both SECTIONPAGES fields. PAGE
        // and the physical index advance only across actual boundaries.
        let count = advance.checked_add(usize::from(starts.peek().is_some_and(|s| s.2)))?;
        if count == 0 || start >= pages {
            return None;
        }
        let blank = layout.blank_before(physical);
        physical = physical.checked_add(usize::from(blank))?;
        logical = match layout.page_number_start {
            Some(n) => u64::from(n),
            None => logical.checked_add(u64::from(blank))?,
        };
        spans.push(SectionPageSpan {
            page: physical,
            number: logical,
            count,
            blank,
            shared,
        });
        physical = physical.checked_add(advance)?;
        if physical - 1 > limit {
            return None;
        }
        logical = logical.checked_add(advance as u64)?;
    }
    Some(spans)
}

pub type RunningPair<'a> = [Option<&'a RunningText>; 2];

/// Default, first-page and even-page references inherit independently even
/// while an intervening section does not display a particular variant.
#[derive(Default)]
pub struct RunningParts<'a> {
    pub normal: RunningPair<'a>,
    pub first: RunningPair<'a>,
    pub even: RunningPair<'a>,
}

impl<'a> RunningParts<'a> {
    pub fn advance(&mut self, s: &'a SectionLayout) {
        for (pair, header, footer) in [
            (&mut self.normal, &s.header, &s.footer),
            (&mut self.first, &s.first_header, &s.first_footer),
            (&mut self.even, &s.even_header, &s.even_footer),
        ] {
            for (slot, part) in pair.iter_mut().zip([header, footer]) {
                if let Some(part) = part {
                    *slot = Some(part);
                }
            }
        }
    }

    pub fn page(&self, first: bool, alternate: bool, number: u64) -> RunningPair<'a> {
        if first {
            self.first
        } else if alternate && number.is_multiple_of(2) {
            self.even
        } else {
            self.normal
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentGrid {
    pub kind: String,
    pub line_pitch_twips: u32,
    pub char_space: Option<i32>,
}

mod columns;
pub use columns::ColumnPlan;

mod graphemes;
pub use graphemes::join_run_graphemes;
mod fonts;
pub use fonts::{DocumentFonts, Faces};
mod typography;
pub use typography::{
    FontCharset, FontScheme, InlineStyle, NamedStyle, Typeface, Typography, WriterStyles,
};

mod body_fields;
mod bookmarks;
mod table_references;
use bookmarks::BookmarkRanges;
pub use bookmarks::bookmark_name;
mod notes;
mod numbering;
pub use body_fields::{SequenceAction, SequenceIndex, SequenceState, sequence_name};
mod page_condition;
mod page_format;
mod page_formula;
pub use notes::*;
pub use numbering::{ListCounters, format_list_number, try_format_number};
pub use page_condition::{PageComparison, PageCondition, PageCounters, PageOperand};
pub use page_format::{FieldSymbols, PageFormat};
pub use page_formula::valid_page_formula;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BibliographyEntry {
    pub id: String,
    pub author: String,
    pub title: String,
    pub year: Option<u32>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailMergeField {
    pub name: String,
    pub block_index: usize,
    pub default_value: Option<String>,
}

/// Unicode scalar offset in the paragraph including pending deleted text.
/// Stable paragraph identities also cover table cells and numbered items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentAnchor {
    pub block_id: Uuid,
    pub offset: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentBookmark {
    pub name: String,
    pub start: CommentAnchor,
    pub end: CommentAnchor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentComment {
    pub id: u32,
    pub author: String,
    pub timestamp: Option<chrono::DateTime<chrono::Utc>>,
    pub text: String,
    pub start: CommentAnchor,
    pub end: CommentAnchor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentRevision {
    pub id: Uuid,
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<chrono::DateTime<chrono::Utc>>,
    pub block_index: usize,
    /// A leading Note selects a story before block_index is applied. Remaining
    /// steps descend from that block into nested paragraphs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<RevisionPathStep>,
    /// Unicode scalar offset in the accepted text of the paragraph.
    /// Older documents carry only block-level revision metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    /// A whole paragraph was inserted, or its original block was removed at
    /// this boundary. The original carries the formatting needed to reject it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraph: Option<ParagraphRevision>,
    pub kind: RevisionKind,
    pub text: String,
    /// Original formatting of deleted text, when supplied by the editor or importer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_runs: Vec<TextRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RevisionPathStep {
    /// Part-local identity, independent of the reference's position in the body.
    Note {
        kind: NoteKind,
        id: u32,
    },
    /// Physical row, cell, and block indices within a table.
    TableCell {
        row: usize,
        cell: usize,
        block: usize,
    },
    /// The first step selects a List.items entry; later ones select children.
    ListItem {
        index: usize,
    },
    Blockquote {
        block: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevisionKind {
    Insert,
    Delete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ParagraphRevision {
    Inserted,
    Deleted(serde_json::Value),
    /// Revision of the paragraph break following this paragraph. Both adjacent
    /// paragraphs remain in the accepted/native structure while review is pending.
    Separator,
}

mod revisions;
pub use revisions::{
    ReviewDecision, review_changes, reviewed_document, revision_text_parts, track_text_changes,
};

/// Document-level metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentMetadata {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_diagnostics: Vec<crate::diagnostic::Diagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_properties: Option<Box<crate::ExtendedProperties>>,
    pub author: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub modified_at: chrono::DateTime<chrono::Utc>,
    pub word_count: usize,
    pub char_count: usize,
    pub page_count: usize,
}

impl DocumentMetadata {
    pub fn record_loss(&mut self, diagnostic: crate::diagnostic::Diagnostic) {
        const LIMIT: usize = 32;
        if self.import_diagnostics.len() < LIMIT {
            self.import_diagnostics.push(diagnostic);
        } else if self.import_diagnostics.len() == LIMIT {
            self.import_diagnostics
                .push(crate::diagnostic::Diagnostic::new(
                    crate::diagnostic::Category::Omission,
                    "/",
                    "diagnostics",
                    "Additional import warnings were omitted.",
                ));
        }
    }
}

impl Default for DocumentMetadata {
    fn default() -> Self {
        let now = chrono::Utc::now();
        Self {
            import_diagnostics: Vec::new(),
            extended_properties: None,
            author: None,
            created_at: now,
            modified_at: now,
            word_count: 0,
            char_count: 0,
            page_count: 1,
        }
    }
}

// ---------------------------------------------------------------------------
// WriterDocument impls
// ---------------------------------------------------------------------------

impl Default for WriterDocument {
    /// Create an empty document with A4 page settings.
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            title: String::new(),
            body: Vec::new(),
            page_settings: PageSettings::default(),
            professional: ProfessionalLayout::default(),
            styles: Vec::new(),
            metadata: DocumentMetadata::default(),
        }
    }
}

impl WriterDocument {
    /// Visit inline content in reading order without descending into note stories.
    pub fn visit_body_runs<'a>(blocks: &'a [Block], visit: &mut dyn FnMut(&'a TextRun)) {
        Self::visit_paragraphs(blocks, &mut |_, _, runs| runs.iter().for_each(&mut *visit));
    }

    pub fn visit_paragraphs<'a>(
        blocks: &'a [Block],
        visit: &mut dyn FnMut(Option<Uuid>, u8, &'a [TextRun]),
    ) {
        Self::walk_paragraphs(blocks, false, None, &mut |id, level, runs, _, _| {
            visit(id, level, runs)
        })
        .expect("plain traversal never constructs a grid");
    }

    fn walk_paragraphs<'a>(
        blocks: &'a [Block],
        locate_cells: bool,
        cell: Option<bookmarks::Cell>,
        visit: &mut impl FnMut(
            Option<Uuid>,
            u8,
            &'a [TextRun],
            Option<bookmarks::Cell>,
            Option<&'a ListItemLayout>,
        ),
    ) -> Result<(), String> {
        fn items<'a>(
            list: &'a [ListItem],
            visit: &mut impl FnMut(
                Option<Uuid>,
                u8,
                &'a [TextRun],
                Option<bookmarks::Cell>,
                Option<&'a ListItemLayout>,
            ),
            cell: Option<bookmarks::Cell>,
        ) {
            for item in list {
                visit(
                    item.layout.as_ref().map(|l| l.format.block_id),
                    0,
                    &item.runs,
                    cell,
                    item.layout.as_ref(),
                );
                items(&item.children, visit, cell);
            }
        }
        for block in blocks {
            match block {
                Block::Paragraph(p) => visit(Some(p.id), 0, &p.runs, cell, None),
                Block::Heading(h) => visit(Some(h.id), h.level, &h.runs, cell, None),
                Block::List(list) => items(&list.items, visit, cell),
                Block::Table(table) if locate_cells => {
                    let headers = table.repeating_rows();
                    for (i, slots) in table.grid()?.rows.into_iter().enumerate() {
                        let row = &table.rows[i];
                        let mut column = row.grid_before as usize + 1;
                        for slot in slots {
                            column += match slot {
                                table::Slot::Continuation(owner, _) => owner.col_span,
                                table::Slot::Owner(index) => {
                                    let owner = &row.cells[index];
                                    Self::walk_paragraphs(
                                        &owner.blocks,
                                        true,
                                        Some(((table.id, i + 1, column), i < headers)),
                                        visit,
                                    )?;
                                    owner.col_span
                                }
                            } as usize;
                        }
                    }
                }
                Block::Table(table) => {
                    for cell in table.rows.iter().flat_map(|row| &row.cells) {
                        Self::walk_paragraphs(&cell.blocks, false, None, visit)?;
                    }
                }
                Block::Blockquote(q) => {
                    Self::walk_paragraphs(&q.blocks, locate_cells, cell, visit)?
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Create a new, empty document with the given title.
    pub fn new(title: String) -> Self {
        Self {
            title,
            ..Default::default()
        }
    }

    /// Append a simple paragraph with plain text.
    pub fn add_paragraph(&mut self, text: &str) -> &mut Self {
        self.body.push(Block::Paragraph(Paragraph {
            id: Uuid::new_v4(),
            runs: vec![TextRun::plain(text)],
            alignment: Alignment::default(),
            spacing: Spacing::default(),
        }));
        self
    }

    /// Append a heading at the given level (1–6) with plain text.
    pub fn add_heading(&mut self, text: &str, level: u8) -> &mut Self {
        let level = level.clamp(1, 6);
        self.body.push(Block::Heading(Heading {
            id: Uuid::new_v4(),
            level,
            runs: vec![TextRun::plain(text)],
        }));
        self
    }

    /// Count every word across all blocks (recursively).
    pub fn word_count(&self) -> usize {
        self.body.iter().map(block_word_count).sum()
    }

    /// Extract plain text from every block, separated by newlines.
    pub fn to_plain_text(&self) -> String {
        self.project_text(TextProjection::default())
    }

    pub fn project_text(&self, options: TextProjection) -> String {
        projection::render(
            &self.body,
            &self.professional.revisions,
            &self.professional.list_series,
            options,
        )
    }

    /// Find and replace text across the entire document.
    ///
    /// Returns the number of replacements made.
    pub fn find_replace(&mut self, find: &str, replace: &str) -> u32 {
        let mut count = 0u32;
        for block in &mut self.body {
            count += block_find_replace(block, find, replace);
        }
        count
    }

    /// Get all headings in the document as `(level, text)` pairs — useful
    /// for building a table of contents.
    pub fn get_headings(&self) -> Vec<(u8, String)> {
        let mut headings = Vec::new();
        for block in &self.body {
            collect_headings(block, &mut headings);
        }
        headings
    }

    /// Insert before the indexed block, in that block's section.
    pub fn insert_block(&mut self, index: usize, block: Block) {
        let at = index.min(self.body.len());
        self.body.insert(at, block);
        self.relocate_block(None, Some(at));
    }

    pub fn remove_block(&mut self, index: usize) -> Option<Block> {
        if index >= self.body.len() {
            return None;
        }
        let block = self.body.remove(index);
        if !self.professional.bookmarks.is_empty() {
            let mut removed = std::collections::HashSet::new();
            Self::visit_paragraphs(std::slice::from_ref(&block), &mut |id, _, _| {
                removed.extend(id)
            });
            self.professional.bookmarks.retain(|b| {
                !removed.contains(&b.start.block_id) && !removed.contains(&b.end.block_id)
            });
        }
        self.relocate_block(Some(index), None);
        Some(block)
    }

    /// Move the content and its references into the destination section.
    pub fn move_block(&mut self, from: usize, to: usize) {
        if from >= self.body.len() || to >= self.body.len() || from == to {
            return;
        }
        let block = self.body.remove(from);
        self.body.insert(to, block);
        self.relocate_block(Some(from), Some(to));
    }

    fn relocate_block(&mut self, from: Option<usize>, to: Option<usize>) {
        // Section starts are gaps. The incoming block belongs to the same
        // section as the original destination, even when it was first.
        for s in &mut self.professional.sections {
            let start = s.start_block;
            s.start_block = start - usize::from(from.is_some_and(|i| i < start))
                + usize::from(to.is_some_and(|i| i < start));
        }
        // Fields and revisions refer to the content itself, not the gap.
        let update = |index: &mut usize| {
            if from == Some(*index) {
                let Some(destination) = to else {
                    return false;
                };
                *index = destination;
            } else {
                *index -= usize::from(from.is_some_and(|i| i < *index));
                *index += usize::from(to.is_some_and(|i| i <= *index));
            }
            true
        };
        self.professional
            .mail_merge_fields
            .retain_mut(|f| update(&mut f.block_index));
        self.professional
            .revisions
            .retain_mut(|r| update(&mut r.block_index));
        if from.is_some() {
            self.collapse_sections();
        }
        self.refresh_list_labels();
    }

    // Removing the last paragraph of a section can leave two boundaries at
    // one index. The surviving text keeps its own layout and inherited parts.
    fn collapse_sections(&mut self) {
        fn inherit_running_parts(dest: &mut SectionLayout, from: &mut SectionLayout) {
            for (target, inherited) in [
                (&mut dest.header, &mut from.header),
                (&mut dest.footer, &mut from.footer),
                (&mut dest.first_header, &mut from.first_header),
                (&mut dest.first_footer, &mut from.first_footer),
                (&mut dest.even_header, &mut from.even_header),
                (&mut dest.even_footer, &mut from.even_footer),
            ] {
                if target.is_none() {
                    *target = inherited.take();
                }
            }
        }
        let p = &mut self.professional;
        if p.sections
            .last()
            .is_some_and(|s| s.start_block >= self.body.len())
        {
            p.sections.pop();
        }
        if p.sections.first().is_some_and(|s| s.start_block == 0) {
            let mut next = p.sections.remove(0);
            inherit_running_parts(&mut next.layout, &mut p.first_section);
            self.page_settings = next.page_settings;
            p.first_section = next.layout;
        }
        p.sections.dedup_by(|later, earlier| {
            if earlier.start_block != later.start_block {
                return false;
            }
            inherit_running_parts(&mut later.layout, &mut earlier.layout);
            std::mem::swap(earlier, later);
            true
        });
    }

    /// Compute comprehensive document statistics.
    pub fn statistics(&self) -> DocumentStats {
        let mut stats = DocumentStats {
            block_count: self.body.len(),
            paragraph_count: 0,
            heading_count: 0,
            list_count: 0,
            table_count: 0,
            image_count: 0,
            word_count: 0,
            char_count: 0,
            char_count_no_spaces: 0,
        };

        for block in &self.body {
            accumulate_stats(block, &mut stats);
        }

        stats
    }

    /// Split the document at block index `index`.
    ///
    /// Returns two new documents: the first contains blocks `[0, index)`,
    /// the second contains blocks `[index, len)`.  Both inherit the page
    /// settings and styles of the original.
    pub fn split_at(&self, index: usize) -> (WriterDocument, WriterDocument) {
        let clamped = index.min(self.body.len());
        let first_body = self.body[..clamped].to_vec();
        let second_body = self.body[clamped..].to_vec();

        let first = WriterDocument {
            id: Uuid::new_v4(),
            title: format!("{} (part 1)", self.title),
            body: first_body,
            page_settings: self.page_settings.clone(),
            professional: self.professional.clone(),
            styles: self.styles.clone(),
            metadata: DocumentMetadata::default(),
        };

        let mut second = WriterDocument {
            id: Uuid::new_v4(),
            title: format!("{} (part 2)", self.title),
            body: second_body,
            page_settings: self.page_settings.clone(),
            professional: self.professional.clone(),
            styles: self.styles.clone(),
            metadata: DocumentMetadata::default(),
        };

        second.refresh_list_labels();
        (first, second)
    }

    /// Merge another document's blocks into this document.
    pub fn merge(&mut self, other: &WriterDocument) {
        let mut blocks = other.body.clone();
        if !other.professional.list_series.is_empty() {
            let offset = self.professional.list_series.len();
            numbering::visit_layouts(&mut blocks, &mut |layout| {
                if let Some(pos) = &mut layout.numbering {
                    pos.series = pos.series.saturating_add(offset);
                }
            });
            self.professional
                .list_series
                .extend_from_slice(&other.professional.list_series);
        }
        self.body.extend(blocks);
    }

    /// Extract plain text from blocks in the range `[start, end)`.
    pub fn extract_text_range(&self, start: usize, end: usize) -> String {
        let clamped_start = start.min(self.body.len());
        let clamped_end = end.min(self.body.len());

        projection::render(
            self.body
                .get(clamped_start..clamped_end)
                .unwrap_or_default(),
            &[],
            &[],
            TextProjection::default(),
        )
    }
}

/// Comprehensive statistics about a writer document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentStats {
    pub block_count: usize,
    pub paragraph_count: usize,
    pub heading_count: usize,
    pub list_count: usize,
    pub table_count: usize,
    pub image_count: usize,
    pub word_count: usize,
    pub char_count: usize,
    pub char_count_no_spaces: usize,
}

// ---------------------------------------------------------------------------
// Helpers (recursive block visitors)
// ---------------------------------------------------------------------------

fn runs_word_count(runs: &[TextRun]) -> usize {
    runs.iter()
        .filter(|r| !r.is_object())
        .map(|r| r.text.split_whitespace().count())
        .sum()
}

fn runs_plain_text(runs: &[TextRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect::<String>()
}

fn block_word_count(block: &Block) -> usize {
    match block {
        Block::Paragraph(p) => runs_word_count(&p.runs),
        Block::Heading(h) => runs_word_count(&h.runs),
        Block::List(list) => list.items.iter().map(list_item_word_count).sum(),
        Block::Table(table) => table
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .flat_map(|cell| &cell.blocks)
            .map(block_word_count)
            .sum(),
        Block::CodeBlock(cb) => cb.code.split_whitespace().count(),
        Block::Blockquote(bq) => bq.blocks.iter().map(block_word_count).sum(),
        Block::Image(_) | Block::HorizontalRule | Block::PageBreak | Block::ColumnBreak { .. } => 0,
    }
}

fn list_item_word_count(item: &ListItem) -> usize {
    let own: usize = runs_word_count(&item.runs);
    let children: usize = item.children.iter().map(list_item_word_count).sum();
    own + children
}

/// External links shared by Writer readers, text exports and document formats.
pub fn safe_hyperlink(url: &str) -> bool {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, target)) = url.split_once(':') else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("mailto") {
        !target.is_empty()
    } else {
        (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            && target
                .strip_prefix("//")
                .is_some_and(|host| !host.is_empty())
    }
}

mod projection;
pub use projection::{RevisionView, TextProjection, replace_body_text, writer_content_to_plain};

// ---------------------------------------------------------------------------
// Find-replace helpers
// ---------------------------------------------------------------------------

fn runs_find_replace(runs: &mut [TextRun], find: &str, replace: &str) -> u32 {
    let mut count = 0u32;
    for run in runs.iter_mut() {
        if run.is_object() {
            continue;
        }
        let matches = run.text.matches(find).count() as u32;
        if matches > 0 {
            run.text = run.text.replace(find, replace);
            count += matches;
        }
    }
    count
}

fn list_item_find_replace(item: &mut ListItem, find: &str, replace: &str) -> u32 {
    let mut count = runs_find_replace(&mut item.runs, find, replace);
    for child in &mut item.children {
        count += list_item_find_replace(child, find, replace);
    }
    count
}

fn block_find_replace(block: &mut Block, find: &str, replace: &str) -> u32 {
    match block {
        Block::Paragraph(p) => runs_find_replace(&mut p.runs, find, replace),
        Block::Heading(h) => runs_find_replace(&mut h.runs, find, replace),
        Block::List(list) => list
            .items
            .iter_mut()
            .map(|item| list_item_find_replace(item, find, replace))
            .sum(),
        Block::Table(table) => table
            .rows
            .iter_mut()
            .flat_map(|row| &mut row.cells)
            .flat_map(|cell| &mut cell.blocks)
            .map(|b| block_find_replace(b, find, replace))
            .sum(),
        Block::CodeBlock(cb) => {
            let matches = cb.code.matches(find).count() as u32;
            if matches > 0 {
                cb.code = cb.code.replace(find, replace);
            }
            matches
        }
        Block::Blockquote(bq) => bq
            .blocks
            .iter_mut()
            .map(|b| block_find_replace(b, find, replace))
            .sum(),
        Block::Image(_) | Block::HorizontalRule | Block::PageBreak | Block::ColumnBreak { .. } => 0,
    }
}

// ---------------------------------------------------------------------------
// Heading collection helpers
// ---------------------------------------------------------------------------

fn collect_headings(block: &Block, headings: &mut Vec<(u8, String)>) {
    match block {
        Block::Heading(h) => {
            headings.push((h.level, runs_plain_text(&h.runs)));
        }
        Block::Blockquote(bq) => {
            for b in &bq.blocks {
                collect_headings(b, headings);
            }
        }
        Block::Table(table) => {
            for row in &table.rows {
                for cell in &row.cells {
                    for b in &cell.blocks {
                        collect_headings(b, headings);
                    }
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Statistics helpers
// ---------------------------------------------------------------------------

fn runs_char_counts(runs: &[TextRun]) -> (usize, usize) {
    let mut total = 0usize;
    let mut no_spaces = 0usize;
    for run in runs {
        total += run.text.len();
        no_spaces += run.text.chars().filter(|c| !c.is_whitespace()).count();
    }
    (total, no_spaces)
}

fn list_item_stats(item: &ListItem, stats: &mut DocumentStats) {
    let wc = runs_word_count(&item.runs);
    let (cc, ccns) = runs_char_counts(&item.runs);
    stats.word_count += wc;
    stats.char_count += cc;
    stats.char_count_no_spaces += ccns;
    for child in &item.children {
        list_item_stats(child, stats);
    }
}

fn accumulate_stats(block: &Block, stats: &mut DocumentStats) {
    match block {
        Block::Paragraph(p) => {
            stats.paragraph_count += 1;
            stats.word_count += runs_word_count(&p.runs);
            let (cc, ccns) = runs_char_counts(&p.runs);
            stats.char_count += cc;
            stats.char_count_no_spaces += ccns;
        }
        Block::Heading(h) => {
            stats.heading_count += 1;
            stats.word_count += runs_word_count(&h.runs);
            let (cc, ccns) = runs_char_counts(&h.runs);
            stats.char_count += cc;
            stats.char_count_no_spaces += ccns;
        }
        Block::List(list) => {
            stats.list_count += 1;
            for item in &list.items {
                list_item_stats(item, stats);
            }
        }
        Block::Table(table) => {
            stats.table_count += 1;
            for row in &table.rows {
                for cell in &row.cells {
                    for b in &cell.blocks {
                        accumulate_stats(b, stats);
                    }
                }
            }
        }
        Block::Image(_) => {
            stats.image_count += 1;
        }
        Block::CodeBlock(cb) => {
            stats.word_count += cb.code.split_whitespace().count();
            stats.char_count += cb.code.len();
            stats.char_count_no_spaces += cb.code.chars().filter(|c| !c.is_whitespace()).count();
        }
        Block::Blockquote(bq) => {
            for b in &bq.blocks {
                accumulate_stats(b, stats);
            }
        }
        Block::HorizontalRule | Block::PageBreak | Block::ColumnBreak { .. } => {}
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make_sample_doc() -> WriterDocument {
        let mut doc = WriterDocument::new("Test Doc".into());
        doc.add_heading("Introduction", 1);
        doc.add_paragraph("Hello world, this is a test document.");
        doc.add_heading("Details", 2);
        doc.add_paragraph("More content here with some words.");
        doc.add_paragraph("Final paragraph.");
        doc
    }

    #[test]
    fn test_find_replace() {
        let mut doc = make_sample_doc();
        let count = doc.find_replace("world", "universe");
        assert_eq!(count, 1);
        let text = doc.to_plain_text();
        assert!(text.contains("universe"));
        assert!(!text.contains("world"));
    }

    #[test]
    fn test_find_replace_multiple() {
        let mut doc = WriterDocument::new("Test".into());
        doc.add_paragraph("foo bar foo baz foo");
        let count = doc.find_replace("foo", "qux");
        assert_eq!(count, 3);
        let text = doc.to_plain_text();
        assert!(!text.contains("foo"));
        assert_eq!(text.matches("qux").count(), 3);
    }

    #[test]
    fn test_get_headings() {
        let doc = make_sample_doc();
        let headings = doc.get_headings();
        assert_eq!(headings.len(), 2);
        assert_eq!(headings[0], (1, "Introduction".to_string()));
        assert_eq!(headings[1], (2, "Details".to_string()));
    }

    fn sections_document() -> WriterDocument {
        let mut doc = WriterDocument::default();
        for word in ["First", "Middle", "Last", "End"] {
            doc.add_paragraph(word);
        }
        for start_block in [1, 2] {
            doc.professional.sections.push(DocumentSection {
                start_block,
                page_settings: PageSettings {
                    height_mm: 150. + start_block as f32,
                    ..Default::default()
                },
                layout: SectionLayout {
                    header: (start_block == 1).then(|| RunningText::with_page_number("Inherited")),
                    ..Default::default()
                },
            });
        }
        doc.professional.mail_merge_fields.push(MailMergeField {
            name: "Recipient".into(),
            block_index: 2,
            default_value: None,
        });
        doc
    }

    #[test]
    fn section_boundaries_and_fields_follow_block_edits() {
        let mut doc = sections_document();
        let positions = |doc: &WriterDocument| {
            (
                doc.professional
                    .sections
                    .iter()
                    .map(|s| s.start_block)
                    .collect::<Vec<_>>(),
                doc.professional
                    .mail_merge_fields
                    .first()
                    .map(|f| f.block_index),
            )
        };
        doc.insert_block(1, Block::PageBreak);
        assert_eq!(positions(&doc), (vec![1, 3], Some(3)));
        doc.move_block(3, 0);
        assert_eq!(positions(&doc), (vec![2, 4], Some(0)));
        doc.move_block(0, 4);
        assert_eq!(positions(&doc), (vec![1, 3], Some(4)));
        doc.remove_block(4).unwrap();
        assert_eq!(positions(&doc), (vec![1, 3], None));
        doc.remove_block(3).unwrap();
        assert_eq!(positions(&doc), (vec![1], None));
    }

    #[test]
    fn empty_section_keeps_inherited_header_on_surviving_layout() {
        let mut doc = sections_document();
        let part = |text: &str| Some(RunningText::from(text));
        doc.professional.first_section.even_footer = part("Verso");
        doc.professional.sections[0].layout.first_header = part("Chapter");
        doc.professional.sections[0].layout.first_footer = part("Intro");
        doc.professional.sections[1].layout.first_footer = part("");
        doc.remove_block(1).unwrap();
        let [last] = doc.professional.sections.as_slice() else {
            panic!("duplicate boundary")
        };
        assert_eq!((last.start_block, last.page_settings.height_mm), (1, 152.));
        assert_eq!(
            last.layout.header,
            Some(RunningText::with_page_number("Inherited"))
        );
        doc.remove_block(0).unwrap();
        assert!(doc.professional.sections.is_empty());
        assert_eq!(doc.page_settings.height_mm, 152.);
        let section = &doc.professional.first_section;
        assert_eq!(
            section.header,
            Some(RunningText::with_page_number("Inherited"))
        );
        assert_eq!(section.even_footer, part("Verso"));
        assert_eq!(section.first_header, part("Chapter"));
        assert_eq!(section.first_footer, part(""));
        assert_eq!(doc.professional.mail_merge_fields[0].block_index, 0);
    }

    #[test]
    fn test_insert_block() {
        let mut doc = make_sample_doc();
        let original_len = doc.body.len();
        doc.insert_block(
            1,
            Block::Paragraph(Paragraph {
                id: Uuid::new_v4(),
                runs: vec![TextRun::plain("Inserted")],
                alignment: Alignment::default(),
                spacing: Spacing::default(),
            }),
        );
        assert_eq!(doc.body.len(), original_len + 1);
        // The new block should be at index 1.
        if let Block::Paragraph(p) = &doc.body[1] {
            assert_eq!(p.runs[0].text, "Inserted");
        } else {
            panic!("Expected Paragraph at index 1");
        }
    }

    #[test]
    fn test_insert_block_beyond_end() {
        let mut doc = make_sample_doc();
        let len = doc.body.len();
        doc.insert_block(
            100,
            Block::Paragraph(Paragraph {
                id: Uuid::new_v4(),
                runs: vec![TextRun::plain("Appended")],
                alignment: Alignment::default(),
                spacing: Spacing::default(),
            }),
        );
        assert_eq!(doc.body.len(), len + 1);
    }

    #[test]
    fn test_remove_block() {
        let mut doc = make_sample_doc();
        let original_len = doc.body.len();
        let removed = doc.remove_block(0);
        assert!(removed.is_some());
        assert_eq!(doc.body.len(), original_len - 1);
    }

    #[test]
    fn test_remove_block_out_of_bounds() {
        let mut doc = make_sample_doc();
        let removed = doc.remove_block(999);
        assert!(removed.is_none());
    }

    #[test]
    fn test_move_block() {
        let mut doc = make_sample_doc();
        // Move the first block (Heading "Introduction") to position 2.
        doc.move_block(0, 2);
        if let Block::Heading(h) = &doc.body[2] {
            assert_eq!(runs_plain_text(&h.runs), "Introduction");
        } else {
            panic!("Expected heading at index 2");
        }
    }

    #[test]
    fn test_move_block_noop() {
        let mut doc = make_sample_doc();
        let text_before = doc.to_plain_text();
        doc.move_block(0, 0);
        assert_eq!(doc.to_plain_text(), text_before);
    }

    #[test]
    fn test_statistics() {
        let doc = make_sample_doc();
        let stats = doc.statistics();
        assert_eq!(stats.block_count, 5);
        assert_eq!(stats.heading_count, 2);
        assert_eq!(stats.paragraph_count, 3);
        assert!(stats.word_count > 0);
        assert!(stats.char_count > 0);
        assert!(stats.char_count_no_spaces > 0);
        assert!(stats.char_count_no_spaces <= stats.char_count);
    }

    #[test]
    fn test_split_at() {
        let doc = make_sample_doc();
        let (first, second) = doc.split_at(2);
        assert_eq!(first.body.len(), 2);
        assert_eq!(second.body.len(), 3);
        assert!(first.title.contains("part 1"));
        assert!(second.title.contains("part 2"));
    }

    #[test]
    fn test_split_at_zero() {
        let doc = make_sample_doc();
        let (first, second) = doc.split_at(0);
        assert_eq!(first.body.len(), 0);
        assert_eq!(second.body.len(), doc.body.len());
    }

    #[test]
    fn test_split_at_end() {
        let doc = make_sample_doc();
        let len = doc.body.len();
        let (first, second) = doc.split_at(len);
        assert_eq!(first.body.len(), len);
        assert_eq!(second.body.len(), 0);
    }

    #[test]
    fn test_merge() {
        let mut doc1 = WriterDocument::new("Part A".into());
        doc1.add_paragraph("A content");
        let mut doc2 = WriterDocument::new("Part B".into());
        doc2.add_paragraph("B content");
        doc2.add_paragraph("B more");

        doc1.merge(&doc2);
        assert_eq!(doc1.body.len(), 3);
    }

    #[test]
    fn test_extract_text_range() {
        let mut doc = WriterDocument::new("Test".into());
        doc.add_paragraph("Line one");
        doc.add_paragraph("Line two");
        doc.add_paragraph("Line three");

        let text = doc.extract_text_range(1, 3);
        assert!(text.contains("Line two"));
        assert!(text.contains("Line three"));
        assert!(!text.contains("Line one"));
    }

    #[test]
    fn test_extract_text_range_clamped() {
        let mut doc = WriterDocument::new("Test".into());
        doc.add_paragraph("Only line");
        let text = doc.extract_text_range(0, 100);
        assert!(text.contains("Only line"));
    }
}

pub fn extract_run_text(runs: &[serde_json::Value]) -> String {
    runs.iter()
        .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
        .collect::<String>()
}

/// Only paragraph/heading runs and explicit page and column breaks are addressable by a flat editor.
pub fn writer_editable_text(content: &serde_json::Value) -> String {
    content["body"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| {
            if block["type"] == "ColumnBreak" {
                Some("\u{000b}".to_string())
            } else if block["type"] == "PageBreak" {
                Some("\u{000c}".to_string())
            } else {
                block
                    .get("runs")?
                    .as_array()
                    .map(|runs| extract_run_text(runs))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn plain_writer_run(text: &str) -> serde_json::Value {
    serde_json::json!({
        "text": text, "bold": false, "italic": false, "underline": false,
        "strikethrough": false, "font_family": null, "font_size": null,
        "color": null, "background_color": null, "link": null,
        "superscript": false, "subscript": false
    })
}

fn is_inline_object(run: &serde_json::Value) -> bool {
    ["picture", "note", "field"]
        .iter()
        .any(|key| !run[*key].is_null())
}

/// Splice the changed character range while retaining formatting on unaffected runs.
pub fn replace_writer_runs(runs: &[serde_json::Value], text: &str) -> Vec<serde_json::Value> {
    let old = extract_run_text(runs).chars().collect::<Vec<_>>();
    let new = text.chars().collect::<Vec<_>>();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let replacement: String = new[prefix..new.len() - suffix].iter().collect();
    let mut result = Vec::new();
    let mut offset = 0;
    let mut inserted = false;
    for run in runs {
        let chars = run["text"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .collect::<Vec<_>>();
        let end = offset + chars.len();
        if is_inline_object(run) {
            if offset < prefix {
                result.push(run.clone());
            }
            if !inserted && end >= prefix {
                if !replacement.is_empty() {
                    result.push(plain_writer_run(&replacement));
                }
                inserted = true;
            }
            if offset >= old.len() - suffix {
                result.push(run.clone());
            }
            offset = end;
            continue;
        }
        let mut value: String = chars[..prefix.saturating_sub(offset).min(chars.len())]
            .iter()
            .collect();
        if !inserted && end >= prefix {
            value.push_str(&replacement);
            inserted = true;
        }
        value.extend(chars[(old.len() - suffix).saturating_sub(offset).min(chars.len())..].iter());
        if !value.is_empty() {
            let mut updated = run.clone();
            updated["text"] = serde_json::Value::String(value);
            result.push(updated);
        }
        offset = end;
    }
    if result.is_empty() {
        result.push(plain_writer_run(text));
    }
    graphemes::join_json_runs(&mut result);
    result
}

pub fn writer_content_with_text(base: &serde_json::Value, text: &str) -> serde_json::Value {
    // A metadata-only save must never rewrite rich blocks or their stable IDs.
    let editable = writer_editable_text(base);
    if editable == text || writer_content_to_plain(base) == text {
        return base.clone();
    }
    let mut content = base.clone();
    let Some(object) = content.as_object_mut() else {
        return serde_json::json!({ "body": [] });
    };
    // A soft line break and the separator between two paragraphs both
    // project to LF. Reuse the source boundaries for text-only edits.
    fn line_shape(text: &str) -> impl Iterator<Item = Option<&str>> {
        text.split('\n')
            .map(|line| line.contains(['\u{000b}', '\u{000c}']).then_some(line))
    }
    if !editable.is_empty()
        && line_shape(&editable).eq(line_shape(text))
        && let Some(body) = object.get_mut("body").and_then(|v| v.as_array_mut())
    {
        let mut lines = text.split('\n');
        for block in body {
            if matches!(block["type"].as_str(), Some("PageBreak" | "ColumnBreak")) {
                lines.next();
            } else if let Some(runs) = block["runs"].as_array() {
                let old = extract_run_text(runs);
                let mut updated = lines.next().unwrap_or_default().to_owned();
                for _ in old.matches('\n') {
                    updated.push('\n');
                    updated.push_str(lines.next().unwrap_or_default());
                }
                if updated != old {
                    block["runs"] = serde_json::Value::Array(replace_writer_runs(runs, &updated));
                }
            }
        }
        return content;
    }
    let mut replacement = Vec::new();
    for line in text.split('\n') {
        for segment in line
            .split_inclusive(['\u{000b}', '\u{000c}'])
            .chain(line.is_empty().then_some(""))
        {
            let part = segment.trim_end_matches(['\u{000b}', '\u{000c}']);
            if !part.is_empty() || line.is_empty() {
                replacement.push(serde_json::json!({
                    "type": "Paragraph",
                    "id": uuid::Uuid::new_v4(),
                    "runs": [plain_writer_run(part)],
                    "alignment": "Left",
                    "spacing": { "before": 0.0, "after": 8.0, "line_height": 1.15 }
                }));
            }
            if let Some(kind) = match segment.as_bytes().last() {
                Some(11) => Some("ColumnBreak"),
                Some(12) => Some("PageBreak"),
                _ => None,
            } {
                replacement.push(serde_json::json!({"type":kind}));
            }
        }
    }
    let mut replacement = replacement.into_iter();
    let mut blocks = Vec::new();
    for original in base["body"].as_array().into_iter().flatten() {
        if original.get("runs").is_none()
            && !matches!(original["type"].as_str(), Some("PageBreak" | "ColumnBreak"))
        {
            // Tables, images, lists and other rich blocks are not represented by
            // the plain-text surface. Keep them rather than silently deleting them.
            blocks.push(original.clone());
            continue;
        }
        if let Some(mut next) = replacement.next() {
            if original["type"] == "ColumnBreak" && next["type"] == "ColumnBreak" {
                next = original.clone();
            } else if let (Some(runs), Some(next_runs)) =
                (original["runs"].as_array(), next["runs"].as_array())
            {
                let line = extract_run_text(next_runs);
                next = original.clone();
                if extract_run_text(runs) != line {
                    next["runs"] = serde_json::Value::Array(replace_writer_runs(runs, &line));
                }
            }
            blocks.push(next);
        }
    }
    blocks.extend(replacement);
    object.insert("body".into(), serde_json::Value::Array(blocks));
    content
}
