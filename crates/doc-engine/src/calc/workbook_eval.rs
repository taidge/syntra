use super::{
    CalculationStats, CellRef, CellValue, EVALUATION, EvaluationScope, Expr, FormulaReference,
    NamedRange, Sheet, cached_formula, formula_body,
};
use std::collections::HashMap;
use uuid::Uuid;

pub(super) type CellKey = (usize, u32, u32);

type Bindings<'a> = HashMap<Option<Uuid>, HashMap<String, &'a NamedRange>>;

pub(super) struct WorkbookView<'a> {
    day_offset: f64,
    now: std::cell::OnceCell<f64>,
    bindings: Bindings<'a>,
    sheet_ids: HashMap<Uuid, usize>,
    pub(super) sheets: &'a [Sheet],
    names: HashMap<String, usize>,
}

#[derive(Clone, Copy)]
pub(super) struct FormulaEvaluator<'a> {
    pub(super) view: &'a WorkbookView<'a>,
    pub(super) index: usize,
    pub(super) position: Option<(u32, u32)>,
}

impl<'a> WorkbookView<'a> {
    pub(super) fn new(sheets: &'a [Sheet]) -> Self {
        Self::with_names(sheets, &[], false)
    }

    pub(super) fn with_names(
        sheets: &'a [Sheet],
        ranges: &'a [NamedRange],
        date1904: bool,
    ) -> Self {
        let mut bindings = Bindings::new();
        let mut sheet_ids = HashMap::new();
        if !ranges.is_empty() {
            sheet_ids.extend(sheets.iter().enumerate().map(|(i, s)| (s.id, i)));
            for range in ranges {
                bindings
                    .entry(range.scope_sheet_id)
                    .or_default()
                    .insert(range.name.to_lowercase(), range);
            }
        }
        let mut names = HashMap::with_capacity(sheets.len());
        for (index, sheet) in sheets.iter().enumerate() {
            names.entry(sheet.name.to_lowercase()).or_insert(index);
        }
        Self {
            sheets,
            names,
            bindings,
            sheet_ids,
            day_offset: if date1904 { 24107.0 } else { 25569.0 },
            now: Default::default(),
        }
    }

    /// One UTC instant per calculation pass, shared by all sheets and volatile calls.
    pub(super) fn now_serial(&self) -> f64 {
        *self.now.get_or_init(|| {
            self.day_offset + chrono::Utc::now().timestamp_millis() as f64 / 86_400_000.
        })
    }

    pub(super) fn at(&self, index: usize) -> FormulaEvaluator<'_> {
        FormulaEvaluator {
            view: self,
            index,
            position: None,
        }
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

    pub(super) fn on_id(&self, id: Uuid) -> Result<Self, CellValue> {
        self.view
            .sheet_ids
            .get(&id)
            .map(|&index| self.view.at(index))
            .ok_or_else(ref_error)
    }

    pub(super) fn named(&self, owner: Option<&str>, name: &str) -> Result<&NamedRange, CellValue> {
        let scope = self.view.sheets[self.on_sheet(owner)?.index].id;
        let lookup = |key| self.view.bindings.get(&key)?.get(name).copied();
        let range = lookup(Some(scope))
            .or_else(|| if owner.is_none() { lookup(None) } else { None })
            .ok_or_else(|| CellValue::Error("#NAME?".into()))?;
        if range.invalid_reference {
            return Err(ref_error());
        }
        Ok(range)
    }

    pub(super) fn name_areas<'b>(
        &self,
        range: &'b NamedRange,
    ) -> Result<impl Iterator<Item = super::NamedArea> + 'b, CellValue> {
        range
            .areas(
                |scope, key| {
                    self.view
                        .bindings
                        .get(&scope)?
                        .get(&key.to_lowercase())
                        .copied()
                        .cloned()
                },
                |area, kind| {
                    let sheet = self
                        .on_id(area.sheet_id)
                        .map_err(|_| "Missing name target")?;
                    let size = area.range.size()?;
                    if size > super::MAX_RANGE_CELLS as usize || !super::charge_calculation(size) {
                        return Err("Name expansion budget exceeded".into());
                    }
                    area.range
                        .read_argument(kind, |r, c| Some(sheet.resolve_cell(&CellRef::new(r, c))))
                },
            )
            .map_err(|_| ref_error())
    }

    pub(super) fn range_argument(
        &self,
        expr: &Expr,
        label: &str,
    ) -> Result<(Self, CellRef, CellRef), CellValue> {
        match expr {
            Expr::Name(owner, name) => {
                let range = self.named(owner.as_deref(), name)?;
                let mut areas = self.name_areas(range)?;
                let first = areas.next().ok_or_else(ref_error)?;
                if areas.next().is_some() {
                    return Err(CellValue::Error("#VALUE!".into()));
                }
                Ok((
                    self.on_id(first.sheet_id)?,
                    first.range.start,
                    first.range.end,
                ))
            }
            Expr::Spill(reference) => {
                let owner = self.on_sheet(reference.sheet.as_deref())?;
                let first = &reference.cell;
                let cells = &owner.view.sheets[owner.index].cells;
                let cell = cells.get(first).ok_or_else(ref_error)?;
                let Some(array @ super::ArrayFormula::Dynamic { .. }) = cell.array else {
                    return Err(ref_error());
                };
                if let CellValue::Error(_) = cell.value {
                    return Err(cell.value.clone());
                }
                let end = array.end(first).ok_or_else(ref_error)?;
                if !cells.contains_key(&end) {
                    return Err(ref_error());
                }
                Ok((owner, first.clone(), end))
            }
            Expr::Range(start, end) => Ok((
                self.range_sheet(start, end)?,
                start.cell.clone(),
                end.cell.clone(),
            )),
            Expr::CellRef(reference) => Ok((
                self.on_sheet(reference.sheet.as_deref())?,
                reference.cell.clone(),
                reference.cell.clone(),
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
        // Resolving a dynamic bound reads live cells. Defer that work until
        // evaluation, when the formula's cycle guard is active.
        let planned = |arg: &Expr| {
            if let Expr::Name(owner, name) = arg
                && self
                    .named(owner.as_deref(), name)
                    .ok()?
                    .reference
                    .area()
                    .is_none()
            {
                return None;
            }
            self.range_argument(arg, "dependency").ok()
        };
        match expr {
            Expr::Name(..) | Expr::Spill(_) => {
                if let Some((sheet, start, end)) = planned(expr)
                    && start == end
                {
                    sheet.schedule_formula(&start, stack);
                }
            }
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
                if name.aggregate() {
                    for arg in args {
                        if matches!(arg, Expr::Range(..) | Expr::Name(..) | Expr::Spill(_)) {
                            if let Some((sheet, start, end)) = planned(arg) {
                                for cell in Sheet::expand_range(&start, &end) {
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
    recalculate_with_names(sheets, &[], false)
}

pub fn recalculate_with_names(
    sheets: &mut [Sheet],
    ranges: &[NamedRange],
    date1904: bool,
) -> CalculationStats {
    let _scope = EvaluationScope::enter();
    super::spill::project(sheets, ranges, date1904);
    let mut targets: Vec<_> = sheets
        .iter()
        .enumerate()
        .flat_map(|(index, sheet)| {
            sheet
                .cells
                .iter()
                .filter(|(_, cell)| cell.formula.is_some() || cell.array.is_some())
                .map(move |(reference, _)| (index, reference.clone()))
        })
        .collect();
    targets.sort_unstable_by_key(|(index, cell)| (*index, cell.row, cell.col));
    let results = WorkbookView::with_names(sheets, ranges, date1904).evaluate_targets(&targets);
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
    fn local_names_resolve_per_owner_in_lookups_custom_rules_and_cycles() {
        use crate::calc::{DataValidation, ValidationRule, validate_custom_formulas};
        let mut book = Workbook::new("Scoped".into());
        let owner = book.sheets[0].id;
        let data = book.add_sheet("Inputs".into());
        data.set_cell(0, 0, CellValue::Number(2.));
        data.set_cell(1, 0, CellValue::Number(7.));
        data.set_formula(0, 1, "=A1*3".into());
        data.set_formula(1, 1, "=A2*3".into());
        let target = data.id;
        let local = |name: &str, id, start, end| NamedRange {
            scope_sheet_id: Some(owner),
            ..NamedRange::rectangle(name, id, start, end)
        };
        let a1 = CellRef::new(0, 0);
        book.named_ranges = vec![
            local("TableData", target, a1.clone(), CellRef::new(1, 1)),
            local("XFE1", target, a1.clone(), a1),
            local("LoopValue", owner, CellRef::new(3, 0), CellRef::new(3, 0)),
        ];
        let sheet = &mut book.sheets[0];
        sheet.set_formula(0, 0, "=VLOOKUP(7,TableData,2,FALSE)".into());
        sheet.set_formula(1, 0, r#"=COUNTIF(tabledata,">5")"#.into());
        sheet.set_formula(2, 0, "=XFE1+5".into());
        sheet.set_formula(3, 0, "=LoopValue".into());
        book.sheets[1].set_formula(0, 2, "=XFE1".into());
        book.recalculate();
        let result = |row| &book.sheets[0].get_cell(row, 0).unwrap().value;
        number(result(0), 21.);
        number(result(1), 3.);
        number(result(2), 7.);
        error(result(3), "Circular reference");
        error(&book.sheets[1].get_cell(0, 2).unwrap().value, "#NAME?");
        let validation = DataValidation {
            range_start: CellRef::new(0, 0),
            range_end: CellRef::new(1, 0),
            rule: ValidationRule::CustomFormula("=XFE1=2".into()),
            input_message: None,
            error_message: None,
        };
        for (index, valid) in [(0, true), (1, false)] {
            assert_eq!(
                validate_custom_formulas(
                    &book.sheets,
                    &book.named_ranges,
                    book.metadata.date1904,
                    [(index, CellRef::new(1, 0), &validation)]
                )
                .is_ok(),
                valid
            );
        }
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
