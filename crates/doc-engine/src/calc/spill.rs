//! Dynamic formula outputs belong to the calculation pass. The only editable
//! owner is the anchor, so shrinking a spill never deletes an input.
use super::*;

pub fn is_sequence_formula(formula: &str) -> bool {
    formula_body(formula)
        .split_once('(')
        .is_some_and(|(name, _)| {
            let name = name.trim();
            name.eq_ignore_ascii_case("SEQUENCE") || name.eq_ignore_ascii_case("_xlfn.SEQUENCE")
        })
        && matches!(
            cached_formula(formula_body(formula)).as_deref(),
            Ok(Expr::FunctionCall(Builtin::Sequence, _))
        )
}

/// Strip derived state, retaining layout and user comments under a spill.
pub(super) fn clear_cell(cell: &mut Cell) -> bool {
    match cell.array {
        Some(ArrayFormula::Dynamic { .. }) => cell.array = None,
        Some(ArrayFormula::Spill) => {
            cell.array = None;
            cell.value = CellValue::Empty;
            return cell.comment.is_some() || cell.format != CellFormat::default();
        }
        _ => {}
    }
    true
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Sequence {
    rows: u32,
    cols: u32,
    start: f64,
    step: f64,
}

impl Sequence {
    pub(super) fn count(self) -> usize {
        self.rows as usize * self.cols as usize
    }
    pub(super) fn element(self, index: usize) -> CellValue {
        let n = self.start + self.step * index as f64;
        if n.is_finite() {
            CellValue::Number(n)
        } else {
            CellValue::Error("#NUM!".into())
        }
    }
}

impl FormulaEvaluator<'_> {
    pub(super) fn sequence(&self, args: &[Expr]) -> Result<Sequence, CellValue> {
        let mut numbers = [1.; 4];
        for (arg, number) in args.iter().zip(&mut numbers) {
            let value = self.eval_expr(arg);
            if matches!(value, CellValue::Error(_)) {
                return Err(value);
            }
            *number = value
                .as_number()
                .filter(|v| v.is_finite())
                .ok_or_else(|| CellValue::Error("#VALUE!".into()))?;
        }
        let [rows, cols, start, step] = numbers;
        if rows < 0. || cols < 0. {
            return Err(CellValue::Error("#VALUE!".into()));
        }
        if rows < 1. || cols < 1. {
            return Err(CellValue::Error("#CALC!".into()));
        }
        let (rows, cols) = (rows as u32, cols as u32);
        if u64::from(rows) * u64::from(cols) > MAX_RANGE_CELLS {
            return Err(budget_error());
        }
        Ok(Sequence {
            rows,
            cols,
            start,
            step,
        })
    }

    pub(super) fn sequence_element(&self, args: &[Expr]) -> CellValue {
        let sequence = match self.sequence(args) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let (row, col) = self.position.unwrap_or_default();
        if row >= sequence.rows || col >= sequence.cols {
            return CellValue::Error("#N/A".into());
        }
        sequence.element((row * sequence.cols + col) as usize)
    }
}

fn populate(
    sheet: &mut Sheet,
    first: &CellRef,
    seq: Sequence,
    remaining: &mut usize,
) -> Result<(), CellValue> {
    let marker = ArrayFormula::Dynamic {
        rows: seq.rows,
        cols: seq.cols,
    };
    let blocked = || CellValue::Error("#SPILL!".into());
    let last = marker.end(first).ok_or_else(blocked)?;
    if !charge_calculation(seq.count().saturating_add(sheet.merged_cells.len()))
        || seq.count() > *remaining
    {
        return Err(budget_error());
    }
    if sheet.merged_cells.iter().any(|m| {
        m.start.row <= last.row
            && m.end.row >= first.row
            && m.start.col <= last.col
            && m.end.col >= first.col
    }) {
        return Err(blocked());
    }
    let point = |index: usize| {
        CellRef::new(
            first.row + index as u32 / seq.cols,
            first.col + index as u32 % seq.cols,
        )
    };
    // Validate the entire rectangle before writing the first computed member.
    if (1..seq.count()).any(|i| {
        sheet.cells.get(&point(i)).is_some_and(|c| {
            c.formula.is_some() || c.array.is_some() || !matches!(c.value, CellValue::Empty)
        })
    }) {
        return Err(blocked());
    }
    *remaining -= seq.count();
    for i in 0..seq.count() {
        let p = point(i);
        let cell = sheet.cell_mut_or_default(p.row, p.col);
        cell.value = seq.element(i);
        cell.array = Some(if i == 0 { marker } else { ArrayFormula::Spill });
    }
    Ok(())
}

fn reset_memo() {
    EVALUATION.with(|slot| {
        if let Some(pass) = slot.borrow_mut().as_mut() {
            pass.scheduled.clear();
            pass.values.clear();
            pass.memo_bytes = 0;
        }
    });
}

pub(super) fn project(sheets: &mut [Sheet], ranges: &[NamedRange], date1904: bool) {
    let mut anchors = Vec::new();
    for (si, sheet) in sheets.iter_mut().enumerate() {
        sheet.cells.retain(|point, cell| {
            if !clear_cell(cell) {
                return false;
            }
            if cell.array.is_none()
                && let Some(text) = cell.formula.as_deref()
                && is_sequence_formula(text)
            {
                anchors.push((
                    si,
                    point.clone(),
                    cached_formula(formula_body(text)).unwrap(),
                ));
            }
            true
        });
    }
    if anchors.is_empty() {
        return;
    }
    anchors.sort_unstable_by_key(|(si, p, _)| (*si, p.row, p.col));
    // A dimension or step may itself depend on a spill on another sheet.
    // Retry only while its plan changes, sharing the pass's calculation budget.
    let mut previous = Vec::new();
    for round in 0..=8 {
        let view = WorkbookView::with_names(sheets, ranges, date1904);
        let plans: Vec<_> = anchors
            .iter()
            .map(|(si, _, expr)| {
                let Expr::FunctionCall(_, args) = expr.as_ref() else {
                    unreachable!()
                };
                view.at(*si).sequence(args).map_err(|error| match error {
                    CellValue::Error(message) => message,
                    _ => unreachable!(),
                })
            })
            .collect();
        reset_memo();
        if plans == previous {
            return;
        }
        if round > 0 {
            for sheet in &mut *sheets {
                sheet.cells.retain(|_, c| clear_cell(c));
            }
        }
        let mut remaining = MAX_RANGE_CELLS as usize;
        for (index, ((si, first, _), plan)) in anchors.iter().zip(&plans).enumerate() {
            let sheet = &mut sheets[*si];
            let result = match plan {
                _ if round == 8 && previous.get(index) != Some(plan) => {
                    Err(CellValue::Error("#CIRC!".into()))
                }
                Ok(seq) => populate(sheet, first, *seq, &mut remaining),
                Err(error) => Err(CellValue::Error(error.clone())),
            };
            if let Err(error) = result {
                let anchor = sheet.cells.get_mut(first).unwrap();
                anchor.array = Some(ArrayFormula::Dynamic { rows: 1, cols: 1 });
                anchor.value = error;
            }
        }
        previous = plans;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spill_references_resize_across_sheets_and_recover_without_cached_constants() {
        let mut book = Workbook::new("Live".into());
        book.sheets[0].set_formula(0, 0, "=SUM('Q1 Data'!B2#)".into());
        let data = book.add_sheet("Q1 Data".into());
        data.set_cell(0, 0, CellValue::Number(2.));
        data.set_formula(1, 1, "=SEQUENCE(A1,2,5,-2)".into());
        data.set_formula(8, 0, "=SUM(SEQUENCE(,3,,2))".into());
        data.set_comment(3, 2, "Lee".into(), "Keep".into());
        book.recalculate();
        assert!(matches!(
            book.sheets[0].get_cell(0, 0).unwrap().value,
            CellValue::Number(8.)
        ));
        assert!(matches!(
            book.sheets[1].get_cell(8, 0).unwrap().value,
            CellValue::Number(9.)
        ));
        book.sheets[1].set_cell(0, 0, CellValue::Number(4.));
        book.recalculate();
        assert!(matches!(
            book.sheets[0].get_cell(0, 0).unwrap().value,
            CellValue::Number(-16.)
        ));
        assert!(matches!(
            book.sheets[1].get_cell(4, 2).unwrap().value,
            CellValue::Number(-9.)
        ));
        let mut restored: Workbook = serde_json::from_value(serde_json::json!(book)).unwrap();
        assert!(restored.sheets[1].get_cell(4, 2).is_none());
        restored.sheets[1].set_cell(4, 2, CellValue::Text("block".into()));
        restored.recalculate();
        for (si, r, c) in [(0, 0, 0), (1, 1, 1)] {
            assert!(
                matches!(&restored.sheets[si].get_cell(r,c).unwrap().value,CellValue::Error(e) if e=="#SPILL!")
            );
        }
        assert!(restored.sheets[1].get_cell(1, 2).is_none());
        restored.sheets[1].set_cell(4, 2, CellValue::Empty);
        restored.recalculate();
        assert!(matches!(
            restored.sheets[1].get_cell(4, 2).unwrap().value,
            CellValue::Number(-9.)
        ));
        restored.sheets[1].set_cell(0, 0, CellValue::Number(1.));
        restored.recalculate();
        assert_eq!(
            restored.sheets[1]
                .get_cell(3, 2)
                .unwrap()
                .note()
                .map(|note| note.text.as_str()),
            Some("Keep")
        );
        assert!(restored.sheets[1].get_cell(4, 2).is_none());
        assert!(matches!(
            restored.sheets[0].get_cell(0, 0).unwrap().value,
            CellValue::Number(8.)
        ));
    }

    #[test]
    fn sequence_respects_merges_bounds_fixed_matrices_and_budgets() {
        let mut sheet = Sheet::new("Source".into());
        sheet.merged_cells.push(MergedRange {
            start: CellRef::new(1, 0),
            end: CellRef::new(1, 1),
        });
        sheet.set_formula(0, 0, "=SEQUENCE(3)".into());
        sheet.set_formula(0, 3, "=SEQUENCE(100000,100000)".into());
        sheet.set_formula(0, 4, "=SEQUENCE(0)".into());
        sheet.set_formula(0, 5, "=SEQUENCE(3)".into());
        sheet.set_formula(2, 5, "=7".into());
        sheet
            .attach_array(&CellRef::new(2, 5), &CellRef::new(3, 5))
            .unwrap();
        let end = CellRef::WORKSHEET_COLUMNS - 1;
        sheet.set_formula(0, end, "=SEQUENCE(1,2)".into());
        sheet.recalculate();
        for (col, expected) in [
            (0, "#SPILL!"),
            (3, "Calculation budget exceeded"),
            (4, "#CALC!"),
            (5, "#SPILL!"),
            (end, "#SPILL!"),
        ] {
            assert!(
                matches!(&sheet.get_cell(0,col).unwrap().value,CellValue::Error(e) if e==expected),
                "{col}"
            );
        }
        assert!(matches!(
            sheet.get_cell(3, 5).unwrap().value,
            CellValue::Number(7.)
        ));
        assert_eq!(sheet.cells.len(), 7);
    }
}
