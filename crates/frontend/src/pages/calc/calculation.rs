use serde::{Deserialize, Serialize};
use syntra_doc_engine::{CellRef, CellValue, Sheet};

use super::{CalcSnapshot, CalculatedCells, CellKey, cell_input_text, grid::Native};

#[derive(Deserialize, Serialize)]
pub(super) struct CalculationCell {
    pub(super) value: CellValue,
    #[serde(default)]
    pub(super) formula: Option<String>,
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
        Self { value, formula }
    }
}

#[derive(Deserialize, Serialize)]
struct CalculationSheet {
    name: String,
    cells: Vec<(CellRef, CalculationCell)>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct CalculationInput(Vec<CalculationSheet>);

pub(super) type FormulaResults = Vec<(CellKey, CellValue)>;

impl CalculationInput {
    pub(super) fn from_workbook(snapshot: &CalcSnapshot, content: &Native) -> Self {
        let mut sheets: Vec<_> = snapshot
            .sheets
            .iter()
            .map(|name| CalculationSheet {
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
                    })
                }
                _ => CalculationCell::edited(text),
            };
            if cell.formula.is_some() {
                cell.value = CellValue::Empty;
            }
            sheet.cells.push((CellRef::new(row, col), cell));
        }
        Self(sheets)
    }

    pub(super) fn constants(&self) -> CalculatedCells {
        self.0
            .iter()
            .enumerate()
            .flat_map(|(si, sheet)| {
                sheet
                    .cells
                    .iter()
                    .filter(|(_, cell)| cell.formula.is_none())
                    .map(move |(point, cell)| ((si, point.row, point.col), cell.value.clone()))
            })
            .collect()
    }

    fn into_sheets(self) -> Vec<Sheet> {
        self.0
            .into_iter()
            .map(|source| {
                let mut sheet = Sheet::new(source.name);
                sheet
                    .cells
                    .extend(source.cells.into_iter().map(|(point, cell)| {
                        (
                            point,
                            syntra_doc_engine::calc::Cell {
                                value: cell.value,
                                formula: cell.formula,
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
            .0
            .iter()
            .any(|sheet| sheet.cells.iter().any(|(_, cell)| cell.formula.is_some()))
        {
            return Some(Vec::new());
        }
        let mut sheets = self.into_sheets();
        syntra_doc_engine::calc::recalculate_sheets(&mut sheets);
        let mut values = Vec::new();
        for (si, sheet) in sheets.into_iter().enumerate() {
            for (point, cell) in sheet.cells {
                if cell.formula.is_some() {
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
        let cells = self.0.iter().flat_map(|sheet| &sheet.cells);
        if !cells.clone().any(|(_, cell)| cell.formula.is_some()) {
            return false;
        }
        let Some(mut remaining) = self.0.iter().try_fold(4_096usize, |remaining, sheet| {
            remaining.checked_sub(sheet.name.len().saturating_add(16))
        }) else {
            return true;
        };
        for (_, cell) in cells {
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

/// Admit only small work inline. Each range may be walked in the graph pass
/// and again during evaluation, even if it has no populated cells.
#[cfg(any(test, target_arch = "wasm32"))]
fn inline_formula_cost(formula: &str) -> Option<usize> {
    if formula.len() > 4_096
        || formula.contains('&')
        || formula.to_ascii_uppercase().contains("CONCATENATE")
    {
        return None;
    }
    let mut cost = formula.len();
    let is_delimiter = |c: char| !c.is_ascii_alphanumeric() && c != '$';
    for (offset, _) in formula.match_indices(':') {
        let left = formula[..offset].trim_end().rsplit(is_delimiter).next()?;
        let right = formula[offset + 1..]
            .trim_start()
            .split(is_delimiter)
            .next()?;
        let start = CellRef::from_a1(&left.replace('$', ""))?;
        let end = CellRef::from_a1(&right.replace('$', ""))?;
        let rows = u64::from(start.row.abs_diff(end.row)) + 1;
        let columns = u64::from(start.col.abs_diff(end.col)) + 1;
        let visits = usize::try_from(rows.checked_mul(columns)?.checked_mul(4)?).ok()?;
        cost = cost.checked_add(visits)?;
    }
    Some(cost)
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

#[cfg(any(test, target_arch = "wasm32"))]
fn decode_workbook_input(bytes: &[u8]) -> Option<CalculationInput> {
    decode(bytes).or_else(|| {
        // An editor tab opened before deployment may still send anonymous sheets.
        // Keep their positions and local bindings without inventing sheet names.
        let legacy: Vec<Vec<(CellRef, CalculationCell)>> = decode(bytes)?;
        Some(CalculationInput(
            legacy
                .into_iter()
                .map(|cells| CalculationSheet {
                    name: String::new(),
                    cells,
                })
                .collect(),
        ))
    })
}

/// The module worker imports this entry point without starting the Glory app.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn calculate_workbook_formulas(bytes: &[u8]) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    let input = decode_workbook_input(bytes).ok_or("Invalid formula calculation input")?;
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
        let mut sheets =
            CalculationInput::from_workbook(&self.snapshot, &self.content).into_sheets();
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
        let worker = decode_workbook_input(&wire).unwrap();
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
    fn worker_accepts_an_open_tabs_legacy_input_and_keeps_each_local_sheet() {
        let sheet = |value| {
            serde_json::json!([
                [{"row":0,"col":0},{"value":{"type":"Number","value":value}}],
                [{"row":0,"col":1},{"formula":"=A1+1","value":{"type":"Empty"}}]
            ])
        };
        let old = serde_json::to_vec(&[sheet(2), sheet(4)]).unwrap();
        let values: CalculatedCells = decode_workbook_input(&old)
            .unwrap()
            .calculate(4096)
            .unwrap()
            .into_iter()
            .collect();
        assert!(matches!(values[&(0, 0, 1)], CellValue::Number(3.)));
        assert!(matches!(values[&(1, 0, 1)], CellValue::Number(5.)));
        assert!(decode_workbook_input(br#"[{"name":1}]"#).is_none());
    }

    #[test]
    fn inline_admission_accounts_for_sparse_ranges_and_expanding_text() {
        let input = |formula: &str| {
            CalculationInput(vec![CalculationSheet {
                name: "Inputs".into(),
                cells: vec![(
                    CellRef::new(0, 0),
                    CalculationCell {
                        value: CellValue::Empty,
                        formula: Some(formula.to_owned()),
                    },
                )],
            }])
        };
        assert!(!input("=SUM($B$1:$B$10)+2").needs_worker());
        assert!(input("=SUM(B1:B50000)").needs_worker());
        assert!(input("=SUM(B1:B600)+SUM(C1:C600)").needs_worker());
        assert!(input("=B1&B1").needs_worker());
        assert!(input("=concatenate(B1,B1)").needs_worker());
    }
}
