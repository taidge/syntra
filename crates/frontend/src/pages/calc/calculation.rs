use serde::{Deserialize, Serialize};
use syntra_doc_engine::{CellRef, CellValue, Sheet};

use super::{CalcSnapshot, CalculatedCells, CellKey, cell_input_text, grid::Native};

#[derive(Deserialize, Serialize)]
pub(super) struct CalculationCell {
    pub(super) value: CellValue,
    #[serde(default)]
    pub(super) formula: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    array: Option<syntra_doc_engine::calc::ArrayFormula>,
}

impl CalculationCell {
    pub(super) fn edited(text: &str) -> Self {
        let (formula, value) = if text.starts_with('=') {
            (Some(text.into()), CellValue::Empty)
        } else if text.is_empty() {
            (None, CellValue::Empty)
        } else if let Some(value) = text.parse::<f64>().ok().filter(|value| value.is_finite()) {
            (None, CellValue::Number(value))
        } else {
            (None, CellValue::Text(text.into()))
        };
        Self {
            value,
            formula,
            array: None,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct CalculationSheet {
    id: uuid::Uuid,
    name: String,
    merged: Vec<syntra_doc_engine::calc::MergedRange>,
    cells: Vec<(CellRef, CalculationCell)>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct CalculationInput {
    date1904: bool,
    sheets: Vec<CalculationSheet>,
    names: Vec<syntra_doc_engine::calc::NamedRange>,
}

pub(super) type FormulaResults = Vec<(CellKey, CellValue)>;

impl CalculationInput {
    pub(super) fn from_workbook(snapshot: &CalcSnapshot, content: &Native) -> Self {
        let sheets = Self::read_sheets(snapshot, content);
        let names = if sheets
            .iter()
            .any(|s| s.cells.iter().any(|(_, c)| c.formula.is_some()))
        {
            content.named_ranges()
        } else {
            Vec::new()
        };
        Self {
            sheets,
            names,
            date1904: content["metadata"]["date1904"] == true,
        }
    }

    fn read_sheets(snapshot: &CalcSnapshot, content: &Native) -> Vec<CalculationSheet> {
        let mut sheets: Vec<_> = snapshot
            .sheets
            .iter()
            .enumerate()
            .map(|(index, name)| CalculationSheet {
                id: snapshot.cells.ids()[index],
                merged: snapshot
                    .merged_cells
                    .get(&index)
                    .into_iter()
                    .flatten()
                    .copied()
                    .map(Into::into)
                    .collect(),
                name: name.clone(),
                cells: Vec::new(),
            })
            .collect();
        let cells = snapshot
            .cells
            .iter()
            .map(|(key, text)| (key, text.as_str()));
        let styled = snapshot
            .styles
            .keys()
            .filter(|key| !snapshot.cells.contains_key(key))
            .map(|key| (key, ""));
        for ((si, row, col), text) in cells.chain(styled) {
            let Some(sheet) = sheets.get_mut(si) else {
                continue;
            };
            let mut cell = match content.records.get(&(si, row, col)).map(|v| v.as_ref()) {
                Some(original) if cell_input_text(original) == text => {
                    CalculationCell::deserialize(original).unwrap_or_else(|_| CalculationCell {
                        value: CellValue::Error(
                            "#VALUE! Invalid stored cell value or formula".into(),
                        ),
                        formula: None,
                        array: None,
                    })
                }
                _ => CalculationCell::edited(text),
            };
            if cell.formula.is_some() || cell.array.is_some() {
                cell.value = CellValue::Empty;
            }
            sheet.cells.push((CellRef::new(row, col), cell));
        }
        sheets
    }

    pub(super) fn constants(&self) -> CalculatedCells {
        self.sheets
            .iter()
            .enumerate()
            .flat_map(|(si, sheet)| {
                sheet
                    .cells
                    .iter()
                    .filter(|(_, cell)| cell.formula.is_none() && cell.array.is_none())
                    .map(move |(point, cell)| ((si, point.row, point.col), cell.value.clone()))
            })
            .collect()
    }

    fn into_sheets(sheets: Vec<CalculationSheet>) -> Vec<Sheet> {
        sheets
            .into_iter()
            .map(|source| {
                let mut sheet = Sheet::new(source.name);
                sheet.id = source.id;
                sheet.merged_cells = source.merged;
                sheet
                    .cells
                    .extend(source.cells.into_iter().map(|(point, cell)| {
                        (
                            point,
                            syntra_doc_engine::calc::Cell {
                                text_runs: Vec::new(),
                                value: cell.value,
                                formula: cell.formula,
                                array: cell.array,
                                format: Default::default(),
                                comment: None,
                            },
                        )
                    }));
                sheet
            })
            .collect()
    }

    pub(super) fn calculate(self, mut remaining: usize) -> Option<FormulaResults> {
        if !self
            .sheets
            .iter()
            .any(|sheet| sheet.cells.iter().any(|(_, cell)| cell.formula.is_some()))
        {
            return Some(Vec::new());
        }
        let mut sheets = Self::into_sheets(self.sheets);
        syntra_doc_engine::calc::recalculate_with_names(&mut sheets, &self.names, self.date1904);
        let mut values = Vec::new();
        for (si, sheet) in sheets.into_iter().enumerate() {
            for (point, cell) in sheet.cells {
                if cell.formula.is_some() || cell.array.is_some() {
                    remaining = remaining.checked_sub(
                        value_bytes(&cell.value)
                            .saturating_add(std::mem::size_of::<(CellKey, CellValue)>()),
                    )?;
                    values.push(((si, point.row, point.col), cell.value));
                }
            }
        }
        Some(values)
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(super) fn needs_worker(&self) -> bool {
        use syntra_doc_engine::calc::inline_formula_cost;
        let cells = self.sheets.iter().flat_map(|sheet| &sheet.cells);
        if !cells.clone().any(|(_, cell)| cell.formula.is_some()) {
            return false;
        }
        let Some(mut remaining) = self.sheets.iter().try_fold(4_096usize, |remaining, sheet| {
            remaining.checked_sub(sheet.name.len().saturating_add(16))
        }) else {
            return true;
        };
        for name in &self.names {
            let Some(next) = remaining.checked_sub(name.name.len().saturating_add(64)) else {
                return true;
            };
            remaining = next;
        }
        for (_, cell) in cells {
            if cell.array.is_some() {
                return true;
            }
            let Some(formula_cost) = cell.formula.as_deref().map_or(Some(0), inline_formula_cost)
            else {
                return true;
            };
            let cost = 16usize
                .saturating_add(value_bytes(&cell.value))
                .saturating_add(formula_cost);
            let Some(next) = remaining.checked_sub(cost) else {
                return true;
            };
            remaining = next;
        }
        false
    }
}

fn value_bytes(value: &CellValue) -> usize {
    match value {
        CellValue::Text(text) | CellValue::Date(text) | CellValue::Error(text) => text.len(),
        _ => 0,
    }
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(super) const MAX_WIRE_BYTES: usize =
    syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES + 4 * 1024 * 1024;

#[cfg(target_arch = "wasm32")]
pub(super) fn encode(value: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    // Cap the serialized payload while writing, including escaped strings.
    struct BoundedBuffer(Vec<u8>);
    impl std::io::Write for BoundedBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > MAX_WIRE_BYTES - self.0.len() {
                return Err(std::io::Error::other(
                    "calculation message exceeds its size limit",
                ));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut output = BoundedBuffer(Vec::new());
    serde_json::to_writer(&mut output, value)?;
    Ok(output.0)
}

#[cfg(any(test, target_arch = "wasm32"))]
pub(super) fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    (bytes.len() <= MAX_WIRE_BYTES)
        .then(|| serde_json::from_slice(bytes).ok())
        .flatten()
}

/// The module worker imports this entry point without starting the Glory app.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn calculate_workbook_formulas(bytes: &[u8]) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    let input = decode::<CalculationInput>(bytes).ok_or("Invalid formula calculation input")?;
    let results = input
        .calculate(MAX_WIRE_BYTES)
        .ok_or("Formula calculation output is too large")?;
    encode(&results).map_err(|_| "Formula calculation output is too large".into())
}

impl super::Book {
    pub(super) fn validate_edits<'a>(
        &self,
        changes: impl IntoIterator<Item = (CellKey, &'a str)> + Clone,
    ) -> Result<(), String> {
        use syntra_doc_engine::calc::{DataValidation, ValidationRule, validate_custom_formulas};
        let mut custom = Vec::new();
        let mut parsed = std::collections::HashMap::new();
        for ((si, row, col), text) in changes.clone() {
            if self
                .calculation
                .borrow()
                .as_ref()
                .and_then(|c| c.spills.get(&si))
                .is_some_and(|points| points.contains(&(row, col)))
            {
                return Err("Edit the formula at the start of the spilled range".into());
            }
            if self
                .content
                .records
                .get(&(si, row, col))
                .is_some_and(|c| !c["array"].is_null())
            {
                return Err("Cannot change part of an array formula".into());
            }
            let Some(rules) = self.content.validations(si) else {
                continue;
            };
            for (index, raw) in rules.iter().enumerate() {
                let validation = parsed
                    .entry((si, index))
                    .or_insert_with(|| DataValidation::deserialize(raw.as_ref()));
                let v = validation
                    .as_ref()
                    .map_err(|e| format!("Invalid validation rule: {e}"))?;
                if row < v.range_start.row
                    || row > v.range_end.row
                    || col < v.range_start.col
                    || col > v.range_end.col
                {
                    continue;
                }
                let value = match &v.rule {
                    ValidationRule::CustomFormula(_) => {
                        custom.push((si, CellRef::new(row, col), index));
                        continue;
                    }
                    ValidationRule::TextLengthBetween(..) | ValidationRule::List(_) => {
                        CellValue::Text(text.into())
                    }
                    _ => CalculationCell::edited(text).value,
                };
                if !v.rule.accepts(&value) {
                    return Err(v
                        .error_message
                        .clone()
                        .unwrap_or_else(|| "Cell value violates data validation".into()));
                }
            }
        }
        if custom.is_empty() {
            return Ok(());
        }
        // Only custom rules need the calculation view. Stage the complete patch
        // before evaluating any of its dependent cells.
        let mut sheets = CalculationInput::into_sheets(CalculationInput::read_sheets(
            &self.snapshot,
            &self.content,
        ));
        for ((si, row, col), text) in changes {
            let sheet = &mut sheets[si];
            let input = CalculationCell::edited(text);
            if let Some(formula) = input.formula {
                sheet.set_formula(row, col, formula);
            } else {
                sheet.set_cell(row, col, input.value);
            }
        }
        validate_custom_formulas(
            &sheets,
            &self.content.named_ranges(),
            self.content["metadata"]["date1904"] == true,
            custom
                .into_iter()
                .map(|(si, point, i)| (si, point, parsed[&(si, i)].as_ref().unwrap())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_and_worker_payload_recalculate_a_chain_through_a_constants_only_sheet() {
        use super::super::Book;
        let mut model = syntra_doc_engine::Workbook::new("Sales".into());
        model.sheets[0].name = "Report".into();
        model.sheets[0].set_formula(0, 0, "=SUM(Totals!A1:A2)".into());
        let totals = model.add_sheet("Totals".into());
        totals.set_formula(0, 0, "='Jan''s data'!A1*2".into());
        totals.set_formula(1, 0, "='Jan''s data'!A2".into());
        let inputs = model.add_sheet("Jan's data".into());
        inputs.set_cell(0, 0, CellValue::Number(4.));
        inputs.set_cell(1, 0, CellValue::Number(3.));
        inputs.set_cell(2, 0, CellValue::Text("=Report!A1".into()));
        let mut book = Book::default();
        book.hydrate(serde_json::to_value(model).unwrap());
        assert_eq!(book.numeric(0, 0, 0), Some(11.));
        book.checkpoint_cells([(2, 0, 0)]);
        book.snapshot.cells.insert((2, 0, 0), "7".into());
        assert_eq!(book.numeric(0, 0, 0), Some(17.));
        let input = CalculationInput::from_workbook(&book.snapshot, &book.content);
        assert!(!input.needs_worker());
        let wire = serde_json::to_vec(&input).unwrap();
        let worker = decode::<CalculationInput>(&wire).unwrap();
        assert!(matches!(&worker.constants()[&(2, 2, 0)], CellValue::Text(v) if v == "=Report!A1"));
        let computed: CalculatedCells = worker.calculate(4096).unwrap().into_iter().collect();
        assert_eq!(computed.len(), 3);
        assert!(matches!(computed[&(0, 0, 0)], CellValue::Number(17.)));
        assert!(matches!(computed[&(1, 0, 0)], CellValue::Number(14.)));
        assert!(input.calculate(1).is_none());
        let saved = book.serialize();
        assert_eq!(saved["sheets"][0]["cells"][0][1]["value"]["value"], 17.);
        let mut reopened = Book::default();
        reopened.hydrate(saved);
        assert_eq!(reopened.numeric(0, 0, 0), Some(17.));
    }

    #[test]
    fn dynamic_spills_are_worker_results_and_never_persist_as_blockers() {
        use super::super::Book;
        use syntra_doc_engine::Workbook;
        let model = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
            "../../../../export/tests/fixtures/spill.xlsx"
        ))
        .unwrap();
        let mut book = Book::default();
        book.hydrate(serde_json::json!(model));
        assert_eq!(book.numeric(0, 2, 3), Some(11.));
        assert!(book.validate_edits([((0, 2, 3), "7")]).is_err());
        assert!(book.validate_edits([((0, 1, 2), "=SEQUENCE(1)")]).is_ok());
        book.checkpoint_cells([(0, 0, 0)]);
        book.snapshot.cells.insert((0, 0, 0), "3".into());
        let input = CalculationInput::from_workbook(&book.snapshot, &book.content);
        assert!(input.needs_worker());
        let worker: CalculationInput = decode(&serde_json::to_vec(&input).unwrap()).unwrap();
        let results: CalculatedCells = worker.calculate(4096).unwrap().into_iter().collect();
        assert!(matches!(results[&(0, 3, 3)], CellValue::Number(15.)));
        let mut saved: Workbook = serde_json::from_value(book.serialize()).unwrap();
        assert!(saved.sheets[0].get_cell(3, 3).is_none());
        saved.recalculate();
        assert!(matches!(
            saved.sheets[0].get_cell(0, 5).unwrap().value,
            CellValue::Number(60.)
        ));
        book.travel(false);
        assert_eq!(book.numeric(0, 3, 3), None);
        assert!(book.validate_edits([((0, 3, 3), "7")]).is_ok());
    }

    #[test]
    fn fixed_arrays_follow_worker_edits_structure_and_save() {
        use super::super::Book;
        use syntra_doc_engine::calc::{AxisEdit, SheetAxis, SheetEdit, Workbook};
        let mut model = Workbook::new("Arrays".into());
        let sheet = &mut model.sheets[0];
        sheet.set_cell(0, 0, CellValue::Number(3.));
        sheet.set_cell(1, 0, CellValue::Number(4.));
        sheet.set_formula(0, 1, "=A1:A2*2".into());
        sheet
            .attach_array(&CellRef::new(0, 1), &CellRef::new(1, 1))
            .unwrap();
        sheet.set_formula(0, 2, "=B2+1".into());
        let mut book = Book::default();
        book.hydrate(serde_json::to_value(model).unwrap());
        assert!(book.validate_edits([((0, 1, 1), "2")]).is_err());
        assert!(book.clear_cells(0, vec![(0, 1), (1, 1)], true).is_err());
        assert!(
            book.prepare_structure(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 1)))
                .is_err()
        );
        assert!(
            book.prepare_structure(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
                .is_ok()
        );
        assert_eq!(book.numeric(0, 0, 2), Some(9.));
        book.checkpoint_cells([(0, 1, 0)]);
        book.snapshot.cells.insert((0, 1, 0), "10".into());
        let input = CalculationInput::from_workbook(&book.snapshot, &book.content);
        assert!(input.needs_worker());
        let worker = decode::<CalculationInput>(&serde_json::to_vec(&input).unwrap()).unwrap();
        assert!(!worker.constants().contains_key(&(0, 1, 1)));
        let results: CalculatedCells = worker.calculate(4096).unwrap().into_iter().collect();
        assert!(matches!(results[&(0, 1, 1)], CellValue::Number(20.)));
        let saved = book.serialize();
        let restored: Workbook = serde_json::from_value(saved.clone()).unwrap();
        assert!(matches!(
            restored.sheets[0].get_cell(1, 1).unwrap().value,
            CellValue::Number(20.)
        ));
        let mut reopened = Book::default();
        reopened.hydrate(saved);
        assert_eq!(reopened.numeric(0, 0, 2), Some(21.));
    }

    #[test]
    fn worker_rejects_anonymous_input_without_stable_ids() {
        assert!(decode::<CalculationInput>(br#"[[]]"#).is_none());
    }

    #[test]
    fn inline_admission_accounts_for_sparse_ranges_and_expanding_text() {
        let input = |formula: &str| CalculationInput {
            date1904: false,
            names: Vec::new(),
            sheets: vec![CalculationSheet {
                id: uuid::Uuid::new_v4(),
                name: "Inputs".into(),
                merged: Vec::new(),
                cells: vec![(
                    CellRef::new(0, 0),
                    CalculationCell {
                        value: CellValue::Empty,
                        formula: Some(formula.to_owned()),
                        array: None,
                    },
                )],
            }],
        };
        assert!(!input("=SUM($B$1:$B$10)+2").needs_worker());
        assert!(input("=SUM(B1:B50000)").needs_worker());
        assert!(input("=SUM(B1:B600)+SUM(C1:C600)").needs_worker());
        assert!(input("=B1&B1").needs_worker());
        assert!(input("=concatenate(B1,B1)").needs_worker());
        assert!(!input(r#"="B1:B50000 & Input""#).needs_worker());
        assert!(input("=SUM('Other'!Rates)").needs_worker());
        let mut book = input("=SUM(A1:B2)");
        book.names
            .push(syntra_doc_engine::calc::NamedRange::rectangle(
                "Rates",
                book.sheets[0].id,
                CellRef::new(0, 1),
                CellRef::new(50000, 1),
            ));
        assert!(!book.needs_worker());
        book.sheets[0].cells[0].1.formula = Some("=SUM(Rates)".into());
        assert!(book.needs_worker());
    }
}
