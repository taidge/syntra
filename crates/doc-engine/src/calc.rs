use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod array;
mod spill;
pub use spill::is_sequence_formula;
#[path = "calc_format.rs"]
mod display_format;
pub use array::ArrayFormula;
mod lookup;
mod named;
pub use named::{
    NameShape, NamedArea, NamedRange, NamedReference, ReferenceArgument, ReferenceFunction,
    ReferenceRead,
};
mod sheet_edit;
pub use sheet_edit::{SheetEdit, SheetEditError};
mod pivot;
mod workbook_eval;
pub use display_format::{
    FormattedCell, format_cell_in_system, format_cell_value, format_display_in_system,
    format_display_value,
};
use workbook_eval::{CellKey, FormulaEvaluator, WorkbookView};
pub use workbook_eval::{evaluate_cells, recalculate_sheets, recalculate_with_names};
mod filter;
pub use filter::{
    AutoFilter, ColorFilter, Comparison, DateGroup, FilterMask, FilterRule, Predicate,
};
mod structure;
use structure::adjust_formula_refs;
pub use structure::{
    AxisEdit, AxisTransform, SheetAxis, excel_formula, formula_sheet_targets,
    rename_sheet_references,
};

// ---------------------------------------------------------------------------
// Workbook
// ---------------------------------------------------------------------------

/// Worksheet names in the editor must remain usable in SpreadsheetML.
pub fn valid_sheet_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.encode_utf16().count() <= 31
        && !name.starts_with('\'')
        && !name.ends_with('\'')
        && !name.contains(['[', ']', ':', '*', '?', '/', '\\'])
        && !name.chars().any(char::is_control)
}

pub fn sheet_name_taken(sheets: &[String], name: &str, skip: Option<usize>) -> bool {
    let folded = name.to_lowercase();
    sheets
        .iter()
        .enumerate()
        .any(|(si, other)| Some(si) != skip && other.to_lowercase() == folded)
}

pub fn copy_sheet_name(sheets: &[String], source: usize) -> String {
    let names: std::collections::HashSet<_> = sheets.iter().map(|s| s.to_lowercase()).collect();
    for n in 1.. {
        let suffix = if n == 1 {
            " copy".to_string()
        } else {
            format!(" copy {n}")
        };
        let mut budget = 31 - suffix.len();
        let prefix: String = sheets[source]
            .chars()
            .take_while(|c| {
                if c.len_utf16() > budget {
                    return false;
                }
                budget -= c.len_utf16();
                true
            })
            .collect();
        let name = prefix + &suffix;
        if !names.contains(&name.to_lowercase()) {
            return name;
        }
    }
    unreachable!()
}

#[test]
fn worksheet_names_reserve_suffix_space_and_ignore_case() {
    for name in ["", "   ", "A/B", "'start", "end'", "[old]", "name?", "a:b"] {
        assert!(!valid_sheet_name(name));
    }
    assert!(valid_sheet_name("Sam's Data"));
    let mut names = vec!["A".repeat(31)];
    assert!(valid_sheet_name(&names[0]));
    assert!(!valid_sheet_name(&"a".repeat(32)));
    assert!(sheet_name_taken(&names, &"a".repeat(31), None));
    names.push(copy_sheet_name(&names, 0).to_uppercase());
    let next = copy_sheet_name(&names, 0);
    assert!(valid_sheet_name(&next) && next.ends_with(" copy 2"));
    let next = copy_sheet_name(&["\u{1F980}".repeat(15)], 0);
    assert!(valid_sheet_name(&next));
}

/// A Calc workbook — spreadsheet similar to Excel / Google Sheets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workbook {
    pub id: Uuid,
    pub title: String,
    pub sheets: Vec<Sheet>,
    #[serde(default)]
    pub named_ranges: Vec<NamedRange>,
    #[serde(default)]
    pub pivot_tables: Vec<PivotTable>,
    pub metadata: WorkbookMetadata,
}

/// Workbook-level metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkbookMetadata {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub comment_people: BTreeMap<Uuid, CommentPerson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_properties: Option<Box<crate::ExtendedProperties>>,
    pub author: Option<String>,
    #[serde(default)]
    pub date1904: bool,
    /// Normal style metrics used for implicit cell fonts and column widths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_font: Option<NormalFont>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_warnings: Vec<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub modified_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalFont {
    pub family: String,
    pub points: f32,
}

impl Default for WorkbookMetadata {
    fn default() -> Self {
        let now = chrono::Utc::now();
        Self {
            extended_properties: None,
            author: None,
            comment_people: BTreeMap::new(),
            date1904: false,
            normal_font: None,
            import_warnings: Vec::new(),
            created_at: now,
            modified_at: now,
        }
    }
}

impl Workbook {
    /// Validate the sheet list and return the first selectable tab.
    pub fn validate_sheets(&self) -> Result<usize, String> {
        let mut names = std::collections::HashSet::new();
        let mut ids = std::collections::HashSet::new();
        for sheet in &self.sheets {
            if !ids.insert(sheet.id) {
                return Err("Duplicate worksheet ID".into());
            }
            if let Some(filter) = &sheet.auto_filter {
                filter.validate()?;
            }
            if !valid_sheet_name(&sheet.name) || !names.insert(sheet.name.to_lowercase()) {
                return Err("Invalid or duplicate worksheet name".into());
            }
        }
        self.sheets
            .iter()
            .position(Sheet::is_visible)
            .ok_or_else(|| "Workbook must contain a visible worksheet".into())
    }

    /// Refresh formula caches with references resolved across all worksheets.
    pub fn recalculate(&mut self) -> CalculationStats {
        recalculate_with_names(&mut self.sheets, &self.named_ranges, self.metadata.date1904)
    }

    /// Create a new workbook with a single default sheet named "Sheet1".
    pub fn new(title: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            title,
            sheets: vec![Sheet::new("Sheet1".to_owned())],
            named_ranges: Vec::new(),
            pivot_tables: Vec::new(),
            metadata: WorkbookMetadata::default(),
        }
    }

    /// Add a new sheet and return a mutable reference to it.
    pub fn add_sheet(&mut self, name: String) -> &mut Sheet {
        self.sheets.push(Sheet::new(name));
        self.sheets.last_mut().expect("just pushed")
    }

    /// Edit the sheet and update references to it throughout this workbook.
    pub fn apply_axis_edit(&mut self, sheet_id: Uuid, edit: AxisEdit) -> bool {
        self.try_axis_edit(sheet_id, edit).is_ok()
    }
    fn try_axis_edit(&mut self, sheet_id: Uuid, edit: AxisEdit) -> Result<(), SheetEditError> {
        if !self
            .sheets
            .iter()
            .all(|s| s.chart_ranges_fit(Some(sheet_id), edit))
        {
            return Err(SheetEditError::OutOfBounds);
        }
        let Some(sheet) = self.sheets.iter_mut().find(|sheet| sheet.id == sheet_id) else {
            return Err(SheetEditError::MissingSheet);
        };
        let Some(pivots) = edit.relocate_pivots(sheet_id, &self.pivot_tables) else {
            return Err(SheetEditError::PivotConflict);
        };
        if !sheet.apply_axis_edit(edit) {
            return Err(SheetEditError::OutOfBounds);
        }
        self.pivot_tables = pivots;
        let edited_name = sheet.name.clone();
        for other in self.sheets.iter_mut().filter(|sheet| sheet.id != sheet_id) {
            other.relocate_chart_ranges(Some(sheet_id), Some(edit));
            other.rewrite_validations(edit, &edited_name);
            for cell in other.cells.values_mut() {
                if let Some(formula) = &mut cell.formula {
                    *formula = edit.rewrite_formula(formula, &other.name, &edited_name);
                }
            }
        }
        for range in &mut self.named_ranges {
            range.apply_axis_edit(sheet_id, edit);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Sheet
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SheetVisibility {
    #[default]
    Visible,
    Hidden,
    VeryHidden,
}

impl SheetVisibility {
    pub fn is_visible(&self) -> bool {
        *self == Self::Visible
    }
}

/// A single sheet inside a workbook.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sheet {
    pub id: Uuid,
    #[serde(default, skip_serializing_if = "SheetVisibility::is_visible")]
    pub visibility: SheetVisibility,
    pub name: String,
    #[serde(default, with = "cell_map")]
    pub cells: HashMap<CellRef, Cell>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_column_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_row_height: Option<f32>,
    #[serde(deserialize_with = "crate::index_map::<_, u32, f32, _>")]
    pub column_widths: HashMap<u32, f32>,
    #[serde(deserialize_with = "crate::index_map::<_, u32, f32, _>")]
    pub row_heights: HashMap<u32, f32>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden_rows: BTreeSet<u32>,
    /// Filter exclusion is derived independently of manually hidden rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_filter: Option<AutoFilter>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden_columns: BTreeSet<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub print_areas: Vec<MergedRange>,
    /// Inclusive, zero-based worksheet coordinates, independent of freeze panes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_title_rows: Option<[u32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_title_columns: Option<[u32; 2]>,
    pub frozen_rows: u32,
    pub frozen_cols: u32,
    pub merged_cells: Vec<MergedRange>,
    pub conditional_formats: Vec<ConditionalFormat>,
    #[serde(default)]
    pub data_validations: Vec<DataValidation>,
    #[serde(default)]
    pub charts: Vec<SheetChart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<SheetImage>,
}

/// The engine and editor exchange sorted coordinate/cell pairs.
mod cell_map {
    use super::{Cell, CellRef};
    use serde::de::Error as _;
    use serde::{Deserializer, Serializer};
    use std::collections::HashMap;

    pub fn serialize<S: Serializer>(
        cells: &HashMap<CellRef, Cell>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut pairs = cells.iter().collect::<Vec<_>>();
        pairs.sort_by_key(|(reference, _)| (reference.row, reference.col));
        use super::ArrayFormula;
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(None)?;
        for (point, cell) in pairs {
            match cell.array {
                Some(ArrayFormula::Dynamic { .. } | ArrayFormula::Spill) => {
                    let mut input = cell.clone();
                    if !super::spill::clear_cell(&mut input) {
                        continue;
                    }
                    seq.serialize_element(&(point, input))?;
                }
                _ => seq.serialize_element(&(point, cell))?,
            }
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HashMap<CellRef, Cell>, D::Error> {
        struct Cells;
        impl<'de> serde::de::Visitor<'de> for Cells {
            type Value = HashMap<CellRef, Cell>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of coordinate/cell pairs")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let mut cells = HashMap::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
                while let Some((point, cell)) = seq.next_element::<(CellRef, Cell)>()? {
                    if !cell.valid_text_runs() {
                        return Err(A::Error::custom("invalid cell text runs"));
                    }
                    if cells.insert(point, cell).is_some() {
                        return Err(A::Error::custom("duplicate cell coordinate"));
                    }
                }
                super::array::validate(&cells).map_err(A::Error::custom)?;
                Ok(cells)
            }
        }
        deserializer.deserialize_seq(Cells)
    }
}

impl Sheet {
    pub fn is_visible(&self) -> bool {
        self.visibility.is_visible()
    }

    /// Create a new, empty sheet with the given name.
    pub fn new(name: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            visibility: SheetVisibility::Visible,
            cells: HashMap::new(),
            default_column_width: None,
            default_row_height: None,
            column_widths: HashMap::new(),
            row_heights: HashMap::new(),
            hidden_rows: BTreeSet::new(),
            auto_filter: None,
            hidden_columns: BTreeSet::new(),
            print_areas: Vec::new(),
            print_title_rows: None,
            print_title_columns: None,
            frozen_rows: 0,
            frozen_cols: 0,
            merged_cells: Vec::new(),
            conditional_formats: Vec::new(),
            data_validations: Vec::new(),
            charts: Vec::new(),
            images: Vec::new(),
        }
    }

    /// Replace any existing formula with a literal value at `(row, col)` (both 0-based).
    ///
    /// If the cell already exists its value is replaced; formatting is
    /// preserved.  If the cell does not exist a new one with default
    /// formatting is created.
    pub fn set_cell(&mut self, row: u32, col: u32, value: CellValue) {
        let cell = self.cell_mut_or_default(row, col);
        cell.text_runs.clear();
        cell.array = None;
        cell.formula = None;
        cell.value = value;
    }

    /// Return a reference to the cell at `(row, col)`, if present.
    pub fn get_cell(&self, row: u32, col: u32) -> Option<&Cell> {
        self.cells.get(&CellRef::new(row, col))
    }

    /// Set a formula on the cell at `(row, col)`.
    ///
    /// Invalidate the previous result until the next calculation pass.
    pub fn set_formula(&mut self, row: u32, col: u32, formula: String) {
        let cell = self.cell_mut_or_default(row, col);
        cell.text_runs.clear();
        cell.array = None;
        cell.formula = Some(formula);
        cell.value = CellValue::Empty;
    }

    /// Import a formula alongside a cached result already read from the file.
    pub fn import_formula(&mut self, row: u32, col: u32, formula: String) {
        let cell = self.cell_mut_or_default(row, col);
        cell.text_runs.clear();
        cell.array = None;
        cell.formula = Some(formula);
    }

    pub fn set_comment(&mut self, row: u32, col: u32, author: String, text: String) {
        self.set_annotation(row, col, CellComment::Note(CellNote { author, text }));
    }

    pub fn set_annotation(&mut self, row: u32, col: u32, annotation: CellComment) {
        self.cell_mut_or_default(row, col).comment = Some(Box::new(annotation));
    }

    fn cell_mut_or_default(&mut self, row: u32, col: u32) -> &mut Cell {
        self.cells
            .entry(CellRef::new(row, col))
            .or_insert_with(|| Cell {
                text_runs: Vec::new(),
                value: CellValue::Empty,
                formula: None,
                array: None,
                format: CellFormat::default(),
                comment: None,
            })
    }

    /// Validate a prospective value against every rule covering this cell.
    pub fn validate_value(&self, row: u32, col: u32, value: &CellValue) -> Result<(), String> {
        for validation in &self.data_validations {
            if row >= validation.range_start.row
                && row <= validation.range_end.row
                && col >= validation.range_start.col
                && col <= validation.range_end.col
                && !match &validation.rule {
                    ValidationRule::CustomFormula(_) => {
                        let _scope = EvaluationScope::enter();
                        EVALUATION.with(|slot| {
                            let mut pass = slot.borrow_mut();
                            let pass = pass.as_mut().unwrap();
                            pass.scheduled.insert((0, row, col));
                            pass.values.insert((0, row, col), value.clone());
                        });
                        validate_custom_formulas(
                            std::slice::from_ref(self),
                            &[],
                            false,
                            [(0, CellRef::new(row, col), validation)],
                        )
                        .is_ok()
                    }
                    rule => rule.accepts(value),
                }
            {
                return Err(validation
                    .error_message
                    .clone()
                    .unwrap_or_else(|| "Cell value violates data validation".to_string()));
            }
        }
        Ok(())
    }

    /// Resolve the last matching conditional format for a cell.
    pub fn conditional_format_for(&self, row: u32, col: u32) -> Option<&CellFormat> {
        let value = &self.get_cell(row, col)?.value;
        self.conditional_formats.iter().rev().find_map(|rule| {
            (row >= rule.range_start.row
                && row <= rule.range_end.row
                && col >= rule.range_start.col
                && col <= rule.range_end.col
                && rule.rule.matches(value))
            .then_some(&rule.format)
        })
    }

    /// Differential formats override only specified properties, retaining the
    /// cell's number format, font and geometry for unspecified properties.
    pub fn effective_format(&self, row: u32, col: u32) -> CellFormat {
        let cell = self.get_cell(row, col);
        let mut base = cell.map(|c| c.format.clone()).unwrap_or_default();
        base.horizontal_align = base
            .horizontal_align
            .resolve(cell.map_or(&CellValue::Empty, |c| &c.value));
        if let Some(range) = self
            .merged_cells
            .iter()
            .find(|range| range.start.row == row && range.start.col == col)
        {
            base.borders = merged_cell_borders(range, base.borders, |row, col| {
                self.get_cell(row, col)
                    .map(|cell| cell.format.borders.clone())
            });
        }
        if let Some(diff) = self.conditional_format_for(row, col) {
            if diff.font_family.is_some() {
                base.font_family = diff.font_family.clone();
            }
            if diff.font_size.is_some() {
                base.font_size = diff.font_size;
            }
            if diff.text_color.is_some() {
                base.text_color = diff.text_color.clone();
            }
            if diff.bg_color.is_some() {
                base.bg_color = diff.bg_color.clone();
            }
            if diff.number_format.is_some() {
                base.number_format = diff.number_format.clone();
            }
            base.bold |= diff.bold;
            base.italic |= diff.italic;
            base.underline |= diff.underline;
            if diff.borders.top.is_some() {
                base.borders.top = diff.borders.top.clone();
            }
            if diff.borders.right.is_some() {
                base.borders.right = diff.borders.right.clone();
            }
            if diff.borders.bottom.is_some() {
                base.borders.bottom = diff.borders.bottom.clone();
            }
            if diff.borders.left.is_some() {
                base.borders.left = diff.borders.left.clone();
            }
        }
        base
    }
}

// ---------------------------------------------------------------------------
// Cell reference
// ---------------------------------------------------------------------------

/// A zero-based (row, col) reference to a cell.
#[derive(Debug, Clone, Hash, Eq, PartialEq, Serialize, Deserialize)]
pub struct CellRef {
    pub row: u32,
    pub col: u32,
}

impl CellRef {
    pub const WORKSHEET_ROWS: u32 = 1_048_576;
    pub const WORKSHEET_COLUMNS: u32 = 16_384;

    pub fn new(row: u32, col: u32) -> Self {
        Self { row, col }
    }

    /// Parse A1-style notation (e.g. `"A1"`, `"B3"`, `"AA12"`).
    ///
    /// Column letters are case-insensitive.  Returns `None` if the string is
    /// not valid A1 notation.
    pub fn from_a1(notation: &str) -> Option<Self> {
        let notation = notation.trim();
        if notation.is_empty() {
            return None;
        }

        // Split into letter prefix and digit suffix.
        let col_end = notation
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(notation.len());

        let col_part = &notation[..col_end];
        let row_part = &notation[col_end..];

        if col_part.is_empty() || row_part.is_empty() {
            return None;
        }

        // Ensure all column chars are ASCII letters.
        if !col_part.chars().all(|c| c.is_ascii_alphabetic()) {
            return None;
        }

        // Column: A=0, B=1, ..., Z=25, AA=26, ...
        let col: u32 = col_part.chars().try_fold(0u32, |acc, c| {
            acc.checked_mul(26)?
                .checked_add(c.to_ascii_uppercase() as u32 - b'A' as u32 + 1)
        })?;
        let col = col.checked_sub(1)?; // make 0-based

        // Row: 1-based in A1 notation -> 0-based internally.
        let row: u32 = row_part.parse::<u32>().ok()?.checked_sub(1)?;

        Some(Self { row, col })
    }

    /// Convert to A1-style notation (e.g. `(0, 0) -> "A1"`).
    pub fn to_a1(&self) -> String {
        self.to_a1_with_anchors(false, false)
    }

    pub fn to_a1_with_anchors(&self, absolute_column: bool, absolute_row: bool) -> String {
        let mut col_str = String::new();
        let mut c = u64::from(self.col) + 1; // 1-based for conversion
        while c > 0 {
            c -= 1;
            col_str.push((b'A' + (c % 26) as u8) as char);
            c /= 26;
        }
        // The letters were pushed in reverse order.
        let col_str: String = col_str.chars().rev().collect();
        let col_anchor = if absolute_column { "$" } else { "" };
        let row_anchor = if absolute_row { "$" } else { "" };
        format!(
            "{col_anchor}{col_str}{row_anchor}{}",
            u64::from(self.row) + 1
        )
    }
}

// ---------------------------------------------------------------------------
// Cell value & formatting
// ---------------------------------------------------------------------------

/// The raw value stored in a cell.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "value")]
pub enum CellValue {
    Empty,
    Text(String),
    Number(f64),
    Boolean(bool),
    /// ISO-8601 date string.
    Date(String),
    Error(String),
}

/// Exclusive UTF-8 byte offsets into the cell's plain text, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRun {
    pub end: usize,
    pub color: RunColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunColor {
    Inherit,
    Automatic,
    Rgb([u8; 3]),
}

impl RunColor {
    pub fn css(self) -> Option<String> {
        match self {
            Self::Inherit => None,
            Self::Automatic => Some("#000000".into()),
            Self::Rgb([r, g, b]) => Some(format!("#{r:02X}{g:02X}{b:02X}")),
        }
    }
}

impl TextRun {
    pub fn valid(text: &str, runs: &[Self]) -> bool {
        let mut start = 0;
        runs.iter().all(|run| {
            let ok = start < run.end && text.is_char_boundary(run.end);
            start = run.end;
            ok
        }) && start == text.len()
    }

    pub fn parts<'a>(text: &'a str, runs: &'a [Self]) -> impl Iterator<Item = (&'a str, RunColor)> {
        runs.iter().scan(0, move |start, run| {
            let part = text.get(*start..run.end)?;
            *start = run.end;
            Some((part, run.color))
        })
    }
}

impl Cell {
    pub fn note(&self) -> Option<&CellNote> {
        match self.comment.as_deref()? {
            CellComment::Note(note) => Some(note),
            CellComment::Thread { .. } => None,
        }
    }

    pub fn valid_text_runs(&self) -> bool {
        self.text_runs.is_empty()
            || (self.formula.is_none()
                && matches!(&self.value, CellValue::Text(text) if TextRun::valid(text, &self.text_runs)))
    }
}

/// A traditional spreadsheet note. Its address follows the owning cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellNote {
    pub author: String,
    pub text: String,
}

/// One cell owns either a note or a conversation. A thread's legacy
/// placeholder is generated only when writing a spreadsheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CellComment {
    Note(CellNote),
    Thread { messages: Vec<CommentMessage> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentPerson {
    pub display_name: String,
    pub user_id: Option<String>,
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentMessage {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub person_id: Uuid,
    pub created: Option<chrono::DateTime<chrono::Utc>>,
    pub done: Option<bool>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<CommentMention>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentMention {
    pub id: Uuid,
    pub person_id: Uuid,
    pub start: u32,
    pub length: u32,
}

/// A single cell in a sheet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cell {
    pub value: CellValue,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_runs: Vec<TextRun>,
    pub formula: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub array: Option<ArrayFormula>,
    #[serde(default)]
    pub format: CellFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<Box<CellComment>>,
}

/// Visual formatting applied to a cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellFormat {
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub text_color: Option<String>,
    pub bg_color: Option<String>,
    pub horizontal_align: HAlign,
    pub vertical_align: VAlign,
    pub number_format: Option<String>,
    /// XLSX built-in format 14 follows the host's regional short date.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub localized_short_date: bool,
    pub borders: CellBorders,
    pub wrap_text: bool,
}

impl Default for CellFormat {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: None,
            bold: false,
            italic: false,
            underline: false,
            text_color: None,
            bg_color: None,
            horizontal_align: HAlign::General,
            vertical_align: VAlign::Bottom,
            number_format: None,
            localized_short_date: false,
            borders: CellBorders::default(),
            wrap_text: false,
        }
    }
}

/// Horizontal alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HAlign {
    General,
    Left,
    Center,
    Right,
}

impl HAlign {
    /// General formatting follows the current result, including recalculated formulas.
    pub fn resolve(self, value: &CellValue) -> Self {
        match (self, value) {
            (Self::General, CellValue::Date(_) | CellValue::Number(_)) => Self::Right,
            (Self::General, CellValue::Boolean(_) | CellValue::Error(_)) => Self::Center,
            (Self::General, _) => Self::Left,
            _ => self,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Left => "left",
            Self::Right => "right",
            Self::Center => "center",
        }
    }
}

/// Vertical alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VAlign {
    Top,
    Middle,
    Bottom,
}

// ---------------------------------------------------------------------------
// Borders
// ---------------------------------------------------------------------------

/// The four borders of a cell.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CellBorders {
    pub top: Option<Border>,
    pub right: Option<Border>,
    pub bottom: Option<Border>,
    pub left: Option<Border>,
}

/// A single border edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Border {
    pub style: BorderStyle,
    pub color: String,
}

/// Visual style of a border line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BorderStyle {
    Thin,
    Medium,
    Thick,
    Dashed,
    Dotted,
    Double,
}

// ---------------------------------------------------------------------------
// Merged cells & conditional formatting
// ---------------------------------------------------------------------------

/// A rectangular range of merged cells.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergedRange {
    pub start: CellRef,
    pub end: CellRef,
}

/// OOXML stores a merged area's four outside borders on its edge cells. A
/// rendered spanning cell must read those edges without rewriting any cells.
pub fn merged_cell_borders(
    range: &MergedRange,
    mut borders: CellBorders,
    mut get: impl FnMut(u32, u32) -> Option<CellBorders>,
) -> CellBorders {
    if range.start.row > range.end.row
        || range.start.col > range.end.col
        || range.end.row - range.start.row > 10000
        || range.end.col - range.start.col > 16384
    {
        return borders;
    }
    if borders.top.is_none() {
        borders.top = (range.start.col..=range.end.col)
            .find_map(|col| get(range.start.row, col).and_then(|b| b.top));
    }
    if borders.bottom.is_none() {
        borders.bottom = (range.start.col..=range.end.col)
            .find_map(|col| get(range.end.row, col).and_then(|b| b.bottom));
    }
    if borders.left.is_none() {
        borders.left = (range.start.row..=range.end.row)
            .find_map(|row| get(row, range.start.col).and_then(|b| b.left));
    }
    if borders.right.is_none() {
        borders.right = (range.start.row..=range.end.row)
            .find_map(|row| get(row, range.end.col).and_then(|b| b.right));
    }
    borders
}

/// A conditional formatting rule applied to a range.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionalFormat {
    pub range_start: CellRef,
    pub range_end: CellRef,
    pub rule: ConditionalRule,
    pub format: CellFormat,
}

/// The predicate for a conditional format rule.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ConditionalRule {
    GreaterThan(f64),
    LessThan(f64),
    Between(f64, f64),
    EqualTo(String),
    ContainsText(String),
    IsEmpty,
    IsNotEmpty,
}

impl ConditionalRule {
    /// Return whether this rule matches a cell value. This is shared by the
    /// frontend renderer and exporters so conditional formatting has one
    /// deterministic interpretation.
    pub fn matches(&self, value: &CellValue) -> bool {
        let number = match value {
            CellValue::Number(value) => Some(*value),
            CellValue::Text(value) => value.parse().ok(),
            _ => None,
        };
        let text = || -> std::borrow::Cow<'_, str> {
            match value {
                CellValue::Text(value) | CellValue::Date(value) | CellValue::Error(value) => {
                    value.as_str().into()
                }
                CellValue::Boolean(true) => "TRUE".into(),
                CellValue::Boolean(false) => "FALSE".into(),
                CellValue::Number(number) => number.to_string().into(),
                CellValue::Empty => "".into(),
            }
        };
        match self {
            Self::GreaterThan(limit) => number.is_some_and(|value| value > *limit),
            Self::LessThan(limit) => number.is_some_and(|value| value < *limit),
            Self::Between(low, high) => number.is_some_and(|value| value >= *low && value <= *high),
            Self::EqualTo(expected) => {
                text().as_ref() == expected
                    || expected
                        .parse::<f64>()
                        .ok()
                        .is_some_and(|expected| number == Some(expected))
            }
            Self::ContainsText(fragment) => text().contains(fragment),
            Self::IsEmpty => text().is_empty(),
            Self::IsNotEmpty => !text().is_empty(),
        }
    }
}

/// Input constraint attached to a worksheet range.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataValidation {
    pub range_start: CellRef,
    pub range_end: CellRef,
    pub rule: ValidationRule,
    pub input_message: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ValidationRule {
    WholeNumberBetween(i64, i64),
    DecimalBetween(f64, f64),
    List(Vec<String>),
    DateBetween(f64, f64),
    TextLengthBetween(u32, u32),
    CustomFormula(String),
}

/// Evaluate against the proposed worksheet state, sharing one dependency cache.
/// References are relative to the top-left cell of the validation range.
pub fn validate_custom_formulas<'a>(
    sheets: &[Sheet],
    names: &[NamedRange],
    date1904: bool,
    checks: impl IntoIterator<Item = (usize, CellRef, &'a DataValidation)>,
) -> Result<(), String> {
    let _scope = EvaluationScope::enter();
    let view = WorkbookView::with_names(sheets, names, date1904);
    for (si, point, validation) in checks {
        let ValidationRule::CustomFormula(formula) = &validation.rule else {
            return Err("Expected a custom validation formula".into());
        };
        if si >= sheets.len() {
            return Err("Missing validation worksheet".into());
        }
        let origin = &validation.range_start;
        let shifted = adjust_formula_refs(
            formula,
            i64::from(point.row) - i64::from(origin.row),
            i64::from(point.col) - i64::from(origin.col),
        );
        match view.at(si).evaluate_formula(&shifted) {
            CellValue::Boolean(true) => {}
            CellValue::Number(n) if n.is_finite() && n != 0.0 => {}
            CellValue::Error(error) => {
                return Err(format!(
                    "Cannot evaluate validation at {}: {error}",
                    point.to_a1()
                ));
            }
            _ => {
                return Err(validation
                    .error_message
                    .clone()
                    .unwrap_or_else(|| "Cell value violates data validation".into()));
            }
        }
    }
    Ok(())
}

impl ValidationRule {
    pub fn accepts(&self, value: &CellValue) -> bool {
        match self {
            Self::WholeNumberBetween(low, high) => match value {
                CellValue::Number(value) => {
                    value.fract() == 0.0 && *value >= *low as f64 && *value <= *high as f64
                }
                _ => false,
            },
            Self::DecimalBetween(low, high) | Self::DateBetween(low, high) => {
                matches!(value, CellValue::Number(value) if value >= low && value <= high)
            }
            Self::List(options) => {
                matches!(value, CellValue::Text(value) if options.iter().any(|item| item == value))
            }
            Self::TextLengthBetween(low, high) => match value {
                CellValue::Text(value) => {
                    let length = value.chars().count() as u32;
                    length >= *low && length <= *high
                }
                _ => false,
            },
            // Without a worksheet context a formula cannot authorize input.
            Self::CustomFormula(_) => false,
        }
    }
}

/// Persisted chart definition anchored to a worksheet range.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetChart {
    pub id: Uuid,
    pub title: String,
    pub chart_type: SheetChartType,
    pub source: ChartSource,
    pub anchor_start: CellRef,
    pub anchor_end: CellRef,
    /// Cached categories and series preserve imported literal/external chart data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_data: Option<crate::slides::ChartData>,
    /// Pixel extents and within-cell offsets from a DrawingML anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing: Option<SheetDrawingPosition>,
}

impl SheetChart {
    /// The persisted worksheet title is authoritative after a rename; cached
    /// DrawingML presentation supplies only the remaining chart styling.
    pub fn resolved_presentation(&self) -> crate::slides::ChartPresentation {
        let mut presentation = self
            .cached_data
            .as_ref()
            .and_then(|d| d.presentation.clone())
            .unwrap_or_default();
        presentation.title = (!self.title.is_empty()).then(|| self.title.clone());
        presentation
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetDrawingPosition {
    pub offset_x: f32,
    pub offset_y: f32,
    pub width: f32,
    pub height: f32,
}

pub const MAX_SHEET_DRAWINGS: usize = 1000;
pub const MAX_WORKBOOK_DRAWINGS: usize = 5000;

/// Prepared sparse prefix sums. Far-away anchors cost one binary search rather
/// than scanning every intervening row, and all drawings share the same index.
pub struct SheetDrawingLayout {
    default_column_width: f64,
    default_row_height: f64,
    columns: Vec<(u32, f64)>,
    rows: Vec<(u32, f64)>,
    filter: FilterMask,
}
impl SheetDrawingLayout {
    fn new(sheet: &Sheet, filter: FilterMask) -> Self {
        fn prefix(
            values: &HashMap<u32, f32>,
            hidden: &BTreeSet<u32>,
            filter: &FilterMask,
            default: f64,
            maximum: u32,
            limit: f64,
        ) -> Vec<(u32, f64)> {
            let mut out = values
                .iter()
                .filter(|(index, value)| {
                    **index < maximum
                        && value.is_finite()
                        && !hidden.contains(index)
                        && !filter.hidden(**index)
                })
                .map(|(index, value)| (*index, f64::from(*value).clamp(1., limit) - default))
                .filter(|(_, delta)| *delta != 0.)
                .chain(
                    hidden
                        .range(..maximum)
                        .filter(|&&index| !filter.hidden(index))
                        .map(|&index| (index, -default)),
                )
                .collect::<Vec<_>>();
            out.sort_by_key(|(index, _)| *index);
            let mut sum = 0.;
            for (_, delta) in &mut out {
                sum += *delta;
                *delta = sum;
            }
            out
        }
        let default_column_width = sheet.default_column_width_px();
        let default_row_height = sheet.default_row_height_px();
        Self {
            default_column_width,
            default_row_height,
            columns: prefix(
                &sheet.column_widths,
                &sheet.hidden_columns,
                &FilterMask::default(),
                default_column_width,
                16384,
                2048.,
            ),
            rows: prefix(
                &sheet.row_heights,
                &sheet.hidden_rows,
                &filter,
                default_row_height,
                1048576,
                1000.,
            ),
            filter,
        }
    }
    fn offset(entries: &[(u32, f64)], count: u32, default: f64) -> f64 {
        let end = entries.partition_point(|(index, _)| *index < count);
        f64::from(count) * default
            + end
                .checked_sub(1)
                .map(|index| entries[index].1)
                .unwrap_or(0.)
    }
    pub fn column_offset(&self, count: u32) -> f64 {
        Self::offset(&self.columns, count.min(16384), self.default_column_width)
    }
    pub fn row_offset(&self, count: u32) -> f64 {
        let count = count.min(CellRef::WORKSHEET_ROWS);
        Self::offset(&self.rows, count, self.default_row_height)
            - f64::from(self.filter.hidden_before(count)) * self.default_row_height
    }
    pub fn drawing_bounds(
        &self,
        start: &CellRef,
        position: &SheetDrawingPosition,
    ) -> (f64, f64, f64, f64) {
        let valid = |n: f32, fallback: f64| {
            if n.is_finite() {
                f64::from(n).clamp(0., 100000.)
            } else {
                fallback
            }
        };
        (
            self.column_offset(start.col) + valid(position.offset_x, 0.),
            self.row_offset(start.row) + valid(position.offset_y, 0.),
            valid(position.width, 320.).max(1.),
            valid(position.height, 200.).max(1.),
        )
    }
    pub fn chart_bounds(&self, chart: &SheetChart) -> (f64, f64, f64, f64) {
        if let Some(drawing) = &chart.drawing {
            return self.drawing_bounds(&chart.anchor_start, drawing);
        }
        let x = self.column_offset(chart.anchor_start.col);
        let y = self.row_offset(chart.anchor_start.row);
        (
            x,
            y,
            (self.column_offset(chart.anchor_end.col) - x).max(1.),
            (self.row_offset(chart.anchor_end.row) - y).max(1.),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetImage {
    pub id: Uuid,
    pub name: String,
    pub data_url: String,
    pub anchor_start: CellRef,
    pub drawing: SheetDrawingPosition,
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub crop: [f32; 4],
}

impl Sheet {
    pub fn drawing_layout(&self, date1904: bool) -> SheetDrawingLayout {
        self.drawing_layout_with_filter(self.filter_mask(date1904))
    }
    pub fn drawing_layout_with_filter(&self, filter: FilterMask) -> SheetDrawingLayout {
        SheetDrawingLayout::new(self, filter)
    }
    fn default_column_width_px(&self) -> f64 {
        self.default_column_width
            .map(f64::from)
            .filter(|value| value.is_finite())
            .unwrap_or(80.)
            .clamp(1., 2048.)
    }

    pub fn column_width_px(&self, column: u32) -> f64 {
        self.column_widths
            .get(&column)
            .copied()
            .map(f64::from)
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| self.default_column_width_px())
            .clamp(1., 2048.)
    }
    fn default_row_height_px(&self) -> f64 {
        self.default_row_height
            .map(f64::from)
            .filter(|v| v.is_finite())
            .unwrap_or(24.)
            .clamp(1., 1000.)
    }
    pub fn row_height_px(&self, row: u32) -> f64 {
        self.row_heights
            .get(&row)
            .copied()
            .map(f64::from)
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| self.default_row_height_px())
            .clamp(1., 1000.)
    }
}

mod chart;
pub use chart::{ChartBinding, ChartSource, ChartWorkbook, ResolvedChart, SheetChartSource};

#[cfg(test)]
mod drawing_layout_tests {
    use super::*;
    #[test]
    fn full_column_filter_offsets_do_not_expand_or_double_count_hidden_rows() {
        let mut sheet = Sheet::new("Filtered".into());
        sheet.auto_filter = Some(AutoFilter {
            range: MergedRange {
                start: CellRef::new(0, 0),
                end: CellRef::new(CellRef::WORKSHEET_ROWS - 1, 0),
            },
            columns: [(0, FilterRule::contains("yes"))].into(),
        });
        for r in [2, 500_000, 999_999] {
            sheet.set_cell(r, 0, CellValue::Text("yes".into()));
        }
        sheet
            .row_heights
            .extend([(2, 40.), (3, 100.), (500_000, 80.)]);
        sheet.hidden_rows.extend([3, 500_000]);
        let layout = sheet.drawing_layout(false);
        assert_eq!(layout.row_offset(999_999), 64.);
        assert_eq!(layout.row_offset(CellRef::WORKSHEET_ROWS), 88.);
        assert_eq!(layout.rows.len(), 2);
    }

    #[test]
    fn sparse_far_anchors_share_prepared_offsets_without_expanding_empty_rows() {
        let mut sheet = Sheet::new("Sparse".into());
        sheet.row_heights.insert(0, 40.);
        sheet.row_heights.insert(999999, 30.);
        sheet.column_widths.insert(0, 120.);
        sheet.column_widths.insert(16383, 90.);
        let layout = sheet.drawing_layout(false);
        let position = SheetDrawingPosition {
            offset_x: 3.,
            offset_y: 7.,
            width: 260.,
            height: 140.,
        };
        let anchor = CellRef::new(1_000_000, 16_383);
        let bounds = layout.drawing_bounds(&anchor, &position);
        assert_eq!(
            bounds,
            (
                16_383. * 80. + 40. + 3.,
                1_000_000. * 24. + 22. + 7.,
                260.,
                140.
            )
        );
        assert_eq!((layout.rows.len(), layout.columns.len()), (2, 2));
        for offset in 0..1000 {
            let bounds = layout.drawing_bounds(&CellRef::new(1_000_000 - offset, 16383), &position);
            assert!(bounds.1.is_finite() && bounds.1 > 20_000_000.);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SheetChartType {
    Bar,
    Line,
    Pie,
    Area,
    Doughnut,
    Scatter,
}

/// A compact pivot-table specification. `refresh_pivot` materialises its
/// grouped output into the target sheet using the current source cells.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PivotTable {
    pub id: Uuid,
    pub name: String,
    pub source_sheet_id: Uuid,
    pub source_start: CellRef,
    pub source_end: CellRef,
    pub target_sheet_id: Uuid,
    pub target: CellRef,
    pub row_field_col: u32,
    pub value_field_col: u32,
    pub aggregation: PivotAggregation,
    pub filters: Vec<PivotFilter>,
    /// Rows in the last materialized two-column result, excluding headings.
    /// Refresh replaces this region and refuses to expand over other values.
    pub output_rows: u32,
}

/// Report filters retain typed values across cache rebuilds and source reordering.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PivotFilter {
    pub col: u32,
    pub selection: PivotSelection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PivotSelection {
    All,
    Single(CellValue),
    /// Multi-selection excludes hidden items. New items are visible by default.
    Exclude(Vec<CellValue>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotAggregation {
    Sum,
    Count,
    Average,
}

// ===========================================================================
// Selection
// ===========================================================================

/// A rectangular selection of cells.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Selection {
    pub start: CellRef,
    pub end: CellRef,
}

// ===========================================================================
// Formula engine – tokeniser, parser, evaluator
// ===========================================================================

use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;

/// Tokens produced by the formula lexer.
#[derive(Debug, Clone, PartialEq)]
enum Token {
    RefError,
    Number(f64),
    StringLit(String),
    Bool(bool),
    Ident(String),
    SheetName(String),
    CellReference(CellRef),
    /// Operators / punctuation
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Ampersand,
    Eq,
    Neq,
    Lt,
    Gt,
    Le,
    Ge,
    LParen,
    RParen,
    Comma,
    Colon,
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Token::RefError => write!(f, "#REF!"),
            Token::Number(n) => write!(f, "{n}"),
            Token::StringLit(s) => write!(f, "\"{s}\""),
            Token::Bool(b) => write!(f, "{}", if *b { "TRUE" } else { "FALSE" }),
            Token::Ident(s) => write!(f, "{s}"),
            Token::SheetName(s) => write!(f, "'{}'!", s.replace('\'', "''")),
            Token::CellReference(cell) => f.write_str(&cell.to_a1()),
            Token::Plus => write!(f, "+"),
            Token::Minus => write!(f, "-"),
            Token::Star => write!(f, "*"),
            Token::Slash => write!(f, "/"),
            Token::Caret => write!(f, "^"),
            Token::Ampersand => write!(f, "&"),
            Token::Eq => write!(f, "="),
            Token::Neq => write!(f, "<>"),
            Token::Lt => write!(f, "<"),
            Token::Gt => write!(f, ">"),
            Token::Le => write!(f, "<="),
            Token::Ge => write!(f, ">="),
            Token::LParen => write!(f, "("),
            Token::RParen => write!(f, ")"),
            Token::Comma => write!(f, ","),
            Token::Colon => write!(f, ":"),
        }
    }
}

// ---------------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------------

/// Tokenise a formula string (the leading `=` should already be stripped).
fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < len {
        let ch = chars[i];
        match ch {
            '#' if chars.get(i..i + 5).is_some_and(|s| {
                s.iter()
                    .zip("#REF!".chars())
                    .all(|(a, b)| a.eq_ignore_ascii_case(&b))
            }) =>
            {
                tokens.push(Token::RefError);
                i += 5;
            }
            // whitespace – skip
            ' ' | '\t' | '\r' | '\n' => {
                i += 1;
            }

            // Double quotes delimit text; single quotes delimit worksheet names.
            // In both forms a doubled delimiter represents one literal character.
            '"' | '\'' => {
                let delimiter = ch;
                i += 1;
                let mut s = String::new();
                loop {
                    let Some(&ch) = chars.get(i) else {
                        return Err("Unterminated quoted text or sheet name".into());
                    };
                    i += 1;
                    if ch == delimiter {
                        if chars.get(i) != Some(&ch) {
                            break;
                        }
                        i += 1;
                    }
                    s.push(ch);
                }
                if ch == '\'' {
                    if chars.get(i) != Some(&'!') {
                        return Err("Expected ! after worksheet name".into());
                    }
                    i += 1;
                    tokens.push(Token::SheetName(s));
                } else {
                    tokens.push(Token::StringLit(s));
                }
            }

            // number – starts with a digit or a decimal point followed by digit
            '0'..='9' | '.'
                if {
                    // only treat '.' as number start if next char is digit
                    ch != '.' || (i + 1 < len && chars[i + 1].is_ascii_digit())
                } =>
            {
                let start = i;
                // A digit-leading worksheet name may resemble a number or exponent.
                let mut name_end = i + 1;
                while name_end < len
                    && (chars[name_end].is_alphanumeric() || matches!(chars[name_end], '_' | '.'))
                {
                    name_end += 1;
                }
                if chars.get(name_end) == Some(&'!') {
                    tokens.push(Token::SheetName(chars[start..name_end].iter().collect()));
                    i = name_end + 1;
                    continue;
                }
                while i < len && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                // handle scientific notation
                if i < len && (chars[i] == 'e' || chars[i] == 'E') {
                    i += 1;
                    if i < len && (chars[i] == '+' || chars[i] == '-') {
                        i += 1;
                    }
                    while i < len && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let num_str: String = chars[start..i].iter().collect();
                match num_str.parse::<f64>() {
                    Ok(n) => tokens.push(Token::Number(n)),
                    Err(_) => return Err(format!("Invalid number: {num_str}")),
                }
            }

            // operators and punctuation
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '&' => {
                tokens.push(Token::Ampersand);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            ':' => {
                tokens.push(Token::Colon);
                i += 1;
            }
            '=' => {
                tokens.push(Token::Eq);
                i += 1;
            }
            '<' => {
                if i + 1 < len && chars[i + 1] == '>' {
                    tokens.push(Token::Neq);
                    i += 2;
                } else if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::Le);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < len && chars[i + 1] == '=' {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }

            // identifier / cell-reference / bool
            _ if ch.is_alphabetic() || matches!(ch, '_' | '$' | '.') => {
                let start = i;
                // Consume letters, digits, underscore, dollar sign
                while i < len && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$' | '.'))
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let upper = word.to_ascii_uppercase();

                if chars.get(i) == Some(&'!') {
                    i += 1;
                    tokens.push(Token::SheetName(word));
                } else if upper == "TRUE" {
                    tokens.push(Token::Bool(true));
                } else if upper == "FALSE" {
                    tokens.push(Token::Bool(false));
                } else if chars.get(i) != Some(&'(')
                    && let Some(cell) = structure::cell_operand(&word)
                {
                    tokens.push(Token::CellReference(cell));
                } else {
                    tokens.push(Token::Ident(upper));
                }
            }

            _ => {
                return Err(format!("Unexpected character: '{ch}'"));
            }
        }
    }

    Ok(tokens)
}

// ---------------------------------------------------------------------------
// AST
// ---------------------------------------------------------------------------

// Parse and validate calls once. The evaluator and dependency planner share
// the same identifiers and the verification suite consumes the public catalog.
macro_rules! functions {
    ($($kind:ident => ($name:literal, $min:literal, $max:literal)),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Builtin { $($kind,)* Sequence, Unknown, InvalidArity }

        pub const SCALAR_FUNCTIONS: &[(&str, usize, usize)] = &[$(($name, $min, $max)),*];

        impl Builtin {
            fn parse(name: &str, count: usize) -> Self {
                match name {
                    $($name => if ($min..=$max).contains(&count) { Self::$kind } else { Self::InvalidArity },)*
                    "SEQUENCE" | "_XLFN.SEQUENCE" => if (1..=4).contains(&count) { Self::Sequence } else { Self::InvalidArity },
                    _ => Self::Unknown,
                }
            }
        }
    }
}

functions! {
    Sum => ("SUM",1,255), Average => ("AVERAGE",1,255), Count => ("COUNT",1,255),
    CountA => ("COUNTA",1,255), Min => ("MIN",1,255), Max => ("MAX",1,255),
    If => ("IF",2,3), IfError => ("IFERROR",2,2), Abs => ("ABS",1,1), Round => ("ROUND",2,2),
    Concatenate => ("CONCATENATE",1,255), Len => ("LEN",1,1), Left => ("LEFT",1,2),
    Right => ("RIGHT",1,2), Mid => ("MID",3,3), Upper => ("UPPER",1,1),
    Lower => ("LOWER",1,1), Trim => ("TRIM",1,1), Now => ("NOW",0,0), Today => ("TODAY",0,0),
    VLookup => ("VLOOKUP",3,4), CountIf => ("COUNTIF",2,2), SumIf => ("SUMIF",2,3),
}

impl Builtin {
    fn aggregate(self) -> bool {
        matches!(
            self,
            Self::Sum | Self::Average | Self::Count | Self::CountA | Self::Min | Self::Max
        )
    }
}

#[derive(Debug, Clone)]
enum Expr {
    RefError,
    Number(f64),
    StringLit(String),
    Bool(bool),
    Name(Option<String>, String),
    CellRef(FormulaReference),
    Spill(FormulaReference),
    Range(FormulaReference, FormulaReference),
    UnaryMinus(Box<Expr>),
    BinaryOp(Box<Expr>, BinOp, Box<Expr>),
    FunctionCall(Builtin, Vec<Expr>),
}

#[derive(Debug, Clone)]
struct FormulaReference {
    sheet: Option<String>,
    cell: CellRef,
}

#[derive(Debug, Clone, Copy)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Neq,
    Lt,
    Gt,
    Le,
    Ge,
}

// ---------------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------------

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn advance(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let tok = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn expect(&mut self, expected: &Token) -> Result<(), String> {
        match self.advance() {
            Some(ref tok) if tok == expected => Ok(()),
            Some(tok) => Err(format!("Expected {expected}, got {tok}")),
            None => Err(format!("Expected {expected}, got end of input")),
        }
    }

    /// Top-level: parse a full expression.
    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_compare()
    }

    /// compare = concat (("=" | "<>" | "<" | ">" | "<=" | ">=") concat)*
    fn parse_compare(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_concat()?;
        loop {
            let op = match self.peek() {
                Some(Token::Eq) => BinOp::Eq,
                Some(Token::Neq) => BinOp::Neq,
                Some(Token::Lt) => BinOp::Lt,
                Some(Token::Gt) => BinOp::Gt,
                Some(Token::Le) => BinOp::Le,
                Some(Token::Ge) => BinOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.parse_concat()?;
            left = Expr::BinaryOp(Box::new(left), op, Box::new(right));
        }
        Ok(left)
    }

    /// concat = add (("&") add)*
    fn parse_concat(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_add()?;
        while let Some(Token::Ampersand) = self.peek() {
            self.advance();
            let right = self.parse_add()?;
            left = Expr::BinaryOp(Box::new(left), BinOp::Concat, Box::new(right));
        }
        Ok(left)
    }

    /// add = mul (("+" | "-") mul)*
    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                Some(Token::Plus) => BinOp::Add,
                Some(Token::Minus) => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_mul()?;
            left = Expr::BinaryOp(Box::new(left), op, Box::new(right));
        }
        Ok(left)
    }

    /// mul = power (("*" | "/") power)*
    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut left = self.parse_power()?;
        loop {
            let op = match self.peek() {
                Some(Token::Star) => BinOp::Mul,
                Some(Token::Slash) => BinOp::Div,
                _ => break,
            };
            self.advance();
            let right = self.parse_power()?;
            left = Expr::BinaryOp(Box::new(left), op, Box::new(right));
        }
        Ok(left)
    }

    /// power = unary ("^" unary)*
    fn parse_power(&mut self) -> Result<Expr, String> {
        let mut base = self.parse_unary()?;
        while let Some(Token::Caret) = self.peek() {
            self.advance();
            let exp = self.parse_unary()?;
            base = Expr::BinaryOp(Box::new(base), BinOp::Pow, Box::new(exp));
        }
        Ok(base)
    }

    /// unary = "-" unary | primary
    fn parse_unary(&mut self) -> Result<Expr, String> {
        if let Some(Token::Minus) = self.peek() {
            self.advance();
            let inner = self.parse_unary()?;
            return Ok(Expr::UnaryMinus(Box::new(inner)));
        }
        // skip unary +
        if let Some(Token::Plus) = self.peek() {
            self.advance();
            return self.parse_unary();
        }
        self.parse_primary()
    }

    /// primary = number | string | bool | function_call | cell_range | "(" expr ")"
    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.peek().cloned() {
            Some(Token::RefError) => {
                self.advance();
                Ok(Expr::RefError)
            }
            Some(Token::Number(n)) => {
                self.advance();
                Ok(Expr::Number(n))
            }
            Some(Token::StringLit(s)) => {
                self.advance();
                Ok(Expr::StringLit(s))
            }
            Some(Token::Bool(b)) => {
                self.advance();
                Ok(Expr::Bool(b))
            }
            Some(Token::Ident(name)) => {
                self.advance();
                if self.peek() != Some(&Token::LParen) {
                    return Ok(Expr::Name(None, name.to_lowercase()));
                }
                self.advance();
                let mut args = Vec::new();
                if self.peek() != Some(&Token::RParen) {
                    let optional = matches!(name.as_str(), "SEQUENCE" | "_XLFN.SEQUENCE");
                    let argument = |parser: &mut Self| {
                        if optional && matches!(parser.peek(), Some(Token::Comma | Token::RParen)) {
                            Ok(Expr::Number(1.))
                        } else {
                            parser.parse_expr()
                        }
                    };
                    args.push(argument(self)?);
                    while let Some(Token::Comma) = self.peek() {
                        self.advance();
                        args.push(argument(self)?);
                    }
                }
                self.expect(&Token::RParen)?;
                if name == "_XLFN.ANCHORARRAY" || name == "ANCHORARRAY" {
                    return match args.as_slice() {
                        [Expr::CellRef(start)] => Ok(Expr::Spill(start.clone())),
                        _ => Ok(Expr::RefError),
                    };
                }
                Ok(Expr::FunctionCall(Builtin::parse(&name, args.len()), args))
            }
            Some(Token::SheetName(sheet))
                if matches!(self.tokens.get(self.pos + 1), Some(Token::Ident(_))) =>
            {
                self.advance();
                let Some(Token::Ident(name)) = self.advance() else {
                    unreachable!()
                };
                Ok(Expr::Name(Some(sheet), name.to_lowercase()))
            }
            Some(Token::SheetName(_) | Token::CellReference(_)) => {
                let start = self.parse_reference()?;
                if self.peek() == Some(&Token::Colon) {
                    self.advance();
                    Ok(Expr::Range(start, self.parse_reference()?))
                } else {
                    Ok(Expr::CellRef(start))
                }
            }
            Some(Token::LParen) => {
                self.advance();
                let expr = self.parse_expr()?;
                self.expect(&Token::RParen)?;
                Ok(expr)
            }
            Some(tok) => Err(format!("Unexpected token: {tok}")),
            None => Err("Unexpected end of expression".into()),
        }
    }

    fn parse_reference(&mut self) -> Result<FormulaReference, String> {
        let (sheet, reference) = match self.advance() {
            Some(Token::SheetName(sheet)) => (Some(sheet), self.advance()),
            reference => (None, reference),
        };
        let Some(Token::CellReference(cell)) = reference else {
            return Err("Expected an A1 cell reference".into());
        };
        Ok(FormulaReference { sheet, cell })
    }
}

/// Estimate synchronous evaluation work for a small formula. Names can
/// expand to arbitrary ranges, and concatenation can expand its output.
/// Defer both to a worker. Count all visits even for sparse ranges.
pub fn inline_formula_cost(formula: &str) -> Option<usize> {
    if formula.len() > 4096 || formula.contains('#') {
        return None;
    }
    let mut cost = formula.len();
    let tokens = tokenize(formula_body(formula)).ok()?;
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Ampersand => return None,
            Token::Ident(name)
                if matches!(
                    name.as_str(),
                    "CONCATENATE"
                        | "SEQUENCE"
                        | "_XLFN.SEQUENCE"
                        | "_XLFN.ANCHORARRAY"
                        | "ANCHORARRAY"
                ) || tokens.get(i + 1) != Some(&Token::LParen) =>
            {
                return None;
            }
            Token::Colon => {
                let Token::CellReference(start) = tokens.get(i.checked_sub(1)?)? else {
                    return None;
                };
                let Token::CellReference(end) = tokens.get(i + 1)? else {
                    return None;
                };
                let rows = u64::from(start.row.abs_diff(end.row)) + 1;
                let cols = u64::from(start.col.abs_diff(end.col)) + 1;
                cost = cost.checked_add(usize::try_from(rows * cols * 4).ok()?)?;
            }
            _ => {}
        }
    }
    Some(cost)
}

/// Parse a formula string into an AST.
fn formula_parser(input: &str) -> Result<Parser, String> {
    if input.len() > 16_384 {
        return Err("Formula exceeds calculation budget".into());
    }
    let tokens = if input.contains('#') {
        tokenize(&excel_formula(input))?
    } else {
        tokenize(input)?
    };
    let mut nesting = 0usize;
    for token in &tokens {
        if matches!(token, Token::LParen) {
            nesting += 1;
        }
        if nesting > 64 || tokens.len() > 512 {
            return Err("Formula exceeds calculation budget".into());
        }
        if matches!(token, Token::RParen) {
            nesting = nesting.saturating_sub(1);
        }
    }
    if tokens.is_empty() {
        return Err("Empty formula".into());
    }
    Ok(Parser::new(tokens))
}

fn parse_formula(input: &str) -> Result<Expr, String> {
    let mut parser = formula_parser(input)?;
    let expr = parser.parse_expr()?;
    if parser.pos < parser.tokens.len() {
        return Err(format!(
            "Unexpected token after expression: {}",
            parser.tokens[parser.pos]
        ));
    }
    Ok(expr)
}

// ---------------------------------------------------------------------------
// Evaluator
// ---------------------------------------------------------------------------

/// Limits apply to a complete evaluation pass, shared by browser and exports.
pub const MAX_CALCULATION_STEPS: usize = 1_000_000;
pub const MAX_RANGE_CELLS: u64 = 100_000;
const MAX_EVALUATION_DEPTH: usize = 128;

#[derive(Debug, Clone, Copy, Default)]
pub struct CalculationStats {
    pub evaluated_cells: usize,
    pub expression_steps: usize,
    pub parsed_formulas: usize,
    pub budget_exceeded: bool,
}

#[derive(Default)]
struct EvaluationPass {
    scheduled: HashSet<CellKey>,
    visiting: HashSet<CellKey>,
    values: HashMap<CellKey, CellValue>,
    parsed: HashMap<String, Result<std::rc::Rc<Expr>, String>>,
    stats: CalculationStats,
    depth: usize,
    memo_bytes: usize,
}
thread_local! {
    static EVALUATION: RefCell<Option<EvaluationPass>> = const { RefCell::new(None) };
}
struct EvaluationScope(bool);
impl EvaluationScope {
    fn enter() -> Self {
        Self(EVALUATION.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                *slot = Some(EvaluationPass::default());
                true
            } else {
                false
            }
        }))
    }
}
impl Drop for EvaluationScope {
    fn drop(&mut self) {
        if self.0 {
            EVALUATION.with(|slot| *slot.borrow_mut() = None);
        }
    }
}
fn charge_calculation(steps: usize) -> bool {
    EVALUATION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(pass) = slot.as_mut() else {
            return true;
        };
        pass.stats.expression_steps = pass.stats.expression_steps.saturating_add(steps);
        if pass.stats.expression_steps > MAX_CALCULATION_STEPS {
            pass.stats.budget_exceeded = true;
        }
        !pass.stats.budget_exceeded
    })
}
fn cached_formula(body: &str) -> Result<std::rc::Rc<Expr>, String> {
    if let Some(expr) = EVALUATION.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|p| p.parsed.get(body).cloned())
    }) {
        return expr;
    }
    let parsed = parse_formula(body).map(std::rc::Rc::new);
    EVALUATION.with(|slot| {
        if let Some(pass) = slot.borrow_mut().as_mut() {
            pass.stats.parsed_formulas += 1;
            pass.parsed.insert(body.into(), parsed.clone());
        }
    });
    parsed
}
fn budget_error() -> CellValue {
    CellValue::Error("Calculation budget exceeded".into())
}

fn formula_body(formula: &str) -> &str {
    let formula = formula.trim();
    formula.strip_prefix('=').unwrap_or(formula)
}

impl CellValue {
    /// Coerce to f64 for arithmetic.  Text that looks numeric is converted.
    fn as_number(&self) -> Option<f64> {
        match self {
            CellValue::Number(n) => Some(*n),
            CellValue::Boolean(b) => Some(if *b { 1.0 } else { 0.0 }),
            CellValue::Text(s) => s.trim().parse::<f64>().ok(),
            CellValue::Empty => Some(0.0),
            _ => None,
        }
    }

    /// Coerce to a string representation.
    fn as_text(&self) -> String {
        match self {
            CellValue::Number(n) => {
                if *n == (*n as i64 as f64) && n.is_finite() {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            CellValue::Text(s) => s.clone(),
            CellValue::Boolean(b) => {
                if *b {
                    "TRUE".into()
                } else {
                    "FALSE".into()
                }
            }
            CellValue::Empty => String::new(),
            CellValue::Date(d) => d.clone(),
            CellValue::Error(e) => format!("#ERR: {e}"),
        }
    }

    /// Is this value truthy?
    fn is_truthy(&self) -> bool {
        match self {
            CellValue::Boolean(b) => *b,
            CellValue::Number(n) => *n != 0.0,
            CellValue::Text(s) => !s.is_empty(),
            CellValue::Empty => false,
            _ => false,
        }
    }
}

impl Sheet {
    // -----------------------------------------------------------------------
    // Public formula API
    // -----------------------------------------------------------------------

    /// Evaluate a formula string and return the computed [`CellValue`].
    ///
    /// The formula may optionally start with `=`.  Circular references are
    /// detected and result in `CellValue::Error`.
    pub fn evaluate_formula(&self, formula: &str) -> CellValue {
        let _scope = EvaluationScope::enter();
        WorkbookView::new(std::slice::from_ref(self))
            .at(0)
            .evaluate_formula(formula)
    }

    /// Update the cached formula values in this worksheet.
    pub fn recalculate(&mut self) {
        self.recalculate_with_stats();
    }

    pub fn recalculate_with_stats(&mut self) -> CalculationStats {
        recalculate_sheets(std::slice::from_mut(self))
    }

    // -----------------------------------------------------------------------
    // Range helpers
    // -----------------------------------------------------------------------

    /// Iterate a bounded rectangle in row-major order without allocating a coordinate list.
    pub fn expand_range(start: &CellRef, end: &CellRef) -> impl Iterator<Item = CellRef> + use<> {
        let r_min = start.row.min(end.row);
        let r_max = start.row.max(end.row);
        let c_min = start.col.min(end.col);
        let c_max = start.col.max(end.col);
        let count = (u64::from(r_max) - u64::from(r_min) + 1)
            .checked_mul(u64::from(c_max) - u64::from(c_min) + 1);
        let allowed = count.is_some_and(|n| n <= MAX_RANGE_CELLS && charge_calculation(n as usize));
        if !allowed {
            charge_calculation(MAX_CALCULATION_STEPS + 1);
        }
        (r_min..=r_max)
            .take(if allowed {
                (r_max - r_min) as usize + 1
            } else {
                0
            })
            .flat_map(move |row| (c_min..=c_max).map(move |col| CellRef::new(row, col)))
    }

    /// Collect all numeric values in a rectangular range.
    pub fn range_values(&self, start: &CellRef, end: &CellRef) -> Vec<f64> {
        let _scope = EvaluationScope::enter();
        WorkbookView::new(std::slice::from_ref(self))
            .at(0)
            .range_values(start, end)
    }

    // -----------------------------------------------------------------------
    // Auto-fill
    // -----------------------------------------------------------------------

    /// Auto-fill cells from a source range to a target range.
    ///
    /// Detects patterns:
    /// - **Numbers**: linear increment (delta between successive source values).
    /// - **Formulas**: adjusts relative cell references by the fill offset.
    /// - **Other values**: copied as-is (repeating cyclically).
    ///
    /// `fill_end` indicates the last cell of the fill target.  The fill
    /// direction is inferred: if `fill_end.row > source_end.row` we fill
    /// downward; if `fill_end.col > source_end.col` we fill rightward.
    pub fn auto_fill(&mut self, source_start: CellRef, source_end: CellRef, fill_end: CellRef) {
        let sr_min = source_start.row.min(source_end.row);
        let sr_max = source_start.row.max(source_end.row);
        let sc_min = source_start.col.min(source_end.col);
        let sc_max = source_start.col.max(source_end.col);

        let fill_down = fill_end.row > sr_max;
        let fill_right = fill_end.col > sc_max;

        if fill_down {
            let src_rows = sr_max - sr_min + 1;

            // For each column, precompute the numeric delta from the source
            // range (if the column has a consistent linear pattern).
            let mut col_deltas: HashMap<u32, Option<f64>> = HashMap::new();
            for c in sc_min..=sc_max {
                if src_rows >= 2 {
                    // Collect numbers from source rows for this column.
                    let nums: Vec<Option<f64>> = (sr_min..=sr_max)
                        .map(|r| {
                            self.cells.get(&CellRef::new(r, c)).and_then(|cell| {
                                if let CellValue::Number(n) = cell.value {
                                    Some(n)
                                } else {
                                    None
                                }
                            })
                        })
                        .collect();
                    // Check if all are numbers and have consistent delta.
                    if nums.iter().all(|n| n.is_some()) {
                        let ns: Vec<f64> = nums.into_iter().flatten().collect();
                        let delta = ns[1] - ns[0];
                        let consistent = ns.windows(2).all(|w| (w[1] - w[0] - delta).abs() < 1e-10);
                        if consistent {
                            col_deltas.insert(c, Some(delta));
                        } else {
                            col_deltas.insert(c, None);
                        }
                    } else {
                        col_deltas.insert(c, None);
                    }
                }
            }

            for r in (sr_max + 1)..=fill_end.row {
                let steps = r - sr_min; // how many rows from the start of source
                let src_row = sr_min + ((r - sr_min) % src_rows);
                // For pattern detection, the "cycle" is which full repetition
                // beyond the source we are in.
                for c in sc_min..=sc_max {
                    let src_cr = CellRef::new(src_row, c);
                    if let Some(src_cell) = self.cells.get(&src_cr).cloned() {
                        let mut new_cell = src_cell.clone();
                        if let Some(ref f) = src_cell.formula {
                            let row_delta = r as i64 - src_row as i64;
                            new_cell.formula = Some(adjust_formula_refs(f, row_delta, 0));
                        } else if matches!(src_cell.value, CellValue::Number(_))
                            && let Some(Some(delta)) = col_deltas.get(&c)
                        {
                            // Linear pattern: value at source_start + delta * steps
                            let base = self
                                .cells
                                .get(&CellRef::new(sr_min, c))
                                .and_then(|cell| {
                                    if let CellValue::Number(n) = cell.value {
                                        Some(n)
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0.0);
                            new_cell.value = CellValue::Number(base + *delta * steps as f64);
                        }
                        self.cells.insert(CellRef::new(r, c), new_cell);
                    }
                }
            }
        } else if fill_right {
            let src_cols = sc_max - sc_min + 1;

            // Precompute deltas per row.
            let mut row_deltas: HashMap<u32, Option<f64>> = HashMap::new();
            for r in sr_min..=sr_max {
                if src_cols >= 2 {
                    let nums: Vec<Option<f64>> = (sc_min..=sc_max)
                        .map(|c| {
                            self.cells.get(&CellRef::new(r, c)).and_then(|cell| {
                                if let CellValue::Number(n) = cell.value {
                                    Some(n)
                                } else {
                                    None
                                }
                            })
                        })
                        .collect();
                    if nums.iter().all(|n| n.is_some()) {
                        let ns: Vec<f64> = nums.into_iter().flatten().collect();
                        let delta = ns[1] - ns[0];
                        let consistent = ns.windows(2).all(|w| (w[1] - w[0] - delta).abs() < 1e-10);
                        if consistent {
                            row_deltas.insert(r, Some(delta));
                        } else {
                            row_deltas.insert(r, None);
                        }
                    } else {
                        row_deltas.insert(r, None);
                    }
                }
            }

            for c in (sc_max + 1)..=fill_end.col {
                let steps = c - sc_min;
                let src_col = sc_min + ((c - sc_min) % src_cols);
                for r in sr_min..=sr_max {
                    let src_cr = CellRef::new(r, src_col);
                    if let Some(src_cell) = self.cells.get(&src_cr).cloned() {
                        let mut new_cell = src_cell.clone();
                        if let Some(ref f) = src_cell.formula {
                            let col_delta = c as i64 - src_col as i64;
                            new_cell.formula = Some(adjust_formula_refs(f, 0, col_delta));
                        } else if matches!(src_cell.value, CellValue::Number(_))
                            && let Some(Some(delta)) = row_deltas.get(&r)
                        {
                            let base = self
                                .cells
                                .get(&CellRef::new(r, sc_min))
                                .and_then(|cell| {
                                    if let CellValue::Number(n) = cell.value {
                                        Some(n)
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0.0);
                            new_cell.value = CellValue::Number(base + *delta * steps as f64);
                        }
                        self.cells.insert(CellRef::new(r, c), new_cell);
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Selection & row/col operations
    // -----------------------------------------------------------------------

    /// Sort rows in the given range by the specified column index (0-based).
    pub fn sort_range(
        &mut self,
        range_start: &CellRef,
        range_end: &CellRef,
        sort_col: u32,
        ascending: bool,
    ) {
        let r_min = range_start.row.min(range_end.row);
        let r_max = range_start.row.max(range_end.row);
        let c_min = range_start.col.min(range_end.col);
        let c_max = range_start.col.max(range_end.col);

        // Extract rows as vectors of Option<Cell>.
        let mut rows: Vec<Vec<Option<Cell>>> = Vec::new();
        for r in r_min..=r_max {
            let mut row = Vec::new();
            for c in c_min..=c_max {
                row.push(self.cells.remove(&CellRef::new(r, c)));
            }
            rows.push(row);
        }

        let sort_idx = if sort_col >= c_min && sort_col <= c_max {
            (sort_col - c_min) as usize
        } else {
            0
        };

        rows.sort_by(|a, b| {
            let va = a
                .get(sort_idx)
                .and_then(|c| c.as_ref())
                .map(|c| &c.value)
                .unwrap_or(&CellValue::Empty);
            let vb = b
                .get(sort_idx)
                .and_then(|c| c.as_ref())
                .map(|c| &c.value)
                .unwrap_or(&CellValue::Empty);
            let cmp = compare_cell_values(va, vb);
            if ascending { cmp } else { cmp.reverse() }
        });

        // Write rows back.
        for (ri, row) in rows.into_iter().enumerate() {
            let r = r_min + ri as u32;
            for (ci, cell_opt) in row.into_iter().enumerate() {
                let c = c_min + ci as u32;
                if let Some(cell) = cell_opt {
                    self.cells.insert(CellRef::new(r, c), cell);
                }
            }
        }
    }

    /// Copy cells from source rectangle to destination, adjusting relative
    /// references in formulas by the delta.
    pub fn copy_cells(&mut self, src_start: &CellRef, src_end: &CellRef, dest_start: &CellRef) {
        let sr_min = src_start.row.min(src_end.row);
        let sr_max = src_start.row.max(src_end.row);
        let sc_min = src_start.col.min(src_end.col);
        let sc_max = src_start.col.max(src_end.col);
        let row_delta = dest_start.row as i64 - sr_min as i64;
        let col_delta = dest_start.col as i64 - sc_min as i64;

        // Collect source cells first to avoid borrow conflicts.
        let mut copies: Vec<(CellRef, Cell)> = Vec::new();
        for r in sr_min..=sr_max {
            for c in sc_min..=sc_max {
                let src_cr = CellRef::new(r, c);
                if let Some(cell) = self.cells.get(&src_cr) {
                    let dest_r = (r as i64 + row_delta) as u32;
                    let dest_c = (c as i64 + col_delta) as u32;
                    let mut new_cell = cell.clone();
                    if let Some(ref f) = cell.formula {
                        new_cell.formula = Some(adjust_formula_refs(f, row_delta, col_delta));
                    }
                    copies.push((CellRef::new(dest_r, dest_c), new_cell));
                }
            }
        }
        for (cr, cell) in copies {
            self.cells.insert(cr, cell);
        }
    }
}

impl FormulaEvaluator<'_> {
    fn evaluate_formula(&self, formula: &str) -> CellValue {
        let body = formula_body(formula);

        if body.is_empty() {
            return CellValue::Empty;
        }

        let value = match cached_formula(body) {
            Ok(expr) => self.eval_expr(&expr),
            Err(e) => CellValue::Error(e),
        };
        if EVALUATION.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|p| p.stats.budget_exceeded)
        }) {
            budget_error()
        } else {
            value
        }
    }

    fn range_values(&self, start: &CellRef, end: &CellRef) -> Vec<f64> {
        Sheet::expand_range(start, end)
            .filter_map(|point| match self.resolve_cell(&point) {
                CellValue::Number(n) => Some(n),
                _ => None,
            })
            .collect()
    }

    /// Evaluate an AST [`Expr`] using this sheet's cell data.
    fn eval_expr(&self, expr: &Expr) -> CellValue {
        if !charge_calculation(1) {
            return budget_error();
        }
        let allowed = EVALUATION.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(pass) = slot.as_mut() else {
                return true;
            };
            if pass.depth >= MAX_EVALUATION_DEPTH {
                pass.stats.budget_exceeded = true;
                false
            } else {
                pass.depth += 1;
                true
            }
        });
        if !allowed {
            return budget_error();
        }
        let value = self.eval_expr_inner(expr);
        let value = match value {
            CellValue::Number(number) if !number.is_finite() => CellValue::Error("#NUM!".into()),
            CellValue::Text(ref text) if text.len() > 1024 * 1024 => {
                EVALUATION.with(|slot| {
                    if let Some(pass) = slot.borrow_mut().as_mut() {
                        pass.stats.budget_exceeded = true;
                    }
                });
                budget_error()
            }
            value => value,
        };
        EVALUATION.with(|slot| {
            if let Some(pass) = slot.borrow_mut().as_mut() {
                pass.depth = pass.depth.saturating_sub(1);
            }
        });
        value
    }

    fn eval_expr_inner(&self, expr: &Expr) -> CellValue {
        match expr {
            Expr::RefError => CellValue::Error("#REF!".into()),
            Expr::Number(n) => CellValue::Number(*n),
            Expr::StringLit(s) => CellValue::Text(s.clone()),
            Expr::Bool(b) => CellValue::Boolean(*b),
            Expr::Name(..) | Expr::Range(..) | Expr::Spill(_) if self.position.is_some() => {
                self.array_reference(expr, self.position.unwrap())
            }
            Expr::Name(_, _) | Expr::Spill(_) => match self.range_argument(expr, "name") {
                Ok((sheet, start, end)) if start == end => sheet.resolve_cell(&start),
                Ok(_) => CellValue::Error("#VALUE!".into()),
                Err(error) => error,
            },
            Expr::CellRef(reference) => match self.on_sheet(reference.sheet.as_deref()) {
                Ok(sheet) => sheet.resolve_cell(&reference.cell),
                Err(error) => error,
            },
            Expr::Range(_, _) => CellValue::Error("Range used outside of function".into()),
            Expr::UnaryMinus(inner) => {
                let val = self.eval_expr(inner);
                if matches!(val, CellValue::Error(_)) {
                    return val;
                }
                match val.as_number() {
                    Some(n) => CellValue::Number(-n),
                    None => CellValue::Error("Cannot negate non-number".into()),
                }
            }
            Expr::BinaryOp(lhs, op, rhs) => self.eval_binop(lhs, *op, rhs),
            Expr::FunctionCall(function, args) => self.eval_function(*function, args),
        }
    }

    /// Resolve a cell reference, evaluating its formula if needed.
    /// Detects circular references.
    fn resolve_cell_direct(&self, cr: &CellRef) -> CellValue {
        let key = (self.index, cr.row, cr.col);
        if let Some(value) = EVALUATION.with(|slot| {
            slot.borrow()
                .as_ref()
                .and_then(|p| p.values.get(&key).cloned())
        }) {
            return value;
        }
        let circular = EVALUATION.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|p| p.visiting.contains(&key))
        });
        if circular {
            return CellValue::Error("Circular reference".into());
        }
        EVALUATION.with(|slot| {
            if let Some(pass) = slot.borrow_mut().as_mut() {
                pass.visiting.insert(key);
                pass.stats.evaluated_cells += 1;
            }
        });
        let mut result = match self.view.sheets[self.index].cells.get(cr) {
            None => CellValue::Empty,
            Some(cell)
                if matches!(
                    cell.array,
                    Some(ArrayFormula::Spill | ArrayFormula::Dynamic { .. })
                ) =>
            {
                cell.value.clone()
            }
            Some(Cell {
                array: Some(array), ..
            }) => self.array_cell(cr, *array),
            Some(cell) => match &cell.formula {
                Some(formula) => self.view.at(self.index).evaluate_formula(formula),
                None => cell.value.clone(),
            },
        };
        EVALUATION.with(|slot| {
            if let Some(pass) = slot.borrow_mut().as_mut() {
                pass.visiting.remove(&key);
                let bytes = match &result {
                    CellValue::Text(text) | CellValue::Date(text) | CellValue::Error(text) => {
                        text.len()
                    }
                    _ => 0,
                };
                pass.memo_bytes = pass.memo_bytes.saturating_add(bytes);
                if pass.memo_bytes > 64 * 1024 * 1024 {
                    pass.stats.budget_exceeded = true;
                    result = budget_error();
                }
                pass.values.insert(key, result.clone());
            }
        });
        result
    }

    /// Evaluate a binary operation.
    fn eval_binop(&self, lhs: &Expr, op: BinOp, rhs: &Expr) -> CellValue {
        let l = self.eval_expr(lhs);
        if matches!(l, CellValue::Error(_)) {
            return l;
        }
        let r = self.eval_expr(rhs);
        if matches!(r, CellValue::Error(_)) {
            return r;
        }
        if matches!(op, BinOp::Concat) {
            return CellValue::Text(format!("{}{}", l.as_text(), r.as_text()));
        }

        // Comparison operators work on numbers or strings
        match op {
            BinOp::Eq => return CellValue::Boolean(cell_values_equal(&l, &r)),
            BinOp::Neq => return CellValue::Boolean(!cell_values_equal(&l, &r)),
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                let ord = compare_cell_values(&l, &r);
                let result = match op {
                    BinOp::Lt => ord == std::cmp::Ordering::Less,
                    BinOp::Gt => ord == std::cmp::Ordering::Greater,
                    BinOp::Le => ord != std::cmp::Ordering::Greater,
                    BinOp::Ge => ord != std::cmp::Ordering::Less,
                    _ => unreachable!(),
                };
                return CellValue::Boolean(result);
            }
            _ => {}
        }

        // Arithmetic operators need numeric operands
        let ln = match l.as_number() {
            Some(n) => n,
            None => {
                return CellValue::Error(format!("Left operand is not a number: {}", l.as_text()));
            }
        };
        let rn = match r.as_number() {
            Some(n) => n,
            None => {
                return CellValue::Error(format!("Right operand is not a number: {}", r.as_text()));
            }
        };

        match op {
            BinOp::Add => CellValue::Number(ln + rn),
            BinOp::Sub => CellValue::Number(ln - rn),
            BinOp::Mul => CellValue::Number(ln * rn),
            BinOp::Div => {
                if rn == 0.0 {
                    CellValue::Error("#DIV/0!".into())
                } else {
                    CellValue::Number(ln / rn)
                }
            }
            BinOp::Pow => CellValue::Number(ln.powf(rn)),
            _ => unreachable!(),
        }
    }

    // -----------------------------------------------------------------------
    // Built-in functions
    // -----------------------------------------------------------------------

    fn eval_function(&self, function: Builtin, args: &[Expr]) -> CellValue {
        use Builtin::*;
        if matches!(function, CountIf | SumIf | VLookup)
            && args.iter().any(|arg| matches!(arg, Expr::RefError))
        {
            return CellValue::Error("#REF!".into());
        }
        match function {
            Sum | Average | Min | Max | Count | CountA => self.aggregate(function, args),
            Sequence => self.sequence_element(args),
            If => self.fn_if(args),
            IfError => self.fn_iferror(args),
            Abs => self.eval_scalars(args, Self::fn_abs),
            Round => self.eval_scalars(args, Self::fn_round),
            Concatenate => self.fn_concatenate(args),
            Len => self.eval_scalars(args, Self::fn_len),
            Left => self.eval_scalars(args, Self::fn_left),
            Right => self.eval_scalars(args, Self::fn_right),
            Mid => self.eval_scalars(args, Self::fn_mid),
            Upper => self.eval_scalars(args, Self::fn_upper),
            Lower => self.eval_scalars(args, Self::fn_lower),
            Trim => self.eval_scalars(args, Self::fn_trim),
            Now => CellValue::Number(self.view.now_serial()),
            Today => CellValue::Number(self.view.now_serial().floor()),
            VLookup => self.fn_vlookup(args),
            CountIf => self.fn_countif(args),
            SumIf => self.fn_sumif(args),
            Unknown => CellValue::Error("#NAME?".into()),
            InvalidArity => CellValue::Error("#VALUE!".into()),
        }
    }

    fn fn_iferror(&self, args: &[Expr]) -> CellValue {
        match self.eval_expr(&args[0]) {
            CellValue::Error(_) => self.eval_expr(&args[1]),
            value => value,
        }
    }

    fn eval_scalars(&self, args: &[Expr], apply: fn(&[CellValue]) -> CellValue) -> CellValue {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            let value = self.eval_expr(arg);
            if matches!(value, CellValue::Error(_)) {
                return value;
            }
            values.push(value);
        }
        apply(&values)
    }

    /// References keep their stored types. Only explicit scalar arguments
    /// coerce logical values and numeric text. Do not materialize range values.
    fn aggregate(&self, function: Builtin, args: &[Expr]) -> CellValue {
        use Builtin::*;
        let mut count = 0usize;
        let mut result = 0.0_f64;
        let mut push = |value: CellValue, reference: bool| -> Result<(), CellValue> {
            if function == CountA {
                count += usize::from(!matches!(value, CellValue::Empty));
                return Ok(());
            }
            let number = match value {
                CellValue::Number(n) => n,
                CellValue::Error(_) if function != Count => return Err(value),
                CellValue::Empty => return Ok(()),
                _ if reference => return Ok(()),
                _ => match value.as_number() {
                    Some(n) => n,
                    None if function == Count => return Ok(()),
                    None => return Err(CellValue::Error("#VALUE!".into())),
                },
            };
            result = match function {
                Min | Max if count == 0 => number,
                Min => result.min(number),
                Max => result.max(number),
                Count => result,
                _ => result + number,
            };
            count += 1;
            Ok(())
        };
        for arg in args {
            if let Expr::FunctionCall(Builtin::Sequence, params) = arg {
                let seq = match self.sequence(params) {
                    Ok(seq) => seq,
                    Err(e) => return e,
                };
                if !charge_calculation(seq.count()) {
                    return budget_error();
                }
                for index in 0..seq.count() {
                    if let Err(error) = push(seq.element(index), true) {
                        return error;
                    }
                }
            } else if let Expr::Name(owner, name) = arg {
                let range = match self.named(owner.as_deref(), name) {
                    Ok(range) => range,
                    Err(error) => return error,
                };
                let areas = match self.name_areas(range) {
                    Ok(areas) => areas,
                    Err(error) => return error,
                };
                for area in areas {
                    let sheet = match self.on_id(area.sheet_id) {
                        Ok(s) => s,
                        Err(error) => return error,
                    };
                    for point in Sheet::expand_range(&area.range.start, &area.range.end) {
                        if let Err(error) = push(sheet.resolve_cell(&point), true) {
                            return error;
                        }
                    }
                }
            } else if matches!(arg, Expr::Range(..) | Expr::Spill(_)) {
                let (sheet, start, end) = match self.range_argument(arg, "aggregate") {
                    Ok(range) => range,
                    Err(error) => return error,
                };
                for point in Sheet::expand_range(&start, &end) {
                    if let Err(error) = push(sheet.resolve_cell(&point), true) {
                        return error;
                    }
                }
            } else if self.position.is_some() {
                let mut last = CellRef::new(0, 0);
                self.array_extent(arg, &mut last);
                for point in Sheet::expand_range(&CellRef::new(0, 0), &last) {
                    let element = Self {
                        position: Some((point.row, point.col)),
                        ..*self
                    };
                    if let Err(error) = push(
                        element.eval_expr(arg),
                        matches!(arg, Expr::CellRef(_)) || last.row > 0 || last.col > 0,
                    ) {
                        return error;
                    }
                }
            } else if let Err(error) = push(self.eval_expr(arg), matches!(arg, Expr::CellRef(_))) {
                return error;
            }
        }
        match function {
            Count | CountA => CellValue::Number(count as f64),
            Average if count == 0 => CellValue::Error("#DIV/0!".into()),
            Average => CellValue::Number(result / count as f64),
            _ => CellValue::Number(result),
        }
    }

    fn fn_if(&self, args: &[Expr]) -> CellValue {
        let cond = self.eval_expr(&args[0]);
        if matches!(cond, CellValue::Error(_)) {
            return cond;
        }
        if cond.is_truthy() {
            self.eval_expr(&args[1])
        } else if args.len() >= 3 {
            self.eval_expr(&args[2])
        } else {
            CellValue::Boolean(false)
        }
    }

    fn fn_abs(args: &[CellValue]) -> CellValue {
        match args[0].as_number() {
            Some(n) => CellValue::Number(n.abs()),
            None => CellValue::Error("#VALUE!".into()),
        }
    }

    fn fn_round(args: &[CellValue]) -> CellValue {
        let n = match args[0].as_number() {
            Some(v) => v,
            None => return CellValue::Error("#VALUE!".into()),
        };
        let Some(digits) = args[1].as_number() else {
            return CellValue::Error("#VALUE!".into());
        };
        let digits = digits as i32;
        if digits > 308 {
            return CellValue::Number(n);
        }
        if digits < -308 {
            return CellValue::Number(0.0);
        }
        let factor = 10f64.powi(digits);
        let scaled = n * factor;
        CellValue::Number(if scaled.is_finite() {
            scaled.round() / factor
        } else {
            n
        })
    }

    fn fn_concatenate(&self, args: &[Expr]) -> CellValue {
        let mut result = String::new();
        for arg in args {
            let v = self.eval_expr(arg);
            if matches!(v, CellValue::Error(_)) {
                return v;
            }
            if result.len() > 1024 * 1024 {
                charge_calculation(MAX_CALCULATION_STEPS + 1);
                return budget_error();
            }
            result.push_str(&v.as_text());
        }
        CellValue::Text(result)
    }

    fn fn_len(args: &[CellValue]) -> CellValue {
        let s = args[0].as_text();
        // Excel LEN counts characters, not UTF-8 bytes.
        CellValue::Number(s.chars().count() as f64)
    }

    fn fn_left(args: &[CellValue]) -> CellValue {
        let s = args[0].as_text();
        let n = if args.len() == 2 {
            match args[1].as_number() {
                Some(v) if v >= 0.0 => v as usize,
                _ => return CellValue::Error("#VALUE!".into()),
            }
        } else {
            1
        };
        let result: String = s.chars().take(n).collect();
        CellValue::Text(result)
    }

    fn fn_right(args: &[CellValue]) -> CellValue {
        let s = args[0].as_text();
        let n = if args.len() == 2 {
            match args[1].as_number() {
                Some(v) if v >= 0.0 => v as usize,
                _ => return CellValue::Error("#VALUE!".into()),
            }
        } else {
            1
        };
        let char_count = s.chars().count();
        let skip = char_count.saturating_sub(n);
        let result: String = s.chars().skip(skip).collect();
        CellValue::Text(result)
    }

    fn fn_mid(args: &[CellValue]) -> CellValue {
        let s = args[0].as_text();
        let (Some(start), Some(n)) = (args[1].as_number(), args[2].as_number()) else {
            return CellValue::Error("#VALUE!".into());
        };
        if start < 1.0 || n < 0.0 {
            return CellValue::Error("#VALUE!".into());
        }
        let (start, n) = (start as usize - 1, n as usize);
        let result: String = s.chars().skip(start).take(n).collect();
        CellValue::Text(result)
    }

    fn fn_upper(args: &[CellValue]) -> CellValue {
        CellValue::Text(args[0].as_text().to_uppercase())
    }

    fn fn_lower(args: &[CellValue]) -> CellValue {
        CellValue::Text(args[0].as_text().to_lowercase())
    }

    fn fn_trim(args: &[CellValue]) -> CellValue {
        // Excel TRIM removes leading/trailing spaces and collapses internal
        // runs of spaces to a single space.
        let s = args[0].as_text();
        let trimmed: String = s
            .split(' ')
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        CellValue::Text(trimmed)
    }

    fn fn_countif(&self, args: &[Expr]) -> CellValue {
        // COUNTIF(range, criteria)
        let (sheet, start, end) = match self.range_argument(&args[0], "COUNTIF 1st") {
            Ok(range) => range,
            Err(error) => return error,
        };
        let criteria = self.eval_expr(&args[1]);
        if matches!(criteria, CellValue::Error(_)) {
            return criteria;
        }
        let count = Sheet::expand_range(&start, &end)
            .filter(|point| match_criteria(&sheet.resolve_cell(point), &criteria))
            .count();
        CellValue::Number(count as f64)
    }

    fn fn_sumif(&self, args: &[Expr]) -> CellValue {
        // SUMIF(range, criteria, [sum_range])
        let (criteria_sheet, start, end) = match self.range_argument(&args[0], "SUMIF 1st") {
            Ok(range) => range,
            Err(error) => return error,
        };
        let criteria = self.eval_expr(&args[1]);
        if matches!(criteria, CellValue::Error(_)) {
            return criteria;
        }

        let (sum_sheet, sum_start, sum_end) = if let Some(arg) = args.get(2) {
            match self.range_argument(arg, "SUMIF 3rd") {
                Ok(range) => range,
                Err(error) => return error,
            }
        } else {
            (criteria_sheet, start.clone(), end.clone())
        };

        let top = start.row.min(end.row);
        let left = start.col.min(end.col);
        // SUMIF uses the criteria rectangle's shape, starting at the
        // top-left cell of sum_range (which can be a single cell).
        let sum_top = sum_start.row.min(sum_end.row);
        let sum_left = sum_start.col.min(sum_end.col);
        let mut total = 0.0;
        for cr in Sheet::expand_range(&start, &end) {
            let val = criteria_sheet.resolve_cell(&cr);
            if match_criteria(&val, &criteria) {
                let sum_row = sum_top.checked_add(cr.row - top);
                let sum_col = sum_left.checked_add(cr.col - left);
                let (Some(row), Some(col)) = (sum_row, sum_col) else {
                    return CellValue::Error("#REF!".into());
                };
                let sum = sum_sheet.resolve_cell(&CellRef::new(row, col));
                if matches!(sum, CellValue::Error(_)) {
                    return sum;
                }
                if let CellValue::Number(n) = sum {
                    total += n;
                }
            }
        }
        CellValue::Number(total)
    }
}

// ===========================================================================
// Helper functions
// ===========================================================================

/// Simple equality check between two CellValues.
fn cell_values_equal(a: &CellValue, b: &CellValue) -> bool {
    match (a, b) {
        (CellValue::Number(x), CellValue::Number(y)) => (x - y).abs() < f64::EPSILON,
        (CellValue::Text(x), CellValue::Text(y)) => x.eq_ignore_ascii_case(y),
        (CellValue::Boolean(x), CellValue::Boolean(y)) => x == y,
        (CellValue::Empty, CellValue::Empty) => true,
        // Cross-type: number vs text that looks like number
        (CellValue::Number(n), CellValue::Text(s)) | (CellValue::Text(s), CellValue::Number(n)) => {
            s.trim()
                .parse::<f64>()
                .is_ok_and(|sn| (sn - n).abs() < f64::EPSILON)
        }
        _ => false,
    }
}

/// Compare two CellValues for sorting purposes.
fn compare_cell_values(a: &CellValue, b: &CellValue) -> std::cmp::Ordering {
    // Empty < Number < Text < Boolean < Error
    fn type_rank(v: &CellValue) -> u8 {
        match v {
            CellValue::Empty => 0,
            CellValue::Number(_) => 1,
            CellValue::Date(_) => 2,
            CellValue::Text(_) => 3,
            CellValue::Boolean(_) => 4,
            CellValue::Error(_) => 5,
        }
    }
    let ra = type_rank(a);
    let rb = type_rank(b);
    if ra != rb {
        return ra.cmp(&rb);
    }
    match (a, b) {
        (CellValue::Number(x), CellValue::Number(y)) => {
            x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal)
        }
        (CellValue::Text(x), CellValue::Text(y)) => x.cmp(y),
        (CellValue::Boolean(x), CellValue::Boolean(y)) => x.cmp(y),
        _ => std::cmp::Ordering::Equal,
    }
}

/// Match a cell value against a criteria value.
///
/// Criteria can be:
/// - A plain value (exact match)
/// - A string starting with an operator like `">5"`, `"<>hello"`
fn match_criteria(value: &CellValue, criteria: &CellValue) -> bool {
    if let CellValue::Text(s) = criteria {
        if matches!(s.as_str(), "" | "=" | "<>") {
            let blank = matches!(value, CellValue::Empty)
                || matches!(value, CellValue::Text(t) if t.is_empty());
            return blank != (s == "<>");
        }
        let s = s.trim();
        // Check for operator prefix
        if let Some(rest) = s.strip_prefix(">=") {
            if let (Some(vn), Ok(cn)) = (value.as_number(), rest.trim().parse::<f64>()) {
                return vn >= cn;
            }
        } else if let Some(rest) = s.strip_prefix("<=") {
            if let (Some(vn), Ok(cn)) = (value.as_number(), rest.trim().parse::<f64>()) {
                return vn <= cn;
            }
        } else if let Some(rest) = s.strip_prefix("<>") {
            let crit_val = CellValue::Text(rest.trim().to_string());
            return !cell_values_equal(value, &crit_val);
        } else if let Some(rest) = s.strip_prefix('>') {
            if let (Some(vn), Ok(cn)) = (value.as_number(), rest.trim().parse::<f64>()) {
                return vn > cn;
            }
        } else if let Some(rest) = s.strip_prefix('<') {
            if let (Some(vn), Ok(cn)) = (value.as_number(), rest.trim().parse::<f64>()) {
                return vn < cn;
            }
        } else if let Some(rest) = s.strip_prefix('=') {
            let crit_val = if let Ok(n) = rest.trim().parse::<f64>() {
                CellValue::Number(n)
            } else {
                CellValue::Text(rest.trim().to_string())
            };
            return cell_values_equal(value, &crit_val);
        }
    }
    // Default: exact match
    cell_values_equal(value, criteria)
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: create a sheet and set some cells for testing.
    fn make_test_sheet() -> Sheet {
        let mut sheet = Sheet::new("Test".into());
        // A1=1, A2=2, A3=3
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        sheet.set_cell(2, 0, CellValue::Number(3.0));
        // B1=10, B2=20, B3=30
        sheet.set_cell(0, 1, CellValue::Number(10.0));
        sheet.set_cell(1, 1, CellValue::Number(20.0));
        sheet.set_cell(2, 1, CellValue::Number(30.0));
        // C1="hello"
        sheet.set_cell(0, 2, CellValue::Text("hello".into()));
        sheet
    }

    // -----------------------------------------------------------------------
    // Cell reference parsing
    // -----------------------------------------------------------------------

    #[test]
    fn test_cell_ref_a1() {
        let cr = CellRef::from_a1("A1").unwrap();
        assert_eq!(cr.row, 0);
        assert_eq!(cr.col, 0);

        let cr2 = CellRef::from_a1("B3").unwrap();
        assert_eq!(cr2.row, 2);
        assert_eq!(cr2.col, 1);

        let cr3 = CellRef::from_a1("AA12").unwrap();
        assert_eq!(cr3.row, 11);
        assert_eq!(cr3.col, 26);
    }

    #[test]
    fn test_cell_ref_roundtrip() {
        for (r, c) in [(0, 0), (0, 25), (0, 26), (5, 100)] {
            let cr = CellRef::new(r, c);
            let a1 = cr.to_a1();
            let cr2 = CellRef::from_a1(&a1).unwrap();
            assert_eq!(cr.row, cr2.row, "row mismatch for {a1}");
            assert_eq!(cr.col, cr2.col, "col mismatch for {a1}");
        }
    }

    // -----------------------------------------------------------------------
    // Tokeniser
    // -----------------------------------------------------------------------

    #[test]
    fn test_tokenize_basic() {
        let tokens = tokenize("1+2*3").unwrap();
        assert_eq!(tokens.len(), 5);
        assert!(matches!(tokens[0], Token::Number(n) if (n - 1.0).abs() < f64::EPSILON));
        assert_eq!(tokens[1], Token::Plus);
    }

    #[test]
    fn test_tokenize_cell_refs() {
        let tokens = tokenize("A1+B2").unwrap();
        assert!(matches!(&tokens[0], Token::CellReference(s) if s == &CellRef::new(0,0)));
        assert!(matches!(&tokens[2], Token::CellReference(s) if s == &CellRef::new(1,1)));
    }

    #[test]
    fn test_tokenize_function() {
        let tokens = tokenize("SUM(A1:B3)").unwrap();
        assert!(matches!(&tokens[0], Token::Ident(s) if s == "SUM"));
        assert_eq!(tokens[1], Token::LParen);
    }

    #[test]
    fn test_tokenize_comparison() {
        let tokens = tokenize("A1<>B1").unwrap();
        assert!(matches!(&tokens[0], Token::CellReference(_)));
        assert_eq!(tokens[1], Token::Neq);
    }

    #[test]
    fn test_tokenize_string_literal() {
        let tokens = tokenize("\"hello world\"").unwrap();
        assert!(matches!(&tokens[0], Token::StringLit(s) if s == "hello world"));
    }

    // -----------------------------------------------------------------------
    // Formula evaluation – arithmetic
    // -----------------------------------------------------------------------

    #[test]
    fn test_simple_arithmetic() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=1+2") {
            CellValue::Number(n) => assert!((n - 3.0).abs() < f64::EPSILON),
            other => panic!("Expected Number, got {other:?}"),
        }
    }

    #[test]
    fn test_operator_precedence() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=2+3*4") {
            CellValue::Number(n) => assert!((n - 14.0).abs() < f64::EPSILON),
            other => panic!("Expected 14, got {other:?}"),
        }
    }

    #[test]
    fn test_parentheses() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=(2+3)*4") {
            CellValue::Number(n) => assert!((n - 20.0).abs() < f64::EPSILON),
            other => panic!("Expected 20, got {other:?}"),
        }
    }

    #[test]
    fn test_power() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=2^10") {
            CellValue::Number(n) => assert!((n - 1024.0).abs() < f64::EPSILON),
            other => panic!("Expected 1024, got {other:?}"),
        }
    }

    #[test]
    fn test_unary_minus() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=-5+3") {
            CellValue::Number(n) => assert!((n - (-2.0)).abs() < f64::EPSILON),
            other => panic!("Expected -2, got {other:?}"),
        }
    }

    #[test]
    fn test_division_by_zero() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=1/0") {
            CellValue::Error(e) => assert!(e.contains("DIV/0")),
            other => panic!("Expected error, got {other:?}"),
        }
    }

    #[test]
    fn test_formula_error_aggregates_propagate_scalar_reference_and_range_errors() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_formula(0, 0, "=1/0".into());
        sheet.set_cell(1, 0, CellValue::Number(1.0));
        sheet.set_cell(0, 1, CellValue::Error("#REF!".into()));
        for function in ["SUM", "AVERAGE", "MIN", "MAX"] {
            for (argument, expected) in [
                ("1/0", "#DIV/0!"),
                ("A1", "#DIV/0!"),
                ("A1:A2", "#DIV/0!"),
                ("B1", "#REF!"),
            ] {
                let formula = format!("={function}({argument})");
                let value = sheet.evaluate_formula(&formula);
                assert!(
                    matches!(&value, CellValue::Error(error) if error == expected),
                    "{formula}: {value:?}"
                );
            }
        }
    }

    #[test]
    fn test_formula_error_aggregates_keep_nonerror_and_count_semantics() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(2.0));
        sheet.set_cell(1, 0, CellValue::Text("ignored".into()));
        sheet.set_cell(2, 0, CellValue::Empty);
        sheet.set_cell(3, 0, CellValue::Number(4.0));
        for (function, expected) in [("SUM", 6.0), ("AVERAGE", 3.0), ("MIN", 2.0), ("MAX", 4.0)] {
            let formula = format!("={function}(A1:A4)");
            let value = sheet.evaluate_formula(&formula);
            assert!(
                matches!(value, CellValue::Number(n) if n == expected),
                "{formula}: {value:?}"
            );
        }
        sheet.set_cell(1, 0, CellValue::Error("#N/A".into()));
        assert!(matches!(
            sheet.evaluate_formula("=COUNT(A1:A4)"),
            CellValue::Number(2.0)
        ));
        assert!(matches!(
            sheet.evaluate_formula("=SUM(B1:B2)"),
            CellValue::Number(0.0)
        ));
        assert!(matches!(
            sheet.evaluate_formula("=MIN(B1:B2)"),
            CellValue::Number(0.0)
        ));
        assert!(matches!(
            sheet.evaluate_formula("=MAX(B1:B2)"),
            CellValue::Number(0.0)
        ));
        assert!(
            matches!(sheet.evaluate_formula("=AVERAGE(B1:B2)"), CellValue::Error(error) if error == "#DIV/0!")
        );
    }

    #[test]
    fn test_formula_error_if_propagates_condition_errors() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_formula(0, 0, "=1/0".into());
        sheet.set_cell(1, 0, CellValue::Error("#N/A".into()));
        for (condition, expected) in [("1/0", "#DIV/0!"), ("A1", "#DIV/0!"), ("A2", "#N/A")] {
            let formula = format!("=IF({condition},123,456)");
            let value = sheet.evaluate_formula(&formula);
            assert!(
                matches!(&value, CellValue::Error(error) if error == expected),
                "{formula}: {value:?}"
            );
        }
    }

    #[test]
    fn test_formula_error_if_keeps_unselected_branches_lazy() {
        let sheet = Sheet::new("T".into());
        assert!(matches!(
            sheet.evaluate_formula("=IF(TRUE,42,1/0)"),
            CellValue::Number(42.0)
        ));
        assert!(matches!(
            sheet.evaluate_formula("=IF(FALSE,1/0,42)"),
            CellValue::Number(42.0)
        ));
    }

    // -----------------------------------------------------------------------
    // Concatenation & comparison
    // -----------------------------------------------------------------------

    #[test]
    fn test_concatenation() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=\"hello\" & \" world\"") {
            CellValue::Text(s) => assert_eq!(s, "hello world"),
            other => panic!("Expected text, got {other:?}"),
        }
    }

    #[test]
    fn test_comparison() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=3>2") {
            CellValue::Boolean(b) => assert!(b),
            other => panic!("Expected true, got {other:?}"),
        }
        match sheet.evaluate_formula("=3<2") {
            CellValue::Boolean(b) => assert!(!b),
            other => panic!("Expected false, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Cell references
    // -----------------------------------------------------------------------

    #[test]
    fn test_cell_reference_eval() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=A1+B1") {
            CellValue::Number(n) => assert!((n - 11.0).abs() < f64::EPSILON),
            other => panic!("Expected 11, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // SUM
    // -----------------------------------------------------------------------

    #[test]
    fn test_sum_formula() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=SUM(A1:A3)") {
            CellValue::Number(n) => assert!((n - 6.0).abs() < f64::EPSILON),
            other => panic!("Expected 6, got {other:?}"),
        }
    }

    #[test]
    fn test_sum_multiple_args() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=SUM(A1:A3, B1:B3)") {
            CellValue::Number(n) => assert!((n - 66.0).abs() < f64::EPSILON),
            other => panic!("Expected 66, got {other:?}"),
        }
    }

    #[test]
    fn test_sum_two_dimensional() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=SUM(A1:B3)") {
            CellValue::Number(n) => assert!((n - 66.0).abs() < f64::EPSILON),
            other => panic!("Expected 66, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // AVERAGE
    // -----------------------------------------------------------------------

    #[test]
    fn test_average_formula() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=AVERAGE(A1:A3)") {
            CellValue::Number(n) => assert!((n - 2.0).abs() < f64::EPSILON),
            other => panic!("Expected 2, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // COUNT / COUNTA
    // -----------------------------------------------------------------------

    #[test]
    fn test_count_formula() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=COUNT(A1:B3)") {
            CellValue::Number(n) => assert!((n - 6.0).abs() < f64::EPSILON),
            other => panic!("Expected 6, got {other:?}"),
        }
    }

    #[test]
    fn test_counta_formula() {
        let sheet = make_test_sheet();
        // A1:C1 has 1, 10, "hello" => 3 non-empty
        match sheet.evaluate_formula("=COUNTA(A1:C1)") {
            CellValue::Number(n) => assert!((n - 3.0).abs() < f64::EPSILON),
            other => panic!("Expected 3, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // MIN / MAX
    // -----------------------------------------------------------------------

    #[test]
    fn test_min_formula() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=MIN(A1:B3)") {
            CellValue::Number(n) => assert!((n - 1.0).abs() < f64::EPSILON),
            other => panic!("Expected 1, got {other:?}"),
        }
    }

    #[test]
    fn test_max_formula() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=MAX(A1:B3)") {
            CellValue::Number(n) => assert!((n - 30.0).abs() < f64::EPSILON),
            other => panic!("Expected 30, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // IF
    // -----------------------------------------------------------------------

    #[test]
    fn test_if_formula() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=IF(A1>0, \"yes\", \"no\")") {
            CellValue::Text(s) => assert_eq!(s, "yes"),
            other => panic!("Expected 'yes', got {other:?}"),
        }
        match sheet.evaluate_formula("=IF(A1>100, \"big\", \"small\")") {
            CellValue::Text(s) => assert_eq!(s, "small"),
            other => panic!("Expected 'small', got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Nested formulas
    // -----------------------------------------------------------------------

    #[test]
    fn test_nested_formula() {
        let sheet = make_test_sheet();
        // IF(SUM(A1:A3)>5, MAX(B1:B3), MIN(B1:B3))
        match sheet.evaluate_formula("=IF(SUM(A1:A3)>5, MAX(B1:B3), MIN(B1:B3))") {
            CellValue::Number(n) => assert!((n - 30.0).abs() < f64::EPSILON),
            other => panic!("Expected 30, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // String functions
    // -----------------------------------------------------------------------

    #[test]
    fn test_len() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=LEN(\"hello\")") {
            CellValue::Number(n) => assert!((n - 5.0).abs() < f64::EPSILON),
            other => panic!("Expected 5, got {other:?}"),
        }
    }

    #[test]
    fn test_upper_lower() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=UPPER(\"hello\")") {
            CellValue::Text(s) => assert_eq!(s, "HELLO"),
            other => panic!("Expected HELLO, got {other:?}"),
        }
        match sheet.evaluate_formula("=LOWER(\"HELLO\")") {
            CellValue::Text(s) => assert_eq!(s, "hello"),
            other => panic!("Expected hello, got {other:?}"),
        }
    }

    #[test]
    fn test_left_right_mid() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=LEFT(\"hello\", 3)") {
            CellValue::Text(s) => assert_eq!(s, "hel"),
            other => panic!("Expected 'hel', got {other:?}"),
        }
        match sheet.evaluate_formula("=RIGHT(\"hello\", 2)") {
            CellValue::Text(s) => assert_eq!(s, "lo"),
            other => panic!("Expected 'lo', got {other:?}"),
        }
        match sheet.evaluate_formula("=MID(\"hello\", 2, 3)") {
            CellValue::Text(s) => assert_eq!(s, "ell"),
            other => panic!("Expected 'ell', got {other:?}"),
        }
    }

    #[test]
    fn test_trim() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=TRIM(\"  hello   world  \")") {
            CellValue::Text(s) => assert_eq!(s, "hello world"),
            other => panic!("Expected 'hello world', got {other:?}"),
        }
    }

    #[test]
    fn test_concatenate() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=CONCATENATE(\"a\", \"b\", \"c\")") {
            CellValue::Text(s) => assert_eq!(s, "abc"),
            other => panic!("Expected 'abc', got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // ABS / ROUND
    // -----------------------------------------------------------------------

    #[test]
    fn test_abs() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=ABS(-42)") {
            CellValue::Number(n) => assert!((n - 42.0).abs() < f64::EPSILON),
            other => panic!("Expected 42, got {other:?}"),
        }
    }

    #[test]
    fn test_round() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=ROUND(3.14159, 2)") {
            CellValue::Number(n) => assert!((n - (314.0 / 100.0)).abs() < 1e-9),
            other => panic!("Expected 3.14, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // COUNTIF / SUMIF
    // -----------------------------------------------------------------------

    #[test]
    fn test_formula_error_criteria_functions_propagate_criteria_errors() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        sheet.set_cell(0, 1, CellValue::Number(3.0));
        sheet.set_cell(1, 1, CellValue::Number(4.0));
        sheet.set_cell(0, 2, CellValue::Error("#REF!".into()));
        for (criteria, expected) in [("1/0", "#DIV/0!"), ("C1", "#REF!")] {
            for formula in [
                format!("=COUNTIF(A1:A2,{criteria})"),
                format!("=SUMIF(A1:A2,{criteria},B1:B2)"),
            ] {
                let value = sheet.evaluate_formula(&formula);
                assert!(
                    matches!(&value, CellValue::Error(error) if error == expected),
                    "{formula}: {value:?}"
                );
            }
        }
    }

    #[test]
    fn test_formula_error_sumif_propagates_only_matching_sum_errors() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Text("match".into()));
        sheet.set_cell(1, 0, CellValue::Text("other".into()));
        sheet.set_cell(0, 1, CellValue::Error("#REF!".into()));
        sheet.set_cell(1, 1, CellValue::Number(5.0));
        assert!(matches!(
            sheet.evaluate_formula("=SUMIF(A1:A2,\"other\",B1:B2)"),
            CellValue::Number(5.0)
        ));
        assert!(
            matches!(sheet.evaluate_formula("=SUMIF(A1:A2,\"match\",B1:B2)"), CellValue::Error(error) if error == "#REF!")
        );
        sheet.set_cell(0, 1, CellValue::Number(7.0));
        sheet.set_cell(1, 1, CellValue::Error("#DIV/0!".into()));
        sheet.set_cell(2, 0, CellValue::Text("match".into()));
        sheet.set_cell(2, 1, CellValue::Text("ignored".into()));
        sheet.set_cell(3, 0, CellValue::Text("match".into()));
        sheet.set_cell(3, 1, CellValue::Empty);
        assert!(matches!(
            sheet.evaluate_formula("=SUMIF(A1:A4,\"match\",B1:B4)"),
            CellValue::Number(7.0)
        ));
        assert!(
            matches!(sheet.evaluate_formula("=SUMIF(A1:A4,\"other\",B1:B4)"), CellValue::Error(error) if error == "#DIV/0!")
        );
    }

    #[test]
    fn test_formula_error_vlookup_preserves_search_errors_and_missing_keys() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        sheet.set_cell(0, 1, CellValue::Number(10.0));
        sheet.set_cell(1, 1, CellValue::Number(20.0));
        sheet.set_cell(0, 2, CellValue::Error("#REF!".into()));
        for (search, expected) in [("1/0", "#DIV/0!"), ("C1", "#REF!")] {
            let formula = format!("=VLOOKUP({search},A1:B2,2,FALSE)");
            let value = sheet.evaluate_formula(&formula);
            assert!(
                matches!(&value, CellValue::Error(error) if error == expected),
                "{formula}: {value:?}"
            );
        }
        assert!(matches!(
            sheet.evaluate_formula("=VLOOKUP(2,A1:B2,2,FALSE)"),
            CellValue::Number(20.0)
        ));
        assert!(
            matches!(sheet.evaluate_formula("=VLOOKUP(99,A1:B2,2,FALSE)"), CellValue::Error(error) if error == "#N/A")
        );
    }

    #[test]
    fn test_countif() {
        let sheet = make_test_sheet();
        match sheet.evaluate_formula("=COUNTIF(A1:A3, \">1\")") {
            CellValue::Number(n) => assert!((n - 2.0).abs() < f64::EPSILON),
            other => panic!("Expected 2, got {other:?}"),
        }
    }

    #[test]
    fn test_sumif() {
        let sheet = make_test_sheet();
        // Sum B values where A > 1 => B2 + B3 = 20 + 30 = 50
        match sheet.evaluate_formula("=SUMIF(A1:A3, \">1\", B1:B3)") {
            CellValue::Number(n) => assert!((n - 50.0).abs() < f64::EPSILON),
            other => panic!("Expected 50, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Circular reference detection
    // -----------------------------------------------------------------------

    #[test]
    fn test_circular_reference() {
        let mut sheet = Sheet::new("T".into());
        // A1 depends on B1, B1 depends on A1
        sheet.set_formula(0, 0, "=B1+1".into());
        sheet.set_formula(0, 1, "=A1+1".into());
        // Evaluating A1 should detect the cycle.
        match sheet.evaluate_formula("=A1") {
            CellValue::Error(e) => assert!(
                e.contains("ircular"),
                "Expected circular ref error, got: {e}"
            ),
            other => panic!("Expected error, got {other:?}"),
        }
    }

    #[test]
    fn functional_lazy_if_recalculation_ignores_unselected_cycles() {
        let mut sheet = Sheet::new("Lazy conditions".into());
        sheet.set_formula(0, 0, "=IF(TRUE,42,A1)".into());
        sheet.set_formula(0, 1, "=IF(FALSE,B1,A1+1)".into());
        sheet.set_formula(0, 2, "=IF(TRUE,7,D1)".into());
        sheet.set_formula(0, 3, "=C1+1".into());
        assert!(matches!(
            sheet.evaluate_formula("=A1"),
            CellValue::Number(42.0)
        ));
        sheet.recalculate();
        for (col, expected) in [(0, 42.0), (1, 43.0), (2, 7.0), (3, 8.0)] {
            assert!(
                matches!(sheet.get_cell(0, col).unwrap().value, CellValue::Number(value) if value == expected),
                "column {col}: {:?}",
                sheet.get_cell(0, col).unwrap().value
            );
        }

        sheet.set_formula(1, 0, "=IF(TRUE,A2,0)".into());
        sheet.set_formula(1, 1, "=C2+1".into());
        sheet.set_formula(1, 2, "=B2+1".into());
        sheet.recalculate();
        for col in 0..3 {
            assert!(
                matches!(&sheet.get_cell(1, col).unwrap().value, CellValue::Error(error) if error.contains("ircular")),
                "selected cycles must still fail: column {col}"
            );
        }
        assert!(matches!(
            sheet.get_cell(0, 0).unwrap().value,
            CellValue::Number(42.0)
        ));
    }

    #[test]
    fn functional_sumif_resolves_formula_cells_without_cached_results() {
        let mut sheet = Sheet::new("SUMIF dependencies".into());
        sheet.set_cell(0, 2, CellValue::Number(3.0));
        sheet.set_formula(0, 0, "=C1".into());
        sheet.set_formula(0, 1, "=C1*2".into());
        sheet.set_cell(1, 0, CellValue::Number(99.0));
        sheet.set_formula(1, 1, "=1/0".into());
        assert!(matches!(
            sheet.evaluate_formula("=SUMIF(A1:A2,3,B1:B2)"),
            CellValue::Number(6.0)
        ));
        sheet.set_cell(0, 2, CellValue::Number(4.0));
        assert!(matches!(
            sheet.evaluate_formula("=SUMIF(A1:A2,4,B1:B2)"),
            CellValue::Number(8.0)
        ));
        assert!(
            matches!(sheet.evaluate_formula("=SUMIF(A1:A2,99,B1:B2)"), CellValue::Error(error) if error == "#DIV/0!")
        );
    }

    #[test]
    fn functional_vlookup_resolves_formula_keys_and_results_without_cached_values() {
        let mut sheet = Sheet::new("VLOOKUP dependencies".into());
        sheet.set_cell(0, 2, CellValue::Number(3.0));
        sheet.set_formula(0, 0, "=C1".into());
        sheet.set_formula(0, 1, "=C1*2".into());
        assert!(matches!(
            sheet.evaluate_formula("=VLOOKUP(3,A1:B1,2,FALSE)"),
            CellValue::Number(6.0)
        ));
        sheet.set_cell(0, 2, CellValue::Number(4.0));
        assert!(matches!(
            sheet.evaluate_formula("=VLOOKUP(4,A1:B1,2,FALSE)"),
            CellValue::Number(8.0)
        ));
        sheet.set_formula(0, 1, "=1/0".into());
        assert!(
            matches!(sheet.evaluate_formula("=VLOOKUP(4,A1:B1,2,FALSE)"), CellValue::Error(error) if error == "#DIV/0!")
        );
    }

    // -----------------------------------------------------------------------
    // Recalculate
    // -----------------------------------------------------------------------

    #[test]
    fn test_recalculate() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(5.0));
        sheet.set_cell(1, 0, CellValue::Number(10.0));
        sheet.set_formula(2, 0, "=A1+A2".into());

        sheet.recalculate();

        let cell = sheet.get_cell(2, 0).unwrap();
        match &cell.value {
            CellValue::Number(n) => assert!((n - 15.0).abs() < f64::EPSILON),
            other => panic!("Expected 15, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Range expansion
    // -----------------------------------------------------------------------

    #[test]
    fn test_expand_range() {
        let refs: Vec<_> = Sheet::expand_range(&CellRef::new(0, 0), &CellRef::new(2, 1)).collect();
        assert_eq!(refs.len(), 6); // 3 rows x 2 cols
        assert_eq!(refs[0], CellRef::new(0, 0));
        assert_eq!(refs[5], CellRef::new(2, 1));
    }

    // -----------------------------------------------------------------------
    // Auto-fill
    // -----------------------------------------------------------------------

    #[test]
    fn test_auto_fill_numbers() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        // Fill A1:A2 down to A5
        sheet.auto_fill(CellRef::new(0, 0), CellRef::new(1, 0), CellRef::new(4, 0));
        // A3 should be 3, A4 should be 4, A5 should be 5
        let a3 = sheet.get_cell(2, 0).unwrap();
        match &a3.value {
            CellValue::Number(n) => assert!((n - 3.0).abs() < f64::EPSILON, "Expected 3, got {n}"),
            other => panic!("Expected number, got {other:?}"),
        }
    }

    #[test]
    fn test_auto_fill_formula() {
        let mut sheet = Sheet::new("T".into());
        // A1 has values, B1 has formula =A1*2
        sheet.set_cell(0, 0, CellValue::Number(5.0));
        sheet.set_cell(1, 0, CellValue::Number(10.0));
        sheet.set_formula(0, 1, "=A1*2".into());
        sheet.auto_fill(CellRef::new(0, 1), CellRef::new(0, 1), CellRef::new(1, 1));
        // B2 should have formula =A2*2
        let b2 = sheet.get_cell(1, 1).unwrap();
        assert_eq!(b2.formula.as_deref(), Some("=A2*2"));
    }

    // -----------------------------------------------------------------------
    // Sort
    // -----------------------------------------------------------------------

    #[test]
    fn test_sort_range() {
        let mut sheet = Sheet::new("T".into());
        // A1=3,B1="c"  A2=1,B2="a"  A3=2,B3="b"
        sheet.set_cell(0, 0, CellValue::Number(3.0));
        sheet.set_cell(0, 1, CellValue::Text("c".into()));
        sheet.set_cell(1, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 1, CellValue::Text("a".into()));
        sheet.set_cell(2, 0, CellValue::Number(2.0));
        sheet.set_cell(2, 1, CellValue::Text("b".into()));

        sheet.sort_range(&CellRef::new(0, 0), &CellRef::new(2, 1), 0, true);

        // After ascending sort by col 0:
        // Row 0: 1, "a"
        // Row 1: 2, "b"
        // Row 2: 3, "c"
        match &sheet.get_cell(0, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 1.0).abs() < f64::EPSILON),
            other => panic!("Expected 1, got {other:?}"),
        }
        match &sheet.get_cell(0, 1).unwrap().value {
            CellValue::Text(s) => assert_eq!(s, "a"),
            other => panic!("Expected 'a', got {other:?}"),
        }
        match &sheet.get_cell(2, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 3.0).abs() < f64::EPSILON),
            other => panic!("Expected 3, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Copy cells
    // -----------------------------------------------------------------------

    #[test]
    fn test_copy_cells() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(42.0));
        sheet.set_formula(0, 1, "=A1*2".into());

        sheet.copy_cells(
            &CellRef::new(0, 0),
            &CellRef::new(0, 1),
            &CellRef::new(2, 0),
        );

        // C1 (row 2, col 0) should have 42
        match &sheet.get_cell(2, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 42.0).abs() < f64::EPSILON),
            other => panic!("Expected 42, got {other:?}"),
        }
        // C2 (row 2, col 1) should have formula =A3*2 (shifted by 2 rows)
        let c2 = sheet.get_cell(2, 1).unwrap();
        assert_eq!(c2.formula.as_deref(), Some("=A3*2"));
    }

    // -----------------------------------------------------------------------
    // Insert / delete rows & cols
    // -----------------------------------------------------------------------

    #[test]
    fn test_insert_rows() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        sheet.set_cell(2, 0, CellValue::Number(3.0));

        sheet.insert_rows(1, 2); // Insert 2 rows at row 1

        // Row 0 unchanged
        match &sheet.get_cell(0, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 1.0).abs() < f64::EPSILON),
            other => panic!("Expected 1, got {other:?}"),
        }
        // Row 1,2 should be empty (inserted)
        assert!(sheet.get_cell(1, 0).is_none());
        assert!(sheet.get_cell(2, 0).is_none());
        // Original row 1 (value=2) moved to row 3
        match &sheet.get_cell(3, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 2.0).abs() < f64::EPSILON),
            other => panic!("Expected 2, got {other:?}"),
        }
    }

    #[test]
    fn test_delete_rows() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        sheet.set_cell(2, 0, CellValue::Number(3.0));
        sheet.set_cell(3, 0, CellValue::Number(4.0));

        sheet.delete_rows(1, 2); // Delete rows 1-2

        match &sheet.get_cell(0, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 1.0).abs() < f64::EPSILON),
            other => panic!("Expected 1, got {other:?}"),
        }
        // Original row 3 (value=4) should now be at row 1
        match &sheet.get_cell(1, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 4.0).abs() < f64::EPSILON),
            other => panic!("Expected 4, got {other:?}"),
        }
    }

    #[test]
    fn test_insert_cols() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(0, 1, CellValue::Number(2.0));

        sheet.insert_cols(1, 1);

        match &sheet.get_cell(0, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 1.0).abs() < f64::EPSILON),
            other => panic!("Expected 1, got {other:?}"),
        }
        assert!(sheet.get_cell(0, 1).is_none()); // inserted col
        match &sheet.get_cell(0, 2).unwrap().value {
            CellValue::Number(n) => assert!((n - 2.0).abs() < f64::EPSILON),
            other => panic!("Expected 2, got {other:?}"),
        }
    }

    #[test]
    fn test_delete_cols() {
        let mut sheet = Sheet::new("T".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(0, 1, CellValue::Number(2.0));
        sheet.set_cell(0, 2, CellValue::Number(3.0));

        sheet.delete_cols(1, 1);

        match &sheet.get_cell(0, 0).unwrap().value {
            CellValue::Number(n) => assert!((n - 1.0).abs() < f64::EPSILON),
            other => panic!("Expected 1, got {other:?}"),
        }
        match &sheet.get_cell(0, 1).unwrap().value {
            CellValue::Number(n) => assert!((n - 3.0).abs() < f64::EPSILON),
            other => panic!("Expected 3, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // NOW / TODAY
    // -----------------------------------------------------------------------

    #[test]
    fn volatile_functions_share_one_numeric_clock_and_respect_epoch() {
        let mut book = Workbook::new("Clock".into());
        book.sheets[0].set_formula(0, 0, "=NOW()".into());
        book.sheets[0].set_formula(1, 0, "=TODAY()+1".into());
        book.add_sheet("Other".into())
            .set_formula(0, 0, "=NOW()-Sheet1!A1".into());
        for epoch in [false, true] {
            book.metadata.date1904 = epoch;
            let before = chrono::Utc::now();
            book.recalculate();
            let after = chrono::Utc::now();
            let base = chrono::NaiveDate::from_ymd_opt(
                if epoch { 1904 } else { 1899 },
                if epoch { 1 } else { 12 },
                if epoch { 1 } else { 30 },
            )
            .unwrap();
            let serial = |at: chrono::DateTime<chrono::Utc>| {
                (at.naive_utc() - base.and_hms_opt(0, 0, 0).unwrap()).num_milliseconds() as f64
                    / 86_400_000.
            };
            let CellValue::Number(now) = book.sheets[0].get_cell(0, 0).unwrap().value else {
                panic!()
            };
            assert!((serial(before) - 1e-9..=serial(after) + 1e-9).contains(&now));
            assert!(
                matches!(book.sheets[0].get_cell(1,0).unwrap().value,CellValue::Number(n) if n == now.floor()+1.)
            );
            assert!(matches!(
                book.sheets[1].get_cell(0, 0).unwrap().value,
                CellValue::Number(0.)
            ));
        }
    }

    // -----------------------------------------------------------------------
    // Error handling
    // -----------------------------------------------------------------------

    #[test]
    fn test_unknown_function() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=FOOBAR(1)") {
            CellValue::Error(e) => assert_eq!(e, "#NAME?"),
            other => panic!("Expected error, got {other:?}"),
        }
    }

    #[test]
    fn test_bad_syntax() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=1++2") {
            // Either a parse error or the unary + is consumed
            CellValue::Number(n) => assert!((n - 3.0).abs() < f64::EPSILON),
            CellValue::Error(_) => {} // also acceptable
            other => panic!("Unexpected: {other:?}"),
        }
    }

    #[test]
    fn test_empty_formula() {
        let sheet = Sheet::new("T".into());
        match sheet.evaluate_formula("=") {
            CellValue::Empty => {}
            other => panic!("Expected Empty, got {other:?}"),
        }
    }

    #[test]
    fn custom_validation_overrides_the_old_value_only_during_the_check() {
        let mut sheet = Sheet::new("Rules".into());
        sheet.set_cell(1, 0, CellValue::Number(5.));
        sheet.set_formula(1, 1, "=A2+10".into());
        sheet.data_validations.push(DataValidation {
            range_start: CellRef::new(0, 1),
            range_end: CellRef::new(3, 1),
            rule: ValidationRule::CustomFormula("B1>A1".into()),
            input_message: None,
            error_message: Some("Rejected".into()),
        });
        assert_eq!(
            sheet
                .validate_value(1, 1, &CellValue::Number(4.))
                .unwrap_err(),
            "Rejected"
        );
        assert!(sheet.validate_value(1, 1, &CellValue::Number(6.)).is_ok());
        assert!(matches!(
            sheet.evaluate_formula("B2"),
            CellValue::Number(15.)
        ));
    }

    #[test]
    fn conditional_format_and_validation_are_enforced() {
        let mut sheet = Sheet::new("Rules".into());
        sheet.set_cell(0, 0, CellValue::Number(12.0));
        let highlight = CellFormat {
            bg_color: Some("#FF0000".into()),
            ..Default::default()
        };
        sheet.conditional_formats.push(ConditionalFormat {
            range_start: CellRef::new(0, 0),
            range_end: CellRef::new(10, 0),
            rule: ConditionalRule::GreaterThan(10.0),
            format: highlight,
        });
        sheet.data_validations.push(DataValidation {
            range_start: CellRef::new(0, 0),
            range_end: CellRef::new(10, 0),
            rule: ValidationRule::WholeNumberBetween(1, 20),
            input_message: None,
            error_message: Some("Use 1-20".into()),
        });
        assert_eq!(
            sheet
                .conditional_format_for(0, 0)
                .and_then(|format| format.bg_color.as_deref()),
            Some("#FF0000")
        );
        assert!(sheet.validate_value(1, 0, &CellValue::Number(5.0)).is_ok());
        assert_eq!(
            sheet
                .validate_value(1, 0, &CellValue::Number(30.0))
                .unwrap_err(),
            "Use 1-20"
        );
    }

    #[test]
    fn pivot_refresh_materializes_grouped_values() {
        let mut workbook = Workbook::new("Pivot".into());
        let source_id = workbook.sheets[0].id;
        workbook.sheets[0].set_cell(0, 0, CellValue::Text("North".into()));
        workbook.sheets[0].set_cell(0, 1, CellValue::Number(10.0));
        workbook.sheets[0].set_cell(1, 0, CellValue::Text("North".into()));
        workbook.sheets[0].set_cell(1, 1, CellValue::Number(5.0));
        workbook.sheets[0].set_cell(2, 0, CellValue::Text("South".into()));
        workbook.sheets[0].set_cell(2, 1, CellValue::Number(7.0));
        let target_id = workbook.add_sheet("Summary".into()).id;
        let pivot_id = Uuid::new_v4();
        workbook.pivot_tables.push(PivotTable {
            id: pivot_id,
            name: "By region".into(),
            source_sheet_id: source_id,
            source_start: CellRef::new(0, 0),
            source_end: CellRef::new(2, 1),
            target_sheet_id: target_id,
            target: CellRef::new(0, 0),
            row_field_col: 0,
            value_field_col: 1,
            aggregation: PivotAggregation::Sum,
            filters: vec![],
            output_rows: 0,
        });
        workbook.refresh_pivot(pivot_id).unwrap();
        assert!(matches!(
            workbook.sheets[1].get_cell(0, 1).map(|cell| &cell.value),
            Some(CellValue::Number(value)) if (*value - 15.0).abs() < f64::EPSILON
        ));
    }
}

#[cfg(test)]
mod calculation_budget_regressions {
    use super::*;
    #[test]
    fn repeated_dependencies_are_evaluated_once_per_pass() {
        let mut sheet = Sheet::new("Memo".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        for row in 1..40 {
            sheet.set_formula(row, 0, format!("=A{row}+A{row}"));
        }
        let stats = sheet.recalculate_with_stats();
        assert!(
            matches!(sheet.get_cell(39,0).unwrap().value,CellValue::Number(value) if value == 2f64.powi(39))
        );
        assert_eq!(stats.evaluated_cells, 40);
        assert_eq!(stats.parsed_formulas, 39);
        assert!(stats.expression_steps < 200, "linear work: {stats:?}");
        assert!(!stats.budget_exceeded);
    }
    #[test]
    fn changing_a_dependency_invalidates_the_next_pass() {
        let mut sheet = Sheet::new("Fresh".into());
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_formula(0, 1, "=A1+1".into());
        sheet.recalculate();
        sheet.set_cell(0, 0, CellValue::Number(7.0));
        sheet.recalculate();
        assert!(matches!(
            sheet.get_cell(0, 1).unwrap().value,
            CellValue::Number(8.0)
        ));
    }
    #[test]
    fn oversized_ranges_and_nested_formulas_fail_with_an_error() {
        let sheet = Sheet::new("Bounded".into());
        assert!(matches!(
            sheet.evaluate_formula("=SUM(A1:XFD1048576)"),
            CellValue::Error(_)
        ));
        let formula = format!("={}1{}", "(".repeat(10000), ")".repeat(10000));
        assert!(matches!(
            sheet.evaluate_formula(&formula),
            CellValue::Error(_)
        ));
        assert!(
            matches!(sheet.evaluate_formula("=1+1"), CellValue::Number(2.0)),
            "budget does not leak into another pass"
        );
    }
    #[test]
    fn range_formulas_resolve_dependencies_instead_of_stale_values() {
        let mut sheet = Sheet::new("Ranges".into());
        sheet.set_cell(0, 0, CellValue::Number(3.0));
        sheet.set_formula(0, 1, "=A1*2".into());
        assert!(matches!(
            sheet.evaluate_formula("=SUM(B1:B1)"),
            CellValue::Number(6.0)
        ));
    }
}
