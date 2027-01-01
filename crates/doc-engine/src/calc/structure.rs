//! Coordinate rules for inserting and deleting worksheet rows and columns.
use super::{CellRef, MergedRange, PivotTable, Sheet, ValidationRule};
mod formula;
pub(super) use formula::{adjust_formula_refs, cell_operand};
pub use formula::{excel_formula, formula_sheet_targets, rename_sheet_references};

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SheetAxis {
    Row,
    Column,
}

impl SheetAxis {
    pub fn index(self, row: u32, col: u32) -> u32 {
        match self {
            Self::Row => row,
            Self::Column => col,
        }
    }

    fn limit(self) -> u32 {
        match self {
            Self::Row => CellRef::WORKSHEET_ROWS,
            Self::Column => CellRef::WORKSHEET_COLUMNS,
        }
    }

    fn set(self, cell: &mut CellRef, index: u32) {
        match self {
            Self::Row => cell.row = index,
            Self::Column => cell.col = index,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AxisEdit {
    axis: SheetAxis,
    at: u32,
    count: u32,
    insert: bool,
}

pub enum AxisTransform {
    Apply(AxisEdit),
    AlreadyDeleted,
    Conflict,
}

impl AxisEdit {
    pub fn valid(self) -> bool {
        self.count > 0 && self.at < self.axis.limit() && self.count <= self.axis.limit() - self.at
    }

    pub fn interval(self) -> (SheetAxis, u32, u32) {
        (self.axis, self.at, self.at + self.count - 1)
    }

    pub fn row(self, row: u32) -> Option<u32> {
        match self.axis {
            SheetAxis::Row => self.index(row),
            SheetAxis::Column => Some(row),
        }
    }

    pub fn is_delete(self) -> bool {
        !self.insert
    }

    /// Translate a half-open interval. Insertions at either edge survive.
    /// Splitting a deletion around a concurrent insertion requires two commands.
    pub fn after(self, prior: Self, self_first: bool) -> AxisTransform {
        use AxisTransform::*;
        if !self.valid() || !prior.valid() {
            return Conflict;
        }
        if self.axis != prior.axis {
            return Apply(self);
        }
        let mut edit = self;
        match (self.insert, prior.insert) {
            (true, true) => {
                if self.at > prior.at || (self.at == prior.at && !self_first) {
                    edit.at += prior.count;
                }
            }
            (false, true) => {
                if prior.at <= self.at {
                    edit.at += prior.count;
                } else if prior.at < self.at + self.count {
                    return Conflict;
                }
            }
            (true, false) => {
                if self.at >= prior.at + prior.count {
                    edit.at -= prior.count;
                } else if self.at > prior.at {
                    return Conflict;
                }
            }
            (false, false) => {
                let shift = |p: u32| prior.anchor_index(u64::from(p)) as u32;
                edit.at = shift(self.at);
                edit.count = shift(self.at + self.count) - edit.at;
                if edit.count == 0 {
                    return AlreadyDeleted;
                }
            }
        }
        if edit.valid() { Apply(edit) } else { Conflict }
    }
    /// Inverse on surviving coordinates. The caller restores deleted payloads.
    pub fn inverse(self) -> Self {
        Self {
            insert: !self.insert,
            ..self
        }
    }

    pub fn fits_cells(self, cells: impl Iterator<Item = CellRef>) -> bool {
        self.fits(cells.map(|p| self.axis.index(p.row, p.col)))
    }
    pub fn insert(axis: SheetAxis, at: u32, count: u32) -> Self {
        Self {
            axis,
            at,
            count,
            insert: true,
        }
    }

    pub fn delete(axis: SheetAxis, at: u32, count: u32) -> Self {
        Self {
            axis,
            at,
            // Normalize delete-to-end requests before recording their inverse.
            count: count.min(axis.limit().saturating_sub(at)),
            insert: false,
        }
    }

    /// Preflight an insertion before moving anything. Reads only occupied
    /// coordinates, including the furthest ends of merges and custom sizes.
    pub fn fits(self, occupied: impl IntoIterator<Item = u32>) -> bool {
        self.valid()
            && (!self.insert
                || occupied
                    .into_iter()
                    .all(|index| self.index(index).is_some()))
    }

    pub fn index(self, index: u32) -> Option<u32> {
        let moved = if index < self.at {
            index
        } else if self.insert {
            index.checked_add(self.count)?
        } else {
            self.at + (index - self.at).checked_sub(self.count)?
        };
        (moved < self.axis.limit()).then_some(moved)
    }

    /// A drawing or range boundary stays at the join when its row or column
    /// is deleted. Unlike a cell, the anchor itself is never removed.
    pub fn anchor_index(self, index: u64) -> u64 {
        let at = u64::from(self.at);
        let count = u64::from(self.count);
        if index < at {
            index
        } else if self.insert {
            index.saturating_add(count)
        } else {
            index - (index - at).min(count)
        }
    }

    pub fn cell(self, mut cell: CellRef) -> Option<CellRef> {
        let index = self.index(self.axis.index(cell.row, cell.col))?;
        self.axis.set(&mut cell, index);
        Some(cell)
    }

    /// Transform an inclusive range, retaining surviving cells in the original
    /// endpoint order. This also represents a range reduced to a single cell.
    pub fn range(&self, start: &CellRef, end: &CellRef) -> Option<(CellRef, CellRef)> {
        let a = self.axis.index(start.row, start.col);
        let b = self.axis.index(end.row, end.col);
        let [lo, hi] = self.span([a.min(b), a.max(b)])?;
        let (mut start, mut end) = (start.clone(), end.clone());
        self.axis.set(&mut start, if a <= b { lo } else { hi });
        self.axis.set(&mut end, if a <= b { hi } else { lo });
        Some((start, end))
    }

    fn span(&self, [first, last]: [u32; 2]) -> Option<[u32; 2]> {
        let (first, last) = if self.insert {
            (
                self.index(first)?,
                self.index(last).unwrap_or(self.axis.limit() - 1),
            )
        } else {
            // Map half-open boundaries to count the remaining rows/columns.
            let lo = self.anchor_index(u64::from(first));
            let hi = self.anchor_index(u64::from(last) + 1);
            if lo >= hi {
                return None;
            }
            (lo as u32, (hi - 1) as u32)
        };
        Some([first, last])
    }

    /// Plan before editing cells so an invalid pivot edit leaves the entire
    /// workbook (including all the other pivots) unchanged.
    pub fn relocate_pivots(
        self,
        sheet: uuid::Uuid,
        pivots: &[PivotTable],
    ) -> Option<Vec<PivotTable>> {
        let mut next = pivots.to_vec();
        for pivot in &mut next {
            if pivot.source_sheet_id == sheet {
                // Include the header when inserting before the first data row.
                // A deleted header or field has no unambiguous replacement.
                let mut first = pivot.source_start.clone();
                let has_header = first.row != 0;
                if has_header {
                    first.row -= 1;
                    if self.axis == SheetAxis::Row {
                        self.index(first.row)?;
                    }
                }
                if self.insert {
                    self.cell(pivot.source_end.clone())?;
                }
                let (mut start, end) = self.range(&first, &pivot.source_end)?;
                if has_header {
                    start.row += 1;
                    if start.row > end.row {
                        return None;
                    }
                }
                pivot.source_start = start;
                pivot.source_end = end;
                if self.axis == SheetAxis::Column {
                    pivot.row_field_col = self.index(pivot.row_field_col)?;
                    pivot.value_field_col = self.index(pivot.value_field_col)?;
                    for filter in &mut pivot.filters {
                        filter.col = self.index(filter.col)?;
                    }
                }
            }
            if pivot.target_sheet_id == sheet {
                // Outputs may move as a unit. Splitting or deleting part of the
                // owned rectangle would let a later refresh erase unrelated cells.
                let first = self.axis.index(
                    pivot.target.row.saturating_sub(pivot.heading_rows()),
                    pivot.target.col,
                );
                let last = self.axis.index(
                    pivot
                        .target
                        .row
                        .checked_add(pivot.output_rows.saturating_sub(1))?,
                    pivot.target.col.checked_add(1)?,
                );
                if self.index(last)?.checked_sub(self.index(first)?)? != last - first {
                    return None;
                }
                pivot.target = self.cell(pivot.target.clone())?;
            }
        }
        Some(next)
    }

    fn resize_rule(self, start: &mut CellRef, end: &mut CellRef) -> bool {
        let Some((a, b)) = self.range(start, end) else {
            return false;
        };
        *start = a;
        *end = b;
        true
    }

    /// A fully deleted or single-cell merge disappears.
    pub fn merged(self, range: &MergedRange) -> Option<MergedRange> {
        let (a, b) = self.range(&range.start, &range.end)?;
        let start = CellRef::new(a.row.min(b.row), a.col.min(b.col));
        let end = CellRef::new(a.row.max(b.row), a.col.max(b.col));
        (start != end).then_some(MergedRange { start, end })
    }
}

impl CellRef {
    /// Coordinates after a single row/column edit. A deleted position or a
    /// position beyond the worksheet edge has no successor.
    pub fn after_axis_edit(&self, at: u32, column: bool, delete: bool) -> Option<Self> {
        let axis = if column {
            SheetAxis::Column
        } else {
            SheetAxis::Row
        };
        let edit = if delete {
            AxisEdit::delete(axis, at, 1)
        } else {
            AxisEdit::insert(axis, at, 1)
        };
        edit.cell(self.clone())
    }
}

impl Sheet {
    pub(super) fn rewrite_validations(&mut self, edit: AxisEdit, edited_name: &str) {
        for validation in &mut self.data_validations {
            if let ValidationRule::CustomFormula(formula) = &mut validation.rule {
                *formula = edit.rewrite_formula(formula, &self.name, edited_name);
            }
        }
    }

    fn visit_drawing_references(&mut self, mut visit: impl FnMut(&mut CellRef)) {
        for image in &mut self.images {
            visit(&mut image.anchor_start);
        }
        for chart in &mut self.charts {
            visit(&mut chart.anchor_start);
            visit(&mut chart.anchor_end);
        }
    }

    pub(super) fn chart_ranges_fit(&self, target: Option<uuid::Uuid>, edit: AxisEdit) -> bool {
        use super::ChartSource::*;
        self.charts.iter().all(|chart| match &chart.source {
            Selection { start, end } => {
                target.is_some() || edit.fits_cells([start.clone(), end.clone()].into_iter())
            }
            Series(series) => series
                .iter()
                .flat_map(|s| s.bindings())
                .all(|b| b.fits(target, edit)),
        })
    }

    pub(super) fn relocate_chart_ranges(
        &mut self,
        target: Option<uuid::Uuid>,
        edit: Option<AxisEdit>,
    ) {
        use super::ChartSource::*;
        for chart in &mut self.charts {
            match &mut chart.source {
                Selection { start, end } if target.is_none() => {
                    if let Some((a, b)) = edit.and_then(|e| e.range(start, end)) {
                        *start = a;
                        *end = b;
                    } else {
                        chart.source = Series(vec![super::SheetChartSource {
                            values: super::ChartBinding::Broken,
                            ..Default::default()
                        }]);
                    }
                }
                Selection { .. } => {}
                Series(series) => {
                    for source in series {
                        source.relocate(target, edit);
                    }
                }
            }
        }
    }

    /// Move sparse cells and their layout, and update this sheet's formulas.
    /// Use [`Workbook::apply_axis_edit`](super::Workbook::apply_axis_edit)
    /// when names or formulas in other sheets can refer to this sheet.
    /// Returns false if an insertion would discard cells or custom layout.
    pub fn apply_axis_edit(&mut self, edit: AxisEdit) -> bool {
        if edit.count == 0 {
            return true;
        }
        if self.cells.iter().any(|(p, cell)| {
            matches!(cell.array, Some(super::ArrayFormula::Anchor { .. }))
                && !cell.array.unwrap().permits(p, edit)
        }) {
            return false;
        }
        if !self.chart_ranges_fit(None, edit) {
            return false;
        }
        let mut furthest_drawing = None;
        if edit.insert {
            self.visit_drawing_references(|point| {
                furthest_drawing =
                    furthest_drawing.max(Some(edit.axis.index(point.row, point.col)));
            });
        }
        let (sizes, hidden, titles) = match edit.axis {
            SheetAxis::Row => (
                &mut self.row_heights,
                &mut self.hidden_rows,
                &mut self.print_title_rows,
            ),
            SheetAxis::Column => (
                &mut self.column_widths,
                &mut self.hidden_columns,
                &mut self.print_title_columns,
            ),
        };
        let cells = self
            .cells
            .keys()
            .map(|cell| edit.axis.index(cell.row, cell.col));
        let merges = self.merged_cells.iter().map(|range| {
            edit.axis.index(
                range.start.row.max(range.end.row),
                range.start.col.max(range.end.col),
            )
        });
        if !edit.fits(
            cells
                .chain(merges)
                .chain(sizes.keys().copied())
                .chain(hidden.last().copied())
                .chain(furthest_drawing),
        ) {
            return false;
        }
        // The freeze line follows the last frozen cell. Inserting at the
        // first scrollable cell does not enlarge the frozen area.
        let frozen = match edit.axis {
            SheetAxis::Row => &mut self.frozen_rows,
            SheetAxis::Column => &mut self.frozen_cols,
        };
        if edit.at < *frozen {
            let next = edit.anchor_index(u64::from(*frozen));
            if next >= u64::from(edit.axis.limit()) {
                return false;
            }
            *frozen = next as u32;
        }
        self.cells = std::mem::take(&mut self.cells)
            .into_iter()
            .filter_map(|(key, mut cell)| {
                let key = edit.cell(key)?;
                if let Some(formula) = &mut cell.formula {
                    *formula = edit.rewrite_formula(formula, &self.name, &self.name);
                }
                Some((key, cell))
            })
            .collect();
        *hidden = std::mem::take(hidden)
            .into_iter()
            .filter_map(|i| edit.index(i))
            .collect();
        *titles = titles.and_then(|span| edit.span(span));
        if let Some(filter) = self.auto_filter.take() {
            self.auto_filter = filter.edited(edit);
        }
        self.print_areas.retain_mut(|area| {
            let Some((start, end)) = edit.range(&area.start, &area.end) else {
                return false;
            };
            area.start = start;
            area.end = end;
            true
        });
        *sizes = std::mem::take(sizes)
            .into_iter()
            .filter_map(|(index, size)| Some((edit.index(index)?, size)))
            .collect();
        self.merged_cells = self
            .merged_cells
            .iter()
            .filter_map(|range| edit.merged(range))
            .collect();
        self.conditional_formats
            .retain_mut(|format| edit.resize_rule(&mut format.range_start, &mut format.range_end));
        self.data_validations.retain_mut(|validation| {
            edit.resize_rule(&mut validation.range_start, &mut validation.range_end)
        });
        self.rewrite_validations(edit, &self.name.clone());
        self.relocate_chart_ranges(None, Some(edit));
        self.visit_drawing_references(|point| {
            let index = edit.axis.index(point.row, point.col);
            edit.axis
                .set(point, edit.anchor_index(u64::from(index)) as u32);
        });
        true
    }

    pub fn insert_rows(&mut self, at_row: u32, count: u32) {
        self.apply_axis_edit(AxisEdit::insert(SheetAxis::Row, at_row, count));
    }

    pub fn insert_cols(&mut self, at_col: u32, count: u32) {
        self.apply_axis_edit(AxisEdit::insert(SheetAxis::Column, at_col, count));
    }

    pub fn delete_rows(&mut self, at_row: u32, count: u32) {
        self.apply_axis_edit(AxisEdit::delete(SheetAxis::Row, at_row, count));
    }

    pub fn delete_cols(&mut self, at_col: u32, count: u32) {
        self.apply_axis_edit(AxisEdit::delete(SheetAxis::Column, at_col, count));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CellValue;

    fn range(start: (u32, u32), end: (u32, u32)) -> MergedRange {
        MergedRange {
            start: CellRef::new(start.0, start.1),
            end: CellRef::new(end.0, end.1),
        }
    }

    #[test]
    fn edits_shift_or_remove_print_ranges_and_hidden_dimensions() {
        let mut sheet = Sheet::new("Print".into());
        sheet.print_areas = vec![range((2, 1), (4, 4)), range((9, 2), (10, 3))];
        sheet.print_title_rows = Some([1, 3]);
        sheet.print_title_columns = Some([2, 3]);
        sheet.hidden_rows.extend([2, 5]);
        sheet.hidden_columns.extend([1, 3]);
        sheet.insert_rows(2, 2);
        assert_eq!(sheet.print_title_rows, Some([1, 5]));
        assert_eq!(sheet.print_areas[0].start, CellRef::new(4, 1));
        sheet.delete_rows(3, 4);
        assert_eq!(sheet.print_title_rows, Some([1, 2]));
        assert_eq!(sheet.print_areas.len(), 1);
        assert_eq!(sheet.print_areas[0].start, CellRef::new(7, 2));
        assert_eq!(sheet.hidden_rows.iter().copied().collect::<Vec<_>>(), [3]);
        sheet.delete_cols(2, 2);
        assert_eq!(sheet.print_title_columns, None);
        assert!(sheet.print_areas.is_empty());
        assert_eq!(sheet.hidden_columns.into_iter().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn structural_edits_keep_the_freeze_line_attached_to_surviving_cells() {
        let mut s = Sheet::new("Frozen".into());
        s.frozen_rows = 3;
        s.frozen_cols = 2;
        s.insert_rows(3, 1);
        assert_eq!(s.frozen_rows, 3);
        s.insert_rows(2, 4);
        assert_eq!(s.frozen_rows, 7);
        s.delete_rows(4, 6);
        assert_eq!(s.frozen_rows, 4);
        s.delete_cols(0, 2);
        assert_eq!(s.frozen_cols, 0);
        s.insert_cols(0, 4);
        assert_eq!(s.frozen_cols, 0);
        let tail = AxisEdit::delete(SheetAxis::Row, 4, u32::MAX);
        assert!(tail.valid() && tail.inverse().valid());
        assert!(s.apply_axis_edit(tail));
        assert_eq!(s.frozen_rows, 4);
    }

    #[test]
    fn multi_row_and_column_edits_move_or_remove_merges_and_sizes() {
        let mut sheet = Sheet::new("Geometry".into());
        sheet.merged_cells.push(range((2, 1), (5, 3)));
        sheet.row_heights.extend([(2, 39.), (5, 81.)]);
        sheet.column_widths.extend([(1, 101.), (3, 155.)]);
        sheet.set_cell(5, 3, CellValue::Text("edge".into()));
        sheet.insert_rows(3, 3);
        sheet.insert_cols(1, 2);
        let merged = &sheet.merged_cells[0];
        assert_eq!(
            (&merged.start, &merged.end),
            (&CellRef::new(2, 3), &CellRef::new(8, 5))
        );
        assert_eq!(sheet.row_heights[&8], 81.);
        assert_eq!(sheet.column_widths[&3], 101.);
        assert_eq!(sheet.column_widths[&5], 155.);
        assert!(sheet.get_cell(8, 5).is_some());

        sheet.delete_rows(0, 4);
        sheet.delete_cols(4, 2);
        let merged = &sheet.merged_cells[0];
        assert_eq!(
            (&merged.start, &merged.end),
            (&CellRef::new(0, 3), &CellRef::new(4, 3))
        );
        assert_eq!(sheet.row_heights.len(), 1);
        assert_eq!(sheet.row_heights[&4], 81.);
        assert_eq!(sheet.column_widths.len(), 1);
        assert!(sheet.cells.is_empty());
        sheet.delete_rows(1, u32::MAX);
        assert!(
            sheet.merged_cells.is_empty(),
            "a one-cell remainder is not a merge"
        );
        assert!(sheet.row_heights.is_empty());
        sheet.merged_cells.push(range((0, 0), (0, 3)));
        sheet.delete_rows(0, 1);
        assert!(
            sheet.merged_cells.is_empty(),
            "all rows in the merge were deleted"
        );
    }

    #[test]
    fn validation_and_format_ranges_shrink_then_vanish_when_fully_deleted() {
        use crate::calc::{CellFormat, ConditionalFormat, ConditionalRule, DataValidation};
        let mut sheet = Sheet::new("Rules".into());
        sheet.conditional_formats.push(ConditionalFormat {
            range_start: CellRef::new(1, 2),
            range_end: CellRef::new(4, 3),
            rule: ConditionalRule::IsEmpty,
            format: CellFormat::default(),
        });
        sheet.data_validations.push(DataValidation {
            range_start: CellRef::new(1, 2),
            range_end: CellRef::new(4, 3),
            rule: ValidationRule::List(vec!["yes".into()]),
            input_message: None,
            error_message: None,
        });
        sheet.delete_rows(0, 3);
        assert_eq!(sheet.conditional_formats[0].range_start, CellRef::new(0, 2));
        assert_eq!(sheet.data_validations[0].range_end, CellRef::new(1, 3));
        sheet.delete_cols(2, 2);
        assert!(sheet.conditional_formats.is_empty());
        assert!(sheet.data_validations.is_empty());
    }

    #[test]
    fn insertion_rejects_edge_layout_before_moving_any_cells() {
        let mut sheet = Sheet::new("Last row".into());
        sheet.set_cell(4, 2, CellValue::Number(42.));
        let last_row = CellRef::WORKSHEET_ROWS - 1;
        let last_col = CellRef::WORKSHEET_COLUMNS - 1;
        sheet.row_heights.insert(last_row, 60.);
        sheet
            .merged_cells
            .push(range((1, last_col - 1), (2, last_col)));
        let before = serde_json::to_value(&sheet).unwrap();
        assert!(!sheet.apply_axis_edit(AxisEdit::insert(SheetAxis::Row, 0, 1)));
        assert!(!sheet.apply_axis_edit(AxisEdit::insert(SheetAxis::Column, 2, 2)));
        assert!(!sheet.apply_axis_edit(AxisEdit::insert(SheetAxis::Row, last_row, u32::MAX)));
        sheet.insert_cols(0, 0);
        assert_eq!(serde_json::to_value(sheet).unwrap(), before);
    }
}
