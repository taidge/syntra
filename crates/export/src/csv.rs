//! CSV export and import for Calc spreadsheets.
//!
//! Converts between the doc-engine [`Sheet`] model and RFC 4180-style CSV text.

use syntra_doc_engine::calc::{Cell, CellValue, Sheet};

const MAX_DENSE_CELLS: u64 = 5_000_000;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CsvError {
    #[error(
        "CSV output exceeds dense cell budget ({rows} rows by {cols} columns), use XLSX for sparse workbooks"
    )]
    DenseOutput { rows: u64, cols: u64 },
    #[error("CSV record {record}, field {field}: {reason}")]
    Syntax {
        record: u32,
        field: u32,
        reason: &'static str,
    },
}

/// Export a [`Sheet`] to a CSV string.
///
/// The output always uses CRLF line endings and quotes any field that
/// contains a comma, double-quote, or newline character.
/// Returns an error before expanding sparse data beyond the dense cell budget.
pub fn sheet_to_csv(sheet: &Sheet) -> Result<String, CsvError> {
    let (max_row, max_col) = sheet.cells.keys().fold((0, 0), |(row, col), cell| {
        (row.max(cell.row), col.max(cell.col))
    });
    let rows = u64::from(max_row) + 1;
    let cols = u64::from(max_col) + 1;
    if rows
        .checked_mul(cols)
        .is_none_or(|cells| cells > MAX_DENSE_CELLS)
    {
        return Err(CsvError::DenseOutput { rows, cols });
    }

    let mut csv = String::with_capacity(1024);

    for row in 0..=max_row {
        for col in 0..=max_col {
            if col > 0 {
                csv.push(',');
            }
            let text = sheet
                .get_cell(row, col)
                .map(cell_display_value)
                .unwrap_or_default();
            csv.push_str(&csv_escape(&text));
        }
        csv.push_str("\r\n");
    }

    Ok(csv)
}

/// Import fields as text, including empty strings and surrounding whitespace.
pub fn csv_to_sheet(csv_data: &str, sheet_name: &str) -> Result<Sheet, CsvError> {
    csv_to_sheet_with_mode(csv_data, sheet_name, CsvImportMode::Text)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CsvImportMode {
    #[default]
    Text,
    /// Parse trimmed numbers and booleans and skip blank cells.
    /// This also applies to quoted fields and can discard leading zeros.
    InferTypes,
}

/// Decode CSV records directly into a sheet without buffering a second copy of all fields.
pub fn csv_to_sheet_with_mode(
    data: &str,
    sheet_name: &str,
    mode: CsvImportMode,
) -> Result<Sheet, CsvError> {
    let mut sheet = Sheet::new(sheet_name.to_owned());
    let mut insert = |row, col, field| {
        let value = match mode {
            CsvImportMode::Text => CellValue::Text(field),
            CsvImportMode::InferTypes => infer_value(field),
        };
        if !matches!(value, CellValue::Empty) {
            sheet.set_cell(row, col, value);
        }
    };
    let (mut row, mut col) = (0, 0);
    let mut field = String::new();
    #[derive(PartialEq)]
    enum State {
        Start,
        Plain,
        Quoted,
        Closed,
    }
    use State::*;
    let syntax = |row, col, reason| CsvError::Syntax {
        record: row + 1,
        field: col + 1,
        reason,
    };
    let mut state = Start;
    let mut chars = data.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if state == Start => state = Quoted,
            '"' if state == Quoted && chars.next_if_eq(&'"').is_some() => field.push('"'),
            '"' if state == Quoted => state = Closed,
            '"' => return Err(syntax(row, col, "unexpected quote")),
            _ if state == Quoted => field.push(ch),
            ',' | '\r' | '\n' => {
                insert(row, col, std::mem::take(&mut field));
                state = Start;
                if ch == ',' {
                    col += 1;
                } else {
                    if ch == '\r' {
                        chars.next_if_eq(&'\n');
                    }
                    row += 1;
                    col = 0;
                }
            }
            _ if state == Closed => return Err(syntax(row, col, "text after closing quote")),
            _ => {
                state = Plain;
                field.push(ch);
            }
        }
    }
    if state == Quoted {
        return Err(syntax(row, col, "unclosed quote"));
    }
    // A trailing comma or a quoted empty string still defines a field.
    if !data.is_empty() && !data.ends_with(['\r', '\n']) {
        insert(row, col, field);
    }
    Ok(sheet)
}

fn infer_value(field: String) -> CellValue {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        CellValue::Empty
    } else if trimmed.eq_ignore_ascii_case("TRUE") {
        CellValue::Boolean(true)
    } else if trimmed.eq_ignore_ascii_case("FALSE") {
        CellValue::Boolean(false)
    } else if let Ok(n) = trimmed.parse::<f64>()
        && n.is_finite()
    {
        CellValue::Number(n)
    } else {
        CellValue::Text(field)
    }
}

/// Render a cell's display value as a plain string.
fn cell_display_value(cell: &Cell) -> String {
    match &cell.value {
        CellValue::Empty => String::new(),
        CellValue::Text(s) => s.clone(),
        CellValue::Number(n) => {
            // Emit integers without a decimal point.
            if *n == (*n as i64) as f64 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        CellValue::Boolean(b) => {
            if *b {
                "TRUE".to_string()
            } else {
                "FALSE".to_string()
            }
        }
        CellValue::Date(d) => d.clone(),
        CellValue::Error(e) => e.clone(),
    }
}

/// Escape a field value for CSV.  If the field contains a comma,
/// double-quote, newline, or carriage return it is wrapped in double-quotes
/// and any embedded double-quotes are doubled.
fn csv_escape(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\n') || field.contains('\r') {
        let escaped = field.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        field.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_type_inference_round_trip() {
        let csv_input = "Name,Age,Active\r\nAlice,30,TRUE\r\nBob,25,FALSE\r\n";
        let sheet = csv_to_sheet_with_mode(csv_input, "People", CsvImportMode::InferTypes).unwrap();
        assert_eq!(sheet.name, "People");

        // Verify some cells.
        let alice = sheet.get_cell(1, 0).expect("Alice");
        assert!(matches!(&alice.value, CellValue::Text(s) if s == "Alice"));

        let age = sheet.get_cell(1, 1).expect("30");
        assert!(matches!(&age.value, CellValue::Number(n) if (*n - 30.0).abs() < f64::EPSILON));

        let active = sheet.get_cell(1, 2).expect("TRUE");
        assert!(matches!(&active.value, CellValue::Boolean(true)));

        // Export back to CSV.
        let csv_output = sheet_to_csv(&sheet).unwrap();
        assert!(csv_output.contains("Alice"));
        assert!(csv_output.contains("30"));
        assert!(csv_output.contains("TRUE"));
    }

    #[test]
    fn csv_escape_commas_and_quotes() {
        assert_eq!(csv_escape("hello"), "hello");
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("say \"hi\""), "\"say \"\"hi\"\"\"");
    }

    fn text_at(sheet: &Sheet, row: u32, col: u32) -> &str {
        let CellValue::Text(text) = &sheet.get_cell(row, col).unwrap().value else {
            panic!("expected a text cell at ({row}, {col})");
        };
        text
    }

    #[test]
    fn preserves_text_and_field_boundaries_by_default() {
        let input =
            "00123,\"0001\",TRUE,1e3,  ,,\"\",9007199254740993,\r\n\"a,\"\"b\"\"\r\nc\",=1+2";
        let sheet = csv_to_sheet(input, "Text").unwrap();
        for (i, expected) in [
            "00123",
            "0001",
            "TRUE",
            "1e3",
            "  ",
            "",
            "",
            "9007199254740993",
            "",
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(text_at(&sheet, 0, i as u32), *expected);
        }
        assert_eq!(text_at(&sheet, 1, 0), "a,\"b\"\r\nc");
        let literal = sheet.get_cell(1, 1).unwrap();
        assert!(literal.formula.is_none());
        assert_eq!(text_at(&sheet, 1, 1), "=1+2");
        assert_eq!(
            sheet_to_csv(&sheet).unwrap(),
            "00123,0001,TRUE,1e3,  ,,,9007199254740993,\r\n\"a,\"\"b\"\"\r\nc\",=1+2,,,,,,,\r\n"
        );
    }

    #[test]
    fn inference_trims_typed_fields_only() {
        let sheet = csv_to_sheet_with_mode(
            "\"001\", TrUe , , x ,NaN,1e999",
            "Typed",
            CsvImportMode::InferTypes,
        )
        .unwrap();
        assert!(matches!(
            sheet.get_cell(0, 0).unwrap().value,
            CellValue::Number(1.0)
        ));
        assert!(matches!(
            sheet.get_cell(0, 1).unwrap().value,
            CellValue::Boolean(true)
        ));
        assert!(sheet.get_cell(0, 2).is_none());
        for (i, expected) in [" x ", "NaN", "1e999"].iter().enumerate() {
            assert_eq!(text_at(&sheet, 0, i as u32 + 3), *expected);
        }
    }

    #[test]
    fn export_rejects_sparse_and_overflowing_rectangles_before_expansion() {
        let mut sheet = Sheet::new("Sparse".into());
        sheet.set_cell(999_999, 0, CellValue::Number(1.0));
        sheet.set_cell(0, 5, CellValue::Number(1.0));
        assert!(
            sheet_to_csv(&sheet)
                .unwrap_err()
                .to_string()
                .contains("dense cell budget")
        );
        sheet.set_cell(u32::MAX, u32::MAX, CellValue::Number(2.0));
        assert!(sheet_to_csv(&sheet).is_err());
    }

    #[test]
    fn empty_sheet_produces_single_empty_row() {
        let sheet = Sheet::new("Empty".to_owned());
        let csv = sheet_to_csv(&sheet).unwrap();
        assert_eq!(csv, "\r\n");
    }

    #[test]
    fn invalid_quotes_report_logical_record_and_field() {
        for bad in ["\"unterminated\n", "a\"b", "\"a\"b"] {
            let input = format!("\"one\nline\"\r\nok,{bad}");
            for mode in [CsvImportMode::Text, CsvImportMode::InferTypes] {
                assert!(matches!(
                    csv_to_sheet_with_mode(&input, "Invalid", mode),
                    Err(CsvError::Syntax {
                        record: 2,
                        field: 2,
                        ..
                    })
                ));
            }
        }
    }

    #[test]
    fn empty_records_and_final_fields_survive_without_an_extra_row() {
        assert!(csv_to_sheet("", "Empty").unwrap().cells.is_empty());
        let sheet = csv_to_sheet("\r\n,\n\"\"", "Text").unwrap();
        assert_eq!(sheet.cells.len(), 4);
        assert_eq!(text_at(&sheet, 2, 0), "");
        assert_eq!(csv_to_sheet("a,", "Text").unwrap().cells.len(), 2);
        assert_eq!(csv_to_sheet("a\r\n", "Text").unwrap().cells.len(), 1);
    }
}
