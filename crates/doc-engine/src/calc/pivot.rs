//! Materialized, two-column pivot summaries. Source and target addresses are
//! the first data rows. Their headings live immediately above those addresses.
use super::*;

impl Workbook {
    /// Refresh a pivot using the current values, including cached formula results.
    pub fn refresh_pivot(&mut self, pivot_id: Uuid) -> Result<(), String> {
        let pivot = self
            .pivot_tables
            .iter_mut()
            .find(|p| p.id == pivot_id)
            .ok_or("Pivot table not found")?;
        let source = self
            .sheets
            .iter()
            .find(|s| s.id == pivot.source_sheet_id)
            .ok_or("Pivot source sheet not found")?;
        let result = pivot.aggregate(source)?;
        let target = self
            .sheets
            .iter_mut()
            .find(|s| s.id == pivot.target_sheet_id)
            .ok_or("Pivot target sheet not found")?;
        pivot.write_result(target, result)
    }
}

impl PivotTable {
    /// Report filters stack above a spacer and the heading row.
    pub fn heading_rows(&self) -> u32 {
        if self.filters.is_empty() {
            1
        } else {
            self.filters.len() as u32 + 2
        }
    }

    /// The selection includes a text header row and at least one data row.
    /// The first two fields supply the group and amount, respectively.
    pub fn summary(
        source: &Sheet,
        selection: MergedRange,
        name: String,
    ) -> Result<(Self, Sheet), String> {
        let MergedRange { mut start, end } = selection;
        if start.row >= end.row
            || start.col >= end.col
            || end.col >= CellRef::WORKSHEET_COLUMNS
            || end.row >= CellRef::WORKSHEET_ROWS
            || !(start.col..=end.col).all(|col| {
                matches!(
                    source.get_cell(start.row, col).map(|cell| &cell.value),
                    Some(CellValue::Text(header)) if !header.trim().is_empty()
                )
            })
        {
            return Err("Select at least two columns with text headings and a data row".into());
        }
        start.row += 1;
        let mut target = Sheet::new(name.clone());
        target.set_cell(0, 0, CellValue::Text("Group".into()));
        target.set_cell(0, 1, CellValue::Text("Sum".into()));
        let mut pivot = Self {
            id: Uuid::new_v4(),
            name,
            source_sheet_id: source.id,
            row_field_col: start.col,
            value_field_col: start.col + 1,
            source_start: start,
            source_end: end,
            target_sheet_id: target.id,
            target: CellRef::new(1, 0),
            aggregation: PivotAggregation::Sum,
            filters: vec![],
            output_rows: 0,
        };
        let result = pivot.aggregate(source)?;
        pivot.write_result(&mut target, result)?;
        Ok((pivot, target))
    }

    pub fn validate_source(&self) -> Result<(), String> {
        let cols = self.source_start.col..=self.source_end.col;
        let mut used = BTreeSet::from([self.row_field_col, self.value_field_col]);
        if self.source_end.row >= self.source_start.row
            && (u64::from(self.source_end.row - self.source_start.row) + 1)
                * (2 + self.filters.len() as u64)
                > 2_100_000
        {
            return Err("Pivot projection exceeds the cell lookup budget".into());
        }
        if self.source_start.row > self.source_end.row
            || self.source_end.row >= CellRef::WORKSHEET_ROWS
            || self.source_end.col >= CellRef::WORKSHEET_COLUMNS
            || !cols.contains(&self.row_field_col)
            || !cols.contains(&self.value_field_col)
            || self
                .filters
                .iter()
                .any(|f| !cols.contains(&f.col) || !used.insert(f.col))
        {
            return Err("Invalid pivot source bounds or fields".into());
        }
        Ok(())
    }

    /// Compile once per refresh/export. Never compare a number with a display string.
    pub fn item_visible(&self) -> impl Fn(u32, &CellValue) -> bool + '_ {
        let rules = self
            .filters
            .iter()
            .map(|filter| {
                let keys: BTreeSet<_> = filter.selection.values().iter().map(key).collect();
                (
                    filter.col,
                    (matches!(filter.selection, PivotSelection::Single(_)), keys),
                )
            })
            .collect::<HashMap<_, _>>();
        move |col, value| {
            rules
                .get(&col)
                .is_none_or(|(include, keys)| keys.contains(&key(value)) == *include)
        }
    }

    fn aggregate(&self, source: &Sheet) -> Result<Vec<(String, f64)>, String> {
        self.project(|row, col| {
            Ok(source
                .get_cell(row, col)
                .map_or(&CellValue::Empty, |cell| &cell.value))
        })
    }

    /// Read only the grouping, measure and filter columns. The editor can
    /// supply live worker results without building a second sheet.
    pub fn project<'a>(
        &self,
        read: impl Fn(u32, u32) -> Result<&'a CellValue, String>,
    ) -> Result<Vec<(String, f64)>, String> {
        self.validate_source()?;
        let visible = self.item_visible();
        let mut groups: std::collections::BTreeMap<String, (f64, u64, u64)> =
            std::collections::BTreeMap::new();
        'rows: for row in self.source_start.row..=self.source_end.row {
            for f in &self.filters {
                if !visible(f.col, read(row, f.col)?) {
                    continue 'rows;
                }
            }
            let key = Self::group_label(read(row, self.row_field_col)?);
            if key.is_empty() {
                continue;
            }
            let cell = read(row, self.value_field_col)?;
            let entry = groups.entry(key).or_default();
            if let CellValue::Number(value) = cell
                && value.is_finite()
            {
                entry.0 += value;
                entry.1 += 1;
            }
            if !matches!(cell, CellValue::Empty) {
                entry.2 += 1;
            }
        }
        Ok(groups
            .into_iter()
            .map(|(key, (sum, numeric_count, nonempty_count))| {
                let value = match self.aggregation {
                    PivotAggregation::Sum => sum,
                    PivotAggregation::Count => nonempty_count as f64,
                    PivotAggregation::Average if numeric_count == 0 => 0.,
                    PivotAggregation::Average => sum / numeric_count as f64,
                };
                (key, value)
            })
            .collect())
    }

    pub fn validate_output(
        &self,
        rows: u32,
        occupied: impl Fn(u32, u32) -> bool,
    ) -> Result<(), String> {
        let CellRef { row, col } = self.target;
        let extent = rows.max(self.output_rows);
        if row
            .checked_add(extent)
            .is_none_or(|end| end > CellRef::WORKSHEET_ROWS)
            || col >= CellRef::WORKSHEET_COLUMNS - 1
        {
            return Err("Pivot output exceeds worksheet bounds".into());
        }
        if self.source_sheet_id == self.target_sheet_id
            && row <= self.source_end.row
            && row + extent > self.source_start.row.saturating_sub(1)
            && col <= self.source_end.col
            && col + 1 >= self.source_start.col
        {
            return Err("Pivot output overlaps its source".into());
        }
        // Validate the full expansion before modifying any row of the old result.
        for r in row + self.output_rows..row + rows {
            for c in col..=col + 1 {
                if occupied(r, c) {
                    return Err("Pivot output would overwrite existing data".into());
                }
            }
        }
        Ok(())
    }

    fn write_result(
        &mut self,
        target: &mut Sheet,
        values: Vec<(String, f64)>,
    ) -> Result<(), String> {
        let rows = values.len() as u32;
        self.validate_output(rows, |r, c| {
            target.get_cell(r, c).is_some_and(|cell| {
                cell.formula.is_some()
                    || cell.array.is_some()
                    || !matches!(cell.value, CellValue::Empty)
            })
        })?;
        let CellRef { row, col } = self.target;
        for r in row + rows..row + self.output_rows {
            for c in col..=col + 1 {
                let key = CellRef::new(r, c);
                if let Some(cell) = target.cells.get_mut(&key) {
                    if cell.comment.is_some() || cell.format != CellFormat::default() {
                        cell.formula = None;
                        cell.value = CellValue::Empty;
                    } else {
                        target.cells.remove(&key);
                    }
                }
            }
        }
        for (offset, (key, value)) in values.into_iter().enumerate() {
            let r = row + offset as u32;
            target.set_cell(r, col, CellValue::Text(key));
            target.set_cell(r, col + 1, CellValue::Number(value));
        }
        self.output_rows = rows;
        Ok(())
    }
}

impl PivotSelection {
    pub fn values(&self) -> &[CellValue] {
        match self {
            Self::All => &[],
            Self::Single(value) => std::slice::from_ref(value),
            Self::Exclude(values) => values,
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key<'a> {
    Empty,
    Text(&'a str),
    Number(u64),
    Boolean(bool),
    Date(&'a str),
    Error(&'a str),
}
fn key(value: &CellValue) -> Key<'_> {
    match value {
        CellValue::Empty => Key::Empty,
        CellValue::Text(v) => Key::Text(v),
        CellValue::Number(v) => Key::Number(if *v == 0. { 0 } else { v.to_bits() }),
        CellValue::Boolean(v) => Key::Boolean(*v),
        CellValue::Date(v) => Key::Date(v.strip_suffix("T00:00:00").unwrap_or(v)),
        CellValue::Error(v) => Key::Error(v),
    }
}

impl PivotTable {
    pub fn group_label(value: &CellValue) -> String {
        match value {
            CellValue::Empty => String::new(),
            CellValue::Text(value) | CellValue::Date(value) | CellValue::Error(value) => {
                value.clone()
            }
            CellValue::Number(value) => value.to_string(),
            CellValue::Boolean(value) => value.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Workbook {
        let mut book = Workbook::new("Sales".into());
        let source = &mut book.sheets[0];
        source.set_cell(0, 0, CellValue::Text("Region".into()));
        source.set_cell(0, 1, CellValue::Text("Sales".into()));
        source.set_cell(1, 0, CellValue::Text("A".into()));
        source.set_cell(1, 1, CellValue::Number(7.));
        source.set_cell(2, 0, CellValue::Text("B".into()));
        source.set_cell(2, 1, CellValue::Number(7.));
        let (pivot, target) = PivotTable::summary(
            source,
            MergedRange {
                start: CellRef::new(0, 0),
                end: CellRef::new(2, 1),
            },
            "Summary".into(),
        )
        .unwrap();
        book.sheets.push(target);
        book.pivot_tables.push(pivot);
        book
    }

    #[test]
    fn empty_or_unknown_extent_cannot_overwrite_data() {
        let mut book = example();
        let id = book.pivot_tables[0].id;
        book.pivot_tables[0].output_rows = 0;
        let mut saved = serde_json::json!(book);
        let mut restored: Workbook = serde_json::from_value(saved.clone()).unwrap();
        assert!(restored.refresh_pivot(id).is_err());
        saved["pivot_tables"][0]
            .as_object_mut()
            .unwrap()
            .remove("output_rows");
        assert!(serde_json::from_value::<Workbook>(saved).is_err());
    }

    #[test]
    fn shrinking_and_expanding_results_only_replace_owned_values() {
        let mut book = example();
        let id = book.pivot_tables[0].id;
        book.sheets[1].set_cell(2, 2, CellValue::Text("beside".into()));
        book.sheets[1]
            .cells
            .get_mut(&CellRef::new(2, 1))
            .unwrap()
            .format
            .bold = true;
        book.sheets[0].set_cell(2, 0, CellValue::Text("A".into()));
        book.refresh_pivot(id).unwrap();
        assert_eq!(book.pivot_tables[0].output_rows, 1);
        let summary = &book.sheets[1];
        assert!(matches!(
            summary.get_cell(1, 1).unwrap().value,
            CellValue::Number(14.)
        ));
        assert!(summary.get_cell(2, 0).is_none());
        assert!(summary.get_cell(2, 1).unwrap().format.bold);
        assert!(matches!(
            summary.get_cell(2, 1).unwrap().value,
            CellValue::Empty
        ));
        assert!(
            matches!(&summary.get_cell(2,2).unwrap().value, CellValue::Text(t) if t == "beside")
        );

        book.sheets[1].set_formula(2, 0, "=1+2".into());
        book.sheets[0].set_cell(2, 0, CellValue::Text("B".into()));
        let before = serde_json::json!(book);
        assert!(book.refresh_pivot(id).is_err());
        assert_eq!(serde_json::json!(book), before);

        book.sheets[0].set_cell(1, 0, CellValue::Empty);
        book.sheets[0].set_cell(2, 0, CellValue::Empty);
        book.refresh_pivot(id).unwrap();
        assert_eq!(book.pivot_tables[0].output_rows, 0);
        assert!(book.sheets[1].get_cell(1, 0).is_none());
        assert!(book.sheets[1].get_cell(2, 0).unwrap().formula.is_some());
    }

    #[test]
    fn pivot_ranges_follow_source_and_target_and_reject_destructive_edits_atomically() {
        let mut book = example();
        let source = book.sheets[0].id;
        let target = book.sheets[1].id;
        assert!(book.apply_axis_edit(source, AxisEdit::insert(SheetAxis::Row, 0, 1)));
        assert!(book.apply_axis_edit(source, AxisEdit::insert(SheetAxis::Column, 1, 2)));
        assert!(book.apply_axis_edit(target, AxisEdit::insert(SheetAxis::Row, 0, 2)));
        assert!(book.apply_axis_edit(target, AxisEdit::insert(SheetAxis::Column, 0, 1)));
        let p = &book.pivot_tables[0];
        assert_eq!(p.target, CellRef::new(3, 1));
        assert_eq!(p.source_start, CellRef::new(2, 0));
        assert_eq!(p.source_end, CellRef::new(3, 3));
        assert_eq!((p.row_field_col, p.value_field_col), (0, 3));
        let id = p.id;
        let before = serde_json::json!(book);
        assert!(!book.apply_axis_edit(source, AxisEdit::delete(SheetAxis::Column, 3, 1)));
        assert!(!book.apply_axis_edit(source, AxisEdit::delete(SheetAxis::Row, 2, 2)));
        assert!(!book.apply_axis_edit(source, AxisEdit::delete(SheetAxis::Row, 1, 1)));
        assert!(!book.apply_axis_edit(target, AxisEdit::insert(SheetAxis::Row, 4, 1)));
        assert!(!book.apply_axis_edit(target, AxisEdit::delete(SheetAxis::Column, 1, 1)));
        assert_eq!(serde_json::json!(book), before);
        assert!(book.apply_axis_edit(source, AxisEdit::delete(SheetAxis::Row, 2, 1)));
        book.refresh_pivot(id).unwrap();
        assert!(
            matches!(&book.sheets[1].get_cell(3,1).unwrap().value, CellValue::Text(s) if s == "B")
        );
        assert_eq!(book.pivot_tables[0].output_rows, 1);
    }

    #[test]
    fn replacing_literals_and_formulas_keeps_only_the_current_inputs() {
        let mut sheet = Sheet::new("Inputs".into());
        sheet.set_formula(0, 0, "=2+3".into());
        sheet.set_cell(0, 0, CellValue::Number(99.));
        sheet.recalculate();
        assert!(matches!(
            sheet.get_cell(0, 0).unwrap().value,
            CellValue::Number(99.)
        ));
        assert!(sheet.get_cell(0, 0).unwrap().formula.is_none());
        sheet.set_formula(0, 0, "=6+7".into());
        assert!(matches!(
            sheet.get_cell(0, 0).unwrap().value,
            CellValue::Empty
        ));
        sheet.set_cell(0, 0, CellValue::Number(17.));
        sheet.import_formula(0, 0, "=6+7".into());
        assert!(matches!(
            sheet.get_cell(0, 0).unwrap().value,
            CellValue::Number(17.)
        ));
        sheet.recalculate();
        assert!(matches!(
            sheet.get_cell(0, 0).unwrap().value,
            CellValue::Number(13.)
        ));
    }
}
