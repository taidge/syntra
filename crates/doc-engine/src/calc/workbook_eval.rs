use super::{
    CalculationStats, CellRef, CellValue, EVALUATION, EvaluationScope, Expr, FormulaReference,
    Sheet, cached_formula, formula_body,
};
use std::collections::HashMap;

pub(super) type CellKey = (usize, u32, u32);

pub(super) struct WorkbookView<'a> {
    pub(super) sheets: &'a [Sheet],
    names: HashMap<String, usize>,
}

#[derive(Clone, Copy)]
pub(super) struct FormulaEvaluator<'a> {
    pub(super) view: &'a WorkbookView<'a>,
    pub(super) index: usize,
}

impl<'a> WorkbookView<'a> {
    pub(super) fn new(sheets: &'a [Sheet]) -> Self {
        let mut names = HashMap::with_capacity(sheets.len());
        for (index, sheet) in sheets.iter().enumerate() {
            names.entry(sheet.name.to_lowercase()).or_insert(index);
        }
        Self { sheets, names }
    }

    pub(super) fn at(&self, index: usize) -> FormulaEvaluator<'_> {
        FormulaEvaluator { view: self, index }
    }

    fn evaluate_targets(&self, targets: &[(usize, CellRef)]) -> Vec<CellValue> {
        targets
            .iter()
            .map(|(index, target)| {
                if *index < self.sheets.len() {
                    self.at(*index).resolve_cell(target)
                } else {
                    ref_error()
                }
            })
            .collect()
    }
}

impl FormulaEvaluator<'_> {
    pub(super) fn resolve_cell(&self, target: &CellRef) -> CellValue {
        // A cell reached through IF, IFERROR, or a lookup can start another
        // long arithmetic chain. Plan it only when that branch is actually read.
        let target_key = (self.index, target.row, target.col);
        let pending = self.view.sheets[self.index]
            .cells
            .get(target)
            .is_some_and(|c| c.formula.is_some())
            && EVALUATION.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .is_some_and(|p| !p.stats.budget_exceeded && !p.scheduled.contains(&target_key))
            });
        if pending {
            let mut stack = vec![(target_key, false)];
            while let Some((key @ (sheet, row, col), ready)) = stack.pop() {
                let cell = CellRef::new(row, col);
                let evaluator = self.view.at(sheet);
                if ready {
                    let value = evaluator.resolve_cell_direct(&cell);
                    if key == target_key {
                        return value;
                    }
                    continue;
                }
                let fresh = EVALUATION.with(|slot| {
                    slot.borrow_mut()
                        .as_mut()
                        .is_some_and(|p| p.scheduled.insert(key))
                });
                if !fresh {
                    continue;
                }
                if let Some(formula) = self.view.sheets[sheet]
                    .cells
                    .get(&cell)
                    .and_then(|c| c.formula.as_deref())
                    && let Ok(expr) = cached_formula(formula_body(formula))
                {
                    stack.push((key, true));
                    evaluator.schedule_dependencies(&expr, &mut stack);
                }
            }
        }
        self.resolve_cell_direct(target)
    }

    pub(super) fn on_sheet(&self, name: Option<&str>) -> Result<Self, CellValue> {
        match name {
            None => Ok(*self),
            Some(name) => self
                .view
                .names
                .get(&name.to_lowercase())
                .map(|&index| self.view.at(index))
                .ok_or_else(ref_error),
        }
    }

    // An unqualified range end inherits the start worksheet. A rectangular
    // reference cannot span sheets; 3-D ranges have different semantics.
    pub(super) fn range_sheet(
        &self,
        start: &FormulaReference,
        end: &FormulaReference,
    ) -> Result<Self, CellValue> {
        let first = self.on_sheet(start.sheet.as_deref())?;
        let last = first.on_sheet(end.sheet.as_deref())?;
        if first.index == last.index {
            Ok(first)
        } else {
            Err(ref_error())
        }
    }

    pub(super) fn range_argument<'b>(
        &self,
        expr: &'b Expr,
        label: &str,
    ) -> Result<(Self, &'b CellRef, &'b CellRef), CellValue> {
        match expr {
            Expr::Range(start, end) => Ok((self.range_sheet(start, end)?, &start.cell, &end.cell)),
            Expr::CellRef(reference) => Ok((
                self.on_sheet(reference.sheet.as_deref())?,
                &reference.cell,
                &reference.cell,
            )),
            Expr::RefError => Err(ref_error()),
            _ => Err(CellValue::Error(format!(
                "{label} argument must be a range"
            ))),
        }
    }

    fn schedule_formula(&self, cell: &CellRef, stack: &mut Vec<(CellKey, bool)>) {
        if self.view.sheets[self.index]
            .cells
            .get(cell)
            .is_some_and(|c| c.formula.is_some())
        {
            stack.push(((self.index, cell.row, cell.col), false));
        }
    }

    fn schedule_dependencies(&self, expr: &Expr, stack: &mut Vec<(CellKey, bool)>) {
        match expr {
            Expr::CellRef(reference) => {
                if let Ok(sheet) = self.on_sheet(reference.sheet.as_deref()) {
                    sheet.schedule_formula(&reference.cell, stack);
                }
            }
            Expr::UnaryMinus(arg) => self.schedule_dependencies(arg, stack),
            Expr::BinaryOp(lhs, _, rhs) => {
                self.schedule_dependencies(lhs, stack);
                // The right operand is evaluated only if the left succeeds.
                // Its single-cell dependency still permits iterative ordering of
                // common arithmetic chains when the left operand is a constant.
                if matches!(
                    lhs.as_ref(),
                    Expr::Number(_) | Expr::Bool(_) | Expr::StringLit(_)
                ) {
                    self.schedule_dependencies(rhs, stack);
                }
            }
            Expr::FunctionCall(name, args) => {
                // Numeric aggregates read all arguments. Other functions may
                // skip arguments or select only part of a range. Their selected
                // dependencies enter this planner through resolve_cell at runtime.
                if matches!(
                    name.as_str(),
                    "SUM" | "AVG" | "AVERAGE" | "COUNT" | "COUNTA" | "MIN" | "MAX"
                ) {
                    for arg in args {
                        if let Expr::Range(start, end) = arg {
                            if let Ok(sheet) = self.range_sheet(start, end) {
                                for cell in Sheet::expand_range(&start.cell, &end.cell) {
                                    sheet.schedule_formula(&cell, stack);
                                }
                            }
                        } else {
                            self.schedule_dependencies(arg, stack);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn ref_error() -> CellValue {
    CellValue::Error("#REF!".into())
}

/// Calculate the given worksheet indices and cell addresses in input order.
/// Shares parsing, memoized values, cycle detection and limits for this call.
/// Leaves imported or previously cached values in the workbook untouched.
pub fn evaluate_cells(sheets: &[Sheet], targets: &[(usize, CellRef)]) -> Vec<CellValue> {
    let _scope = EvaluationScope::enter();
    WorkbookView::new(sheets).evaluate_targets(targets)
}

/// Update every formula cache with a single workbook-wide calculation pass.
pub fn recalculate_sheets(sheets: &mut [Sheet]) -> CalculationStats {
    let _scope = EvaluationScope::enter();
    let mut targets: Vec<_> = sheets
        .iter()
        .enumerate()
        .flat_map(|(index, sheet)| {
            sheet
                .cells
                .iter()
                .filter(|(_, cell)| cell.formula.is_some())
                .map(move |(reference, _)| (index, reference.clone()))
        })
        .collect();
    targets.sort_unstable_by_key(|(index, cell)| (*index, cell.row, cell.col));
    let results = WorkbookView::new(sheets).evaluate_targets(&targets);
    for ((index, cell), result) in targets.into_iter().zip(results) {
        if let Some(cell) = sheets[index].cells.get_mut(&cell) {
            cell.value = result;
        }
    }
    EVALUATION.with(|slot| slot.borrow().as_ref().map(|p| p.stats).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calc::Workbook;

    fn sheet(name: &str) -> Sheet {
        Sheet::new(name.to_owned())
    }

    fn number(value: &CellValue, expected: f64) {
        assert!(
            matches!(value, CellValue::Number(n) if *n == expected),
            "expected {expected}, got {value:?}"
        );
    }

    fn error(value: &CellValue, expected: &str) {
        assert!(
            matches!(value, CellValue::Error(e) if e == expected),
            "expected {expected}, got {value:?}"
        );
    }

    #[test]
    fn same_addresses_are_scoped_to_the_owner_of_each_formula() {
        let mut book = Workbook::new("Scoped".into());
        book.sheets[0].name = "Overview".into();
        book.sheets[0].set_formula(0, 0, "='o''brien 销售'!$A1+汇总!A$1".into());
        book.sheets[0].set_formula(0, 1, "=SUM('O''Brien 销售'!$A$1:'O''Brien 销售'!A2)".into());
        let input = book.add_sheet("O'Brien 销售".into());
        input.set_formula(0, 0, "=A2+A2".into());
        input.set_cell(1, 0, CellValue::Number(3.0));
        let other = book.add_sheet("汇总".into());
        other.set_formula(0, 0, "=A2+A2".into());
        other.set_cell(1, 0, CellValue::Number(20.0));

        let stats = book.recalculate();
        number(&book.sheets[0].get_cell(0, 0).unwrap().value, 46.0);
        number(&book.sheets[0].get_cell(0, 1).unwrap().value, 9.0);
        assert_eq!(stats.evaluated_cells, 6);
        assert_eq!(stats.parsed_formulas, 3);
        book.sheets[2].set_cell(1, 0, CellValue::Number(7.0));
        book.recalculate();
        number(&book.sheets[0].get_cell(0, 0).unwrap().value, 20.0);
    }

    #[test]
    fn lookup_condition_and_sum_range_can_each_belong_to_a_different_sheet() {
        let mut report = sheet("Report");
        let mut keys = sheet("Sheet2");
        let mut prices = sheet("2026.Q4");
        for (row, key, price) in [(0, 1., 10.), (1, 2., 15.), (2, 2., 20.)] {
            keys.set_cell(row, 0, CellValue::Number(key));
            keys.set_formula(row, 1, format!("=2026.Q4!A{}", row + 1));
            prices.set_cell(row, 0, CellValue::Number(price));
        }
        report.set_cell(0, 0, CellValue::Number(2.0));
        for (col, formula) in [
            (1, "=VLOOKUP(A1,Sheet2!$A1:B$3,A1,FALSE)"),
            (2, "=COUNTIF(Sheet2!A1:A3,A1)"),
            (3, "=SUMIF(Sheet2!A1:A3,A1,2026.Q4!A1:A3)"),
            (4, "=AVERAGE(Sheet2!B1:B3)"),
            (5, "=SUMIF(Sheet2!A1:A3,A1)"),
            (6, "=SUM(Sheet2!A1:2026.Q4!A3)"),
            (7, "=SUMIF(Sheet2!A1:A3,A1,2026.Q4!A1)"),
            (8, "=COUNTIF(Sheet2!A2,A1)"),
            (9, "=VLOOKUP(2,Sheet2!A2,1,FALSE)"),
            (10, "=VLOOKUP(2,Sheet2!A2,Missing!A1,FALSE)"),
        ] {
            report.set_formula(0, col, formula.into());
        }
        let mut sheets = [report, keys, prices];
        recalculate_sheets(&mut sheets);
        for (col, expected) in [
            (1, 15.),
            (2, 2.),
            (3, 35.),
            (4, 15.),
            (5, 4.),
            (7, 35.),
            (8, 1.),
            (9, 2.),
        ] {
            number(&sheets[0].get_cell(0, col).unwrap().value, expected);
        }
        error(&sheets[0].get_cell(0, 6).unwrap().value, "#REF!");
        error(&sheets[0].get_cell(0, 10).unwrap().value, "#REF!");
    }

    #[test]
    fn conditional_cross_sheet_cycles_and_missing_worksheets_remain_lazy() {
        let mut first = sheet("First");
        let mut second = sheet("Second");
        first.set_formula(0, 0, "=Second!A1".into());
        second.set_formula(0, 0, "=First!A1".into());
        first.set_formula(0, 1, "=IF(FALSE,Second!B1,42)".into());
        second.set_formula(0, 1, "=First!B1+1".into());
        first.set_formula(0, 2, "=IFERROR(Second!B1,SUM(Second!A1:XFD1048576))".into());
        first.set_formula(0, 3, "=IFERROR(Missing!A1,7)".into());
        first.set_formula(0, 4, "=SUM(Missing!A1:B2)".into());
        first.set_formula(0, 5, "=IF(FALSE,SUM(Second!A1:XFD1048576),5)".into());
        let mut sheets = [first, second];
        let stats = recalculate_sheets(&mut sheets);
        assert!(!stats.budget_exceeded);
        error(
            &sheets[0].get_cell(0, 0).unwrap().value,
            "Circular reference",
        );
        error(
            &sheets[1].get_cell(0, 0).unwrap().value,
            "Circular reference",
        );
        for (col, expected) in [(1, 42.), (2, 43.), (3, 7.), (5, 5.)] {
            number(&sheets[0].get_cell(0, col).unwrap().value, expected);
        }
        error(&sheets[0].get_cell(0, 4).unwrap().value, "#REF!");
    }

    #[test]
    fn targeted_reads_preserve_caches_order_duplicates_and_skip_unrelated_work() {
        let mut view = sheet("View");
        view.set_formula(0, 0, "=Data!A1+1".into());
        view.set_formula(0, 1, "=SUM(Data!A1:XFD1048576)".into());
        let mut data = sheet("Data");
        data.set_formula(0, 0, "=1+2".into());
        data.cells.get_mut(&CellRef::new(0, 0)).unwrap().value = CellValue::Number(90.);
        let sheets = [view, data];
        let target = CellRef::new(0, 0);
        let values = evaluate_cells(
            &sheets,
            &[
                (0, target.clone()),
                (2, target.clone()),
                (1, target.clone()),
                (0, target),
                (0, CellRef::new(8, 8)),
            ],
        );
        number(&values[0], 4.);
        error(&values[1], "#REF!");
        number(&values[2], 3.);
        number(&values[3], 4.);
        assert!(matches!(values[4], CellValue::Empty));
        number(&sheets[1].get_cell(0, 0).unwrap().value, 90.);
    }

    #[test]
    fn long_cross_sheet_dependency_chains_are_scheduled_iteratively() {
        let mut sheets = [sheet("A"), sheet("B")];
        for i in 0..500 {
            let next = if i % 2 == 0 { "B" } else { "A" };
            sheets[i % 2].set_formula(i as u32, 0, format!("={next}!A{}+1", i + 2));
        }
        sheets[0].set_cell(500, 0, CellValue::Number(1.));
        sheets[1].set_formula(0, 1, "=IF(TRUE,A!A1,0)".into());
        sheets[1].set_formula(0, 2, "=VLOOKUP(501,A!A1,1,FALSE)".into());
        for col in [1, 2] {
            number(
                &evaluate_cells(&sheets, &[(1, CellRef::new(0, col))])[0],
                501.,
            );
        }
        number(
            &evaluate_cells(&sheets, &[(0, CellRef::new(0, 0))])[0],
            501.,
        );
    }

    #[test]
    fn shared_budget_spans_worksheets_and_resets_at_the_next_public_call() {
        let mut first = sheet("First");
        let mut second = sheet("Second");
        for col in 0..3 {
            first.set_formula(0, col, "=SUM(Second!D1:D100000)".into());
            second.set_formula(0, col, "=SUM(First!D1:D100000)".into());
        }
        let mut sheets = [first, second];
        assert!(recalculate_sheets(&mut sheets).budget_exceeded);
        assert!(
            sheets
                .iter()
                .flat_map(|s| s.cells.values())
                .any(|c| matches!(&c.value, CellValue::Error(e) if e.contains("budget")))
        );
        number(&sheets[0].evaluate_formula("=IFERROR(Second!A1,4)"), 4.);
    }
}
