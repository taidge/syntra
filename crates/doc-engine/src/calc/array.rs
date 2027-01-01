//! Fixed rectangular array formulas. Only the top-left cell owns the expression.
//! Relative member offsets survive moves of a whole rectangle.
use super::*;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArrayFormula {
    Anchor {
        rows: u32,
        cols: u32,
    },
    /// Computed caches. Native documents persist only the source expression.
    #[serde(skip)]
    Dynamic {
        rows: u32,
        cols: u32,
    },
    #[serde(skip)]
    Spill,
    Member {
        row: u32,
        col: u32,
    },
}

impl ArrayFormula {
    pub fn end(self, start: &CellRef) -> Option<CellRef> {
        let (Self::Anchor { rows, cols } | Self::Dynamic { rows, cols }) = self else {
            return None;
        };
        let row = start.row.checked_add(rows.checked_sub(1)?)?;
        let col = start.col.checked_add(cols.checked_sub(1)?)?;
        (row < CellRef::WORKSHEET_ROWS
            && col < CellRef::WORKSHEET_COLUMNS
            && u64::from(rows) * u64::from(cols) <= MAX_RANGE_CELLS)
            .then(|| CellRef::new(row, col))
    }

    /// Whole-array moves and removals are legal, splitting an output is not.
    pub fn permits(self, start: &CellRef, edit: AxisEdit) -> bool {
        if !edit.valid() {
            return false;
        }
        let Some(end) = self.end(start) else {
            return false;
        };
        let (axis, at, last) = edit.interval();
        let low = axis.index(start.row, start.col);
        let high = axis.index(end.row, end.col);
        if edit.is_delete() {
            last < low || at > high || (at <= low && last >= high)
        } else {
            at <= low || at > high
        }
    }

    fn source(self, point: &CellRef) -> Option<(CellRef, (u32, u32))> {
        let (row, col) = match self {
            Self::Dynamic { .. } | Self::Spill => return None,
            Self::Anchor { .. } => (0, 0),
            Self::Member { row, col } => (row, col),
        };
        Some((
            CellRef::new(point.row.checked_sub(row)?, point.col.checked_sub(col)?),
            (row, col),
        ))
    }
}

pub(super) fn validate(cells: &HashMap<CellRef, Cell>) -> Result<(), String> {
    let mut required = 0u64;
    let mut actual = 0u64;
    for (point, cell) in cells {
        let Some(array) = cell.array else { continue };
        let valid = match array {
            ArrayFormula::Dynamic { .. } | ArrayFormula::Spill => continue,
            ArrayFormula::Anchor { rows, cols } => {
                required += u64::from(rows) * u64::from(cols);
                array.end(point).is_some()
                    && cell
                        .formula
                        .as_deref()
                        .is_some_and(|s| !formula_body(s).is_empty())
            }
            ArrayFormula::Member { row, col } => {
                (row, col) != (0, 0)
                    && cell.formula.is_none()
                    && matches!(array.source(point).and_then(|(p,_)|cells.get(&p)?.array),
                    Some(ArrayFormula::Anchor{rows,cols}) if row<rows && col<cols)
            }
        };
        actual += 1;
        if !valid || !cell.text_runs.is_empty() {
            return Err(format!("Invalid array formula at {}", point.to_a1()));
        }
    }
    // Each coordinate can be owned by at most one anchor. Equality also
    // rules out holes and overlaps without walking every declared rectangle.
    if required != actual {
        return Err("Incomplete or overlapping array formula".into());
    }
    Ok(())
}

impl Sheet {
    /// Import a dynamic result without promoting cached member values to
    /// constants. Reuse fixed rectangle validation, including overlap checks.
    pub fn attach_spill_cache(&mut self, first: &CellRef, last: &CellRef) -> Result<(), String> {
        self.attach_array(first, last)?;
        for r in first.row..=last.row {
            for c in first.col..=last.col {
                let cell = self.cells.get_mut(&CellRef::new(r, c)).unwrap();
                cell.array = Some(if (r, c) == (first.row, first.col) {
                    ArrayFormula::Dynamic {
                        rows: last.row - first.row + 1,
                        cols: last.col - first.col + 1,
                    }
                } else {
                    ArrayFormula::Spill
                });
            }
        }
        Ok(())
    }

    pub fn validate_arrays(&self) -> Result<(), String> {
        validate(&self.cells)
    }

    pub fn attach_array(&mut self, first: &CellRef, last: &CellRef) -> Result<(), String> {
        let invalid = || format!("Invalid array range at {}", first.to_a1());
        let rows = last
            .row
            .checked_sub(first.row)
            .and_then(|n| n.checked_add(1))
            .ok_or_else(invalid)?;
        let cols = last
            .col
            .checked_sub(first.col)
            .and_then(|n| n.checked_add(1))
            .ok_or_else(invalid)?;
        let anchor = ArrayFormula::Anchor { rows, cols };
        if anchor.end(first).is_none()
            || !self.cells.get(first).is_some_and(|c| c.formula.is_some())
        {
            return Err(invalid());
        }
        let entries = || (0..rows).flat_map(|row| (0..cols).map(move |col| (row, col)));
        for (row, col) in entries() {
            if self
                .get_cell(first.row + row, first.col + col)
                .is_some_and(|c| {
                    c.array.is_some()
                        || !c.text_runs.is_empty()
                        || ((row, col) != (0, 0) && c.formula.is_some())
                })
            {
                return Err(format!(
                    "Overlapping array formula at {}",
                    CellRef::new(first.row + row, first.col + col).to_a1()
                ));
            }
        }
        for (row, col) in entries() {
            let cell = self.cell_mut_or_default(first.row + row, first.col + col);
            cell.array = Some(if (row, col) == (0, 0) {
                anchor
            } else {
                ArrayFormula::Member { row, col }
            });
        }
        Ok(())
    }
}

impl FormulaEvaluator<'_> {
    pub(super) fn array_cell(&self, point: &CellRef, array: ArrayFormula) -> CellValue {
        let Some((source, offset)) = array.source(point) else {
            return CellValue::Error("#REF!".into());
        };
        let Some(cell) = self.view.sheets[self.index].cells.get(&source) else {
            return CellValue::Error("#REF!".into());
        };
        match (cell.array, cell.formula.as_deref()) {
            (Some(ArrayFormula::Anchor { rows, cols }), Some(formula))
                if offset.0 < rows && offset.1 < cols =>
            {
                Self {
                    position: Some(offset),
                    ..*self
                }
                .evaluate_formula(formula)
            }
            _ => CellValue::Error("#REF!".into()),
        }
    }

    pub(super) fn array_reference(&self, arg: &Expr, (row, col): (u32, u32)) -> CellValue {
        let (sheet, start, end) = match self.range_argument(arg, "array") {
            Ok(range) => range,
            Err(error) => return error,
        };
        let axis = |a: u32, b: u32, index: u32| {
            if a == b {
                Some(a)
            } else if index <= a.abs_diff(b) {
                Some(a.min(b) + index)
            } else {
                None
            }
        };
        match (axis(start.row, end.row, row), axis(start.col, end.col, col)) {
            (Some(r), Some(c)) => sheet.resolve_cell(&CellRef::new(r, c)),
            _ => CellValue::Error("#N/A".into()),
        }
    }

    // Bounds for elementwise operations in an aggregate. Scalar arguments
    // broadcast, but a nested aggregate consumes its own ranges exactly once.
    pub(super) fn array_extent(&self, expr: &Expr, last: &mut CellRef) {
        match expr {
            Expr::Range(..) | Expr::Name(..) | Expr::Spill(_) => {
                if let Ok((_, a, b)) = self.range_argument(expr, "array") {
                    last.row = last.row.max(a.row.abs_diff(b.row));
                    last.col = last.col.max(a.col.abs_diff(b.col));
                }
            }
            Expr::UnaryMinus(e) => self.array_extent(e, last),
            Expr::BinaryOp(l, _, r) => {
                self.array_extent(l, last);
                self.array_extent(r, last);
            }
            Expr::FunctionCall(f, args) if !f.aggregate() => {
                for (i, arg) in args.iter().enumerate() {
                    if matches!(
                        (f, i),
                        (Builtin::VLookup, 1)
                            | (Builtin::CountIf | Builtin::SumIf, 0)
                            | (Builtin::SumIf, 2)
                    ) {
                        continue;
                    }
                    self.array_extent(arg, last)
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn array_context_does_not_leak_to_precedents_and_moves_as_a_unit() {
        let mut book = Workbook::new("matrix".into());
        let id = book.sheets[0].id;
        let data = book.add_sheet("Data".into());
        data.set_cell(0, 0, CellValue::Number(2.));
        data.set_cell(1, 0, CellValue::Number(4.));
        data.set_formula(0, 1, "=SUM(A1:A2)".into());
        let s = &mut book.sheets[0];
        s.set_formula(1, 1, "=Data!A1:A2*Data!B1".into());
        s.attach_array(&CellRef::new(1, 1), &CellRef::new(2, 1))
            .unwrap();
        s.set_formula(0, 0, "=B3+1".into());
        book.recalculate();
        assert!(matches!(
            book.sheets[0].get_cell(0, 0).unwrap().value,
            CellValue::Number(25.)
        ));
        for edit in [
            AxisEdit::insert(SheetAxis::Row, 2, 1),
            AxisEdit::delete(SheetAxis::Row, 1, 1),
        ] {
            assert!(book.edit_sheet(id, SheetEdit::Axis(edit)).is_err());
        }
        book.edit_sheet(id, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 2)))
            .unwrap();
        book.sheets[1].set_cell(0, 0, CellValue::Number(3.));
        book.recalculate();
        assert!(matches!(
            book.sheets[0].get_cell(0, 0).unwrap().value,
            CellValue::Number(29.)
        ));
        book.sheets[0].validate_arrays().unwrap();
        book.edit_sheet(id, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 3, 2)))
            .unwrap();
        book.sheets[0].validate_arrays().unwrap();
        assert_eq!(book.sheets[0].cells.len(), 1);
    }
}
