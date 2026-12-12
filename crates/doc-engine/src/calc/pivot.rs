//! Materialized, two-column pivot summaries. Source and target addresses are
//! the first data rows. Their headings live immediately above those addresses.
use super::*;

// Distinguish a previously untracked output from an explicitly empty one.
// Infer ownership while loading, before edits can change the source groups.
impl<'de> Deserialize<'de> for Workbook {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct StoredPivot {
            output_rows: Option<u32>,
            #[serde(flatten)]
            pivot: PivotTable,
        }
        #[derive(Deserialize)]
        struct StoredWorkbook {
            id: Uuid,
            title: String,
            sheets: Vec<Sheet>,
            #[serde(default)]
            named_ranges: Vec<NamedRange>,
            #[serde(default)]
            pivot_tables: Vec<StoredPivot>,
            metadata: WorkbookMetadata,
        }
        let saved = StoredWorkbook::deserialize(deserializer)?;
        // Bound total legacy work, including repeated sparse source ranges.
        let mut remaining = CellRef::WORKSHEET_ROWS;
        let pivot_tables = saved
            .pivot_tables
            .into_iter()
            .map(|stored| {
                let mut pivot = stored.pivot;
                if let Some(rows) = stored.output_rows {
                    pivot.output_rows = rows;
                } else {
                    pivot.recover_output(&saved.sheets, &mut remaining);
                }
                pivot
            })
            .collect();
        Ok(Self {
            id: saved.id,
            title: saved.title,
            sheets: saved.sheets,
            named_ranges: saved.named_ranges,
            pivot_tables,
            metadata: saved.metadata,
        })
    }
}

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
    fn recover_output(&mut self, sheets: &[Sheet], remaining: &mut u32) {
        let Some(rows) = self
            .source_end
            .row
            .checked_sub(self.source_start.row)
            .and_then(|n| n.checked_add(1))
            .filter(|n| *n <= *remaining)
        else {
            return;
        };
        *remaining -= rows;
        let Some(source) = sheets.iter().find(|s| s.id == self.source_sheet_id) else {
            return;
        };
        let Some(target) = sheets.iter().find(|s| s.id == self.target_sheet_id) else {
            return;
        };
        let CellRef { mut row, col } = self.target;
        if row >= CellRef::WORKSHEET_ROWS || col >= CellRef::WORKSHEET_COLUMNS - 1 {
            return;
        }
        let literal = |row, col| {
            target
                .get_cell(row, col)
                .filter(|cell| cell.formula.is_none())
                .map(|cell| &cell.value)
        };
        // Early editor summaries pointed at their headings rather than their first group.
        if row == 0
            && matches!(literal(row, col), Some(CellValue::Text(s)) if s == "Group")
            && matches!(literal(row, col + 1), Some(CellValue::Text(s)) if s == "Sum")
        {
            row += 1;
        }
        let mut candidate = self.clone();
        if row != self.target.row
            && self.source_start.row < self.source_end.row
            && matches!(source.get_cell(self.source_start.row, self.value_field_col).map(|c| &c.value),
                        Some(CellValue::Text(value)) if value.parse::<f64>().is_err())
        {
            candidate.source_start.row += 1;
        }
        let Ok(expected) = candidate.aggregate(source) else {
            return;
        };
        // Never walk into neighbouring data just because it looks like another summary row.
        // An ambiguous range stays unowned and must pass the normal collision check.
        for (offset, (key, total)) in expected.iter().enumerate() {
            let r = row + offset as u32;
            if !matches!(literal(r, col), Some(CellValue::Text(s)) if s == key)
                || !matches!(literal(r, col + 1), Some(CellValue::Number(n)) if n == total)
            {
                return;
            }
        }
        self.source_start = candidate.source_start;
        self.target.row = row;
        self.output_rows = expected.len() as u32;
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
            output_rows: 0,
        };
        let result = pivot.aggregate(source)?;
        pivot.write_result(&mut target, result)?;
        Ok((pivot, target))
    }

    fn aggregate(&self, source: &Sheet) -> Result<Vec<(String, f64)>, String> {
        if self.source_start.row > self.source_end.row
            || self.source_end.row >= 1_048_576
            || self.source_start.col > self.source_end.col
            || self.source_end.col >= 16_384
            || self.row_field_col < self.source_start.col
            || self.row_field_col > self.source_end.col
            || self.value_field_col < self.source_start.col
            || self.value_field_col > self.source_end.col
        {
            return Err("Invalid pivot source bounds or fields".into());
        }
        let mut groups: std::collections::BTreeMap<String, (f64, u64, u64)> =
            std::collections::BTreeMap::new();
        for row in self.source_start.row..=self.source_end.row {
            let key = source
                .get_cell(row, self.row_field_col)
                .map(|cell| cell_value_text(&cell.value))
                .unwrap_or_default();
            if key.is_empty() {
                continue;
            }
            let cell = source.get_cell(row, self.value_field_col).map(|c| &c.value);
            let entry = groups.entry(key).or_default();
            let number = match cell {
                Some(CellValue::Number(value)) => Some(*value),
                // Preserve Calc's existing sum semantics for numeric text.
                Some(CellValue::Text(text)) if self.aggregation == PivotAggregation::Sum => {
                    text.parse().ok()
                }
                _ => None,
            };
            if let Some(value) = number.filter(|value| value.is_finite()) {
                entry.0 += value;
                entry.1 += 1;
            }
            if cell.is_some_and(|v| !matches!(v, CellValue::Empty)) {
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

    fn write_result(
        &mut self,
        target: &mut Sheet,
        values: Vec<(String, f64)>,
    ) -> Result<(), String> {
        let rows = values.len() as u32;
        let CellRef { row, col } = self.target;
        let extent = rows.max(self.output_rows);
        if row
            .checked_add(extent)
            .is_none_or(|end| end > CellRef::WORKSHEET_ROWS)
            || col >= CellRef::WORKSHEET_COLUMNS - 1
        {
            return Err("Pivot output exceeds worksheet bounds".into());
        }
        if self.source_sheet_id == target.id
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
                if target.get_cell(r, c).is_some_and(|cell| {
                    cell.formula.is_some() || !matches!(cell.value, CellValue::Empty)
                }) {
                    return Err("Pivot output would overwrite existing data".into());
                }
            }
        }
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

fn cell_value_text(value: &CellValue) -> String {
    match value {
        CellValue::Empty => String::new(),
        CellValue::Text(value) | CellValue::Date(value) | CellValue::Error(value) => value.clone(),
        CellValue::Number(value) => value.to_string(),
        CellValue::Boolean(value) => value.to_string(),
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
    fn legacy_outputs_are_recovered_before_source_edits_without_claiming_neighbours() {
        let mut book = example();
        book.sheets[1].set_cell(3, 0, CellValue::Text("Other".into()));
        book.sheets[1].set_cell(3, 1, CellValue::Number(7.));
        let mut saved = serde_json::json!(book);
        let pivot = saved["pivot_tables"][0].as_object_mut().unwrap();
        pivot.remove("output_rows");
        // Early editor snapshots pointed at the headers of both ranges.
        pivot["target"]["row"] = 0.into();
        pivot["source_start"]["row"] = 0.into();
        let mut restored: Workbook = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.pivot_tables[0].output_rows, 2);
        assert_eq!(restored.pivot_tables[0].source_start.row, 1);
        assert_eq!(restored.pivot_tables[0].target.row, 1);
        restored.sheets[0].set_cell(2, 0, CellValue::Text("A".into()));
        restored.refresh_pivot(book.pivot_tables[0].id).unwrap();
        assert!(restored.sheets[1].get_cell(2, 0).is_none());
        assert!(matches!(&restored.sheets[1].get_cell(3, 0).unwrap().value,
            CellValue::Text(key) if key == "Other"));
    }

    #[test]
    fn explicit_zero_and_unverifiable_legacy_outputs_cannot_overwrite_data() {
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
        saved["sheets"][1]["cells"][3][1]["formula"] = "=7".into();
        let mut restored: Workbook = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.pivot_tables[0].output_rows, 0);
        assert!(restored.refresh_pivot(id).is_err());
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
