use super::{
    CellRef, CellValue, Expr, FormulaEvaluator, MAX_CALCULATION_STEPS, MAX_RANGE_CELLS,
    budget_error, cell_values_equal, charge_calculation,
};

use std::cmp::Ordering;

fn compare_keys(key: &CellValue, search: &CellValue) -> Option<Ordering> {
    match (key, search) {
        (CellValue::Number(a), CellValue::Number(b)) => a.partial_cmp(b),
        (CellValue::Text(a), CellValue::Text(b)) => Some(a.to_lowercase().cmp(&b.to_lowercase())),
        (CellValue::Date(a), CellValue::Date(b)) => Some(a.cmp(b)),
        (CellValue::Boolean(a), CellValue::Boolean(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

fn exact_key_matches(key: &CellValue, search: &CellValue) -> bool {
    match (key, search) {
        (CellValue::Text(a), CellValue::Text(b)) if a.is_ascii() && b.is_ascii() => {
            a.eq_ignore_ascii_case(b)
        }
        (CellValue::Text(_), CellValue::Text(_)) | (CellValue::Date(_), CellValue::Date(_)) => {
            compare_keys(key, search) == Some(Ordering::Equal)
        }
        _ => cell_values_equal(key, search),
    }
}

impl FormulaEvaluator<'_> {
    pub(super) fn fn_vlookup(&self, args: &[Expr]) -> CellValue {
        // VLOOKUP(search_key, range, col_index, [is_sorted])
        if args.len() < 3 || args.len() > 4 {
            return CellValue::Error("VLOOKUP requires 3 or 4 arguments".into());
        }
        let search = self.eval_expr(&args[0]);
        if matches!(search, CellValue::Error(_)) {
            return search;
        }
        let (sheet, range_start, range_end) = match self.range_argument(&args[1], "VLOOKUP 2nd") {
            Ok(range) => range,
            Err(error) => return error,
        };
        let column = self.eval_expr(&args[2]);
        if matches!(column, CellValue::Error(_)) {
            return column;
        }
        let col_idx = match column.as_number() {
            Some(n) => {
                let idx = n as u32;
                if idx < 1 {
                    return CellValue::Error("VLOOKUP column index must be >= 1".into());
                }
                idx - 1 // 0-based offset from range start col
            }
            None => return CellValue::Error("#VALUE!".into()),
        };
        let approximate = if args.len() == 4 {
            let value = self.eval_expr(&args[3]);
            if matches!(value, CellValue::Error(_)) {
                return value;
            }
            value.is_truthy()
        } else {
            true
        };

        let r_min = range_start.row.min(range_end.row);
        let r_max = range_start.row.max(range_end.row);
        let c_min = range_start.col.min(range_end.col);

        let rows = u64::from(r_max) - u64::from(r_min) + 1;
        if rows > MAX_RANGE_CELLS {
            charge_calculation(MAX_CALCULATION_STEPS + 1);
            return budget_error();
        }
        if !charge_calculation(rows as usize) {
            return budget_error();
        }
        let Some(target_col) = c_min
            .checked_add(col_idx)
            .filter(|col| *col <= range_start.col.max(range_end.col))
        else {
            return CellValue::Error("#REF!".into());
        };

        let mut candidate = None;
        for r in r_min..=r_max {
            let first_val = sheet.resolve_cell(&CellRef::new(r, c_min));
            if approximate {
                // A sorted lookup chooses the last key at or below the lookup
                // value, including the last duplicate at an exact boundary.
                match compare_keys(&first_val, &search) {
                    Some(Ordering::Greater) => break,
                    Some(_) => candidate = Some(r),
                    None => continue,
                }
            } else if exact_key_matches(&first_val, &search) {
                candidate = Some(r);
                break;
            }
        }
        candidate.map_or_else(
            || CellValue::Error("#N/A".into()),
            |row| sheet.resolve_cell(&CellRef::new(row, target_col)),
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::calc::{CellValue, Sheet};

    #[test]
    fn test_vlookup() {
        let mut sheet = Sheet::new("T".into());
        // Table: A1=1,B1="one"  A2=2,B2="two"  A3=3,B3="three"
        sheet.set_cell(0, 0, CellValue::Number(1.0));
        sheet.set_cell(0, 1, CellValue::Text("one".into()));
        sheet.set_cell(1, 0, CellValue::Number(2.0));
        sheet.set_cell(1, 1, CellValue::Text("two".into()));
        sheet.set_cell(2, 0, CellValue::Number(3.0));
        sheet.set_cell(2, 1, CellValue::Text("three".into()));

        match sheet.evaluate_formula("=VLOOKUP(2, A1:B3, 2)") {
            CellValue::Text(s) => assert_eq!(s, "two"),
            other => panic!("Expected 'two', got {other:?}"),
        }
    }

    #[test]
    fn vlookup_uses_sorted_thresholds_only_for_approximate_matches() {
        let mut sheet = Sheet::new("Bands".into());
        for (row, key) in [0., 10., 10., 20.].into_iter().enumerate() {
            sheet.set_cell(row as u32, 0, CellValue::Number(key));
            sheet.set_cell(row as u32, 1, CellValue::Number(row as f64));
        }
        for (args, row) in [
            ("15,A1:B4,2", 2.),
            ("15,A1:B4,2,TRUE", 2.),
            ("10,A1:B4,2,TRUE", 2.),
            ("10,A1:B4,2,FALSE", 1.),
            ("25,A1:B4,2", 3.),
        ] {
            assert!(
                matches!(sheet.evaluate_formula(&format!("=VLOOKUP({args})")), CellValue::Number(n) if n == row)
            );
        }
        for args in ["15,A1:B4,2,FALSE", "-1,A1:B4,2"] {
            assert!(
                matches!(sheet.evaluate_formula(&format!("=VLOOKUP({args})")), CellValue::Error(e) if e == "#N/A")
            );
        }
    }

    #[test]
    fn exact_lookup_matches_native_dates_and_case_variants() {
        for (stored, query) in [
            (
                CellValue::Date("2026-12-03".into()),
                CellValue::Date("2026-12-03".into()),
            ),
            (CellValue::Text("Été".into()), CellValue::Text("ÉTÉ".into())),
        ] {
            let mut sheet = Sheet::new("Keys".into());
            sheet.set_cell(0, 0, stored);
            sheet.set_cell(0, 1, CellValue::Number(42.0));
            sheet.set_cell(0, 2, query);
            for mode in ["FALSE", "TRUE"] {
                let result = sheet.evaluate_formula(&format!("=VLOOKUP(C1,A1:B1,2,{mode})"));
                assert!(matches!(result, CellValue::Number(42.0)), "{result:?}");
            }
        }
    }
}
