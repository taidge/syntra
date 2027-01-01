//! Scan reference operands while preserving the spelling of the rest of a formula.
use super::{AxisEdit, CellRef, SheetAxis};

fn quoted_end(input: &str, start: usize, quote: u8) -> usize {
    let bytes = input.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            i += 1;
            if bytes.get(i) != Some(&quote) {
                return i;
            }
        }
        i += 1;
    }
    i
}

fn bracket_end(input: &str, start: usize) -> usize {
    let mut depth = 0u32;
    let mut chars = input[start..].char_indices();
    while let Some((offset, ch)) = chars.next() {
        match ch {
            '\'' => {
                chars.next();
            } // quoted structured-reference character
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return start + offset + 1;
                }
            }
            _ => {}
        }
    }
    input.len()
}

fn identifier_end(input: &str, start: usize) -> usize {
    start
        + input[start..]
            .find(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '_' | '.' | '\\' | '$'))
            .unwrap_or(input.len() - start)
}

struct Term<'a> {
    sheet: Option<&'a str>,
    prefix: &'a str,
    address: &'a str,
    address_start: usize,
    end: usize,
}

impl<'a> Term<'a> {
    fn read(input: &'a str, start: usize) -> Option<Self> {
        let bytes = input.as_bytes();
        let mut word_end = match bytes.get(start)? {
            b'\'' => quoted_end(input, start, b'\''),
            b'[' => identifier_end(input, bracket_end(input, start)),
            _ => identifier_end(input, start),
        };
        if word_end == start {
            return None;
        }
        let (sheet, address_start) = if bytes.get(word_end) == Some(&b'!') {
            let sheet = &input[start..word_end];
            let address_start = word_end + 1;
            word_end = identifier_end(input, address_start);
            (Some(sheet), address_start)
        } else {
            (None, start)
        };
        // A table name can itself resemble an address; consume the complete
        // structured operand so neither its name nor its column labels move.
        while bytes.get(word_end) == Some(&b'[') {
            word_end = bracket_end(input, word_end);
        }
        Some(Self {
            sheet,
            prefix: &input[start..address_start],
            address: &input[address_start..word_end],
            address_start,
            end: word_end,
        })
    }
}

struct Address<'a> {
    column: &'a str,
    row: &'a str,
    point: CellRef,
}

/// A complete A1 operand uses the same worksheet bounds as structural edits.
/// Identifiers beyond XFD or row 1048576 may instead be defined names.
pub(in crate::calc) fn cell_operand(text: &str) -> Option<CellRef> {
    let address = Address::parse(text)?;
    (!address.column.is_empty() && !address.row.is_empty()).then_some(address.point)
}

impl<'a> Address<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let bare = text.strip_prefix('$').unwrap_or(text);
        let letters = bare.bytes().take_while(u8::is_ascii_alphabetic).count();
        if letters > 3 {
            return None;
        }
        let (column, row) = if letters == 0 {
            ("", text)
        } else {
            text.split_at(letters + usize::from(text.starts_with('$')))
        };
        let digits = row.strip_prefix('$').unwrap_or(row);
        if (!row.is_empty() && digits.is_empty())
            || !digits.bytes().all(|b| b.is_ascii_digit())
            || (row.is_empty() && column.is_empty())
        {
            return None;
        }
        let col = column.trim_start_matches('$').bytes().fold(0u32, |n, b| {
            n * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1
        });
        let row_number = if row.is_empty() {
            1
        } else {
            digits.parse::<u32>().ok()?
        };
        if col > CellRef::WORKSHEET_COLUMNS || !(1..=CellRef::WORKSHEET_ROWS).contains(&row_number)
        {
            return None;
        }
        Some(Self {
            column,
            row,
            point: CellRef::new(row_number - 1, col.saturating_sub(1)),
        })
    }

    fn write(&self, point: &CellRef, output: &mut String) {
        if point == &self.point {
            output.push_str(self.column);
            output.push_str(self.row);
            return;
        }
        let formatted = point.to_a1();
        let (letters, digits) = formatted.split_at(
            formatted
                .bytes()
                .take_while(u8::is_ascii_alphabetic)
                .count(),
        );
        if !self.column.is_empty() {
            if point.col == self.point.col {
                output.push_str(self.column);
            } else {
                if self.column.starts_with('$') {
                    output.push('$');
                }
                if self
                    .column
                    .trim_start_matches('$')
                    .bytes()
                    .all(|b| b.is_ascii_lowercase())
                {
                    output.push_str(&letters.to_ascii_lowercase());
                } else {
                    output.push_str(letters);
                }
            }
        }
        if !self.row.is_empty() {
            if point.row == self.point.row {
                output.push_str(self.row);
            } else {
                if self.row.starts_with('$') {
                    output.push('$');
                }
                output.push_str(digits);
            }
        }
    }
}

fn same_sheet(name: &str, target: &str) -> bool {
    name.eq_ignore_ascii_case(target)
        || ((!name.is_ascii() || !target.is_ascii())
            && name.to_lowercase() == target.to_lowercase())
}

fn on_edited_sheet(qualifier: Option<&str>, local: &str, edited: &str) -> bool {
    match qualifier {
        None => same_sheet(local, edited),
        Some(name) if name.contains(['[', ']', ':']) => false, // external workbook or 3-D span
        Some(name) => {
            if let Some(name) = name.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
                if name.contains("''") {
                    return same_sheet(&name.replace("''", "'"), edited);
                }
                same_sheet(name, edited)
            } else {
                same_sheet(name, edited)
            }
        }
    }
}

/// Convert native spill operands to the OOXML spelling without touching
/// strings, external paths, or structured column names containing '#'.
pub fn excel_formula(formula: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if !formula.contains('#')
        && !formula
            .as_bytes()
            .windows(8)
            .any(|s| s.eq_ignore_ascii_case(b"sequence"))
    {
        return Cow::Borrowed(formula);
    }
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    while i < formula.len() {
        if formula.as_bytes()[i] == b'"' {
            i = quoted_end(formula, i, b'"');
            continue;
        }
        let Some(term) = Term::read(formula, i) else {
            i += formula[i..].chars().next().unwrap().len_utf8();
            continue;
        };
        if term.sheet.is_none()
            && term.address.eq_ignore_ascii_case("sequence")
            && formula[term.end..].trim_start().starts_with('(')
        {
            out.push_str(&formula[copied..i]);
            out.push_str("_xlfn.SEQUENCE");
            copied = term.end;
        } else if formula[term.end..].starts_with('#') && cell_operand(term.address).is_some() {
            out.push_str(&formula[copied..i]);
            out.push_str("_xlfn.ANCHORARRAY(");
            out.push_str(&formula[i..term.end]);
            out.push(')');
            copied = term.end + 1;
        }
        i = term.end;
    }
    if copied == 0 {
        return Cow::Borrowed(formula);
    }
    out.push_str(&formula[copied..]);
    Cow::Owned(out)
}

fn scan_operands(formula: &str, mut visit: impl FnMut(usize, usize, &Term<'_>, Option<&Term<'_>>)) {
    let mut i = 0;
    while i < formula.len() {
        if formula.as_bytes()[i] == b'"' {
            let end = quoted_end(formula, i, b'"');
            i = end;
            continue;
        }
        let Some(first) = Term::read(formula, i) else {
            let ch = formula[i..].chars().next().unwrap();
            i += ch.len_utf8();
            continue;
        };
        let mut end = first.end;
        let mut second = None;
        let mut chained = false;
        while let Some(after_colon) = formula[end..].trim_start().strip_prefix(':') {
            let next_at = formula.len() - after_colon.trim_start().len();
            let Some(next) = Term::read(formula, next_at) else {
                break;
            };
            chained |= second.is_some();
            end = next.end;
            second = Some(next);
        }
        let is_function = formula[end..].trim_start().starts_with('(');
        if !chained && !is_function {
            visit(i, end, &first, second.as_ref());
        }
        i = end;
    }
}

fn rewrite_operands(
    formula: &str,
    mut write: impl FnMut(&Term<'_>, Option<&Term<'_>>, &mut String) -> bool,
) -> String {
    let mut output = String::with_capacity(formula.len());
    let mut cursor = 0;
    scan_operands(formula, |start, end, first, second| {
        output.push_str(&formula[cursor..start]);
        if !write(first, second, &mut output) {
            output.push_str(&formula[start..end]);
        }
        cursor = end;
    });
    output.push_str(&formula[cursor..]);
    output
}

/// Targets used by structural edits. An empty qualifier denotes the formula's own sheet.
pub fn formula_sheet_targets(formula: &str) -> Vec<String> {
    let mut names = Vec::new();
    scan_operands(formula, |_, _, first, second| {
        let name = match first.sheet {
            Some(raw) if raw.contains(['[', ']', ':']) => return,
            Some(raw) => raw
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .map_or_else(
                    || raw.to_lowercase(),
                    |s| s.replace("''", "'").to_lowercase(),
                ),
            None if Address::parse(first.address).is_some_and(|a| {
                second.is_some() || (!a.row.is_empty() && !a.column.is_empty())
            }) =>
            {
                String::new()
            }
            None => return,
        };
        names.push(name);
    });
    names.sort_unstable();
    names.dedup();
    names
}

/// Translate the relative components of an A1 reference during native copy and
/// fill, preserving the sheet qualifier and the existing lower-edge clamp.
pub(in crate::calc) fn adjust_formula_refs(formula: &str, rows: i64, cols: i64) -> String {
    let shifted = |text: &str| {
        let address = Address::parse(text)?;
        if address.row.is_empty() || address.column.is_empty() {
            return None;
        }
        let shift = |value: u32, part: &str, delta: i64| {
            if part.starts_with('$') {
                value
            } else {
                i64::from(value)
                    .saturating_add(delta)
                    .clamp(0, i64::from(u32::MAX)) as u32
            }
        };
        Some(
            CellRef::new(
                shift(address.point.row, address.row, rows),
                shift(address.point.col, address.column, cols),
            )
            .to_a1_with_anchors(
                address.column.starts_with('$'),
                address.row.starts_with('$'),
            ),
        )
    };
    rewrite_operands(formula, |first, second, output| {
        let Some(left) = shifted(first.address) else {
            return false;
        };
        if let Some(right) = second {
            let Some(address) = shifted(right.address) else {
                return false;
            };
            output.push_str(first.prefix);
            output.push_str(&left);
            output.push_str(&formula[first.end..right.address_start]);
            output.push_str(&address);
        } else {
            output.push_str(first.prefix);
            output.push_str(&left);
        }
        true
    })
}

/// Update explicit references to a renamed worksheet in this workbook.
pub fn rename_sheet_references(formula: &str, old: &str, new: &str) -> String {
    let replacement = format!("'{}'!", new.replace('\'', "''"));
    rewrite_operands(formula, |first, second, output| {
        // An unqualified first term followed by a qualified second term can
        // be the sheet span in a 3-D reference (e.g. Jan:Mar!A1).
        if first.sheet.is_none()
            || !on_edited_sheet(first.sheet, "", old)
            || second
                .is_some_and(|term| term.sheet.is_some() && !on_edited_sheet(term.sheet, "", old))
        {
            return false;
        }
        if new.is_empty() {
            output.push_str("#REF!");
            return true;
        }
        output.push_str(&replacement);
        output.push_str(first.address);
        if let Some(second) = second {
            let second_start = second.address_start - second.prefix.len();
            output.push_str(&formula[first.end..second_start]);
            if second.sheet.is_some() {
                output.push_str(&replacement);
            }
            output.push_str(second.address);
        }
        true
    })
}

enum OperandEdit {
    Unchanged,
    Moved,
    Removed,
}

impl AxisEdit {
    pub fn invalidates_reference(&self, formula: &str, local: &str, edited: &str) -> bool {
        let mut removed = false;
        let mut scratch = String::new();
        scan_operands(formula, |_, _, first, second| {
            if !removed {
                scratch.clear();
                removed = matches!(
                    self.write_operand(formula, first, second, local, edited, &mut scratch),
                    OperandEdit::Removed
                );
            }
        });
        removed
    }

    /// Rewrite A1 references on the edited sheet. Absolute markers affect
    /// copying, but follow the addressed cells during structural edits.
    pub fn rewrite_formula(
        &self,
        formula: &str,
        formula_sheet: &str,
        edited_sheet: &str,
    ) -> String {
        rewrite_operands(formula, |first, second, output| {
            match self.write_operand(formula, first, second, formula_sheet, edited_sheet, output) {
                OperandEdit::Unchanged => false,
                OperandEdit::Moved => true,
                OperandEdit::Removed => {
                    output.push_str("#REF!");
                    true
                }
            }
        })
    }

    fn write_operand(
        &self,
        formula: &str,
        first: &Term<'_>,
        second: Option<&Term<'_>>,
        local: &str,
        edited: &str,
        output: &mut String,
    ) -> OperandEdit {
        if !on_edited_sheet(first.sheet, local, edited) {
            return OperandEdit::Unchanged;
        }
        let Some(a) = Address::parse(first.address) else {
            return OperandEdit::Unchanged;
        };
        if let Some(second) = second {
            // Only an explicitly qualified left endpoint can introduce a
            // sheet for the whole range. An ambiguous 3-D span stays opaque.
            if second.sheet.is_some()
                && (first.sheet.is_none() || !on_edited_sheet(second.sheet, local, edited))
            {
                return OperandEdit::Unchanged;
            }
            let Some(b) = Address::parse(second.address) else {
                return OperandEdit::Unchanged;
            };
            if a.row.is_empty() != b.row.is_empty()
                || a.column.is_empty() != b.column.is_empty()
                || (a.row.is_empty() && self.axis == SheetAxis::Row)
                || (a.column.is_empty() && self.axis == SheetAxis::Column)
            {
                return OperandEdit::Unchanged;
            }
            if let Some((left, right)) = self.range(&a.point, &b.point) {
                output.push_str(first.prefix);
                a.write(&left, output);
                output.push_str(&formula[first.end..second.address_start]);
                b.write(&right, output);
            } else {
                return OperandEdit::Removed;
            }
        } else {
            if a.row.is_empty() || a.column.is_empty() {
                return OperandEdit::Unchanged;
            }
            if let Some(point) = self.cell(a.point.clone()) {
                output.push_str(first.prefix);
                a.write(&point, output);
            } else {
                return OperandEdit::Removed;
            }
        }
        OperandEdit::Moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellValue, Sheet};

    #[test]
    fn copied_formula_keeps_cell_like_sheet_names_bound_to_the_original_sheet() {
        let mut book = crate::Workbook::new("Copy".into());
        book.sheets[0].set_formula(0, 0, "=Q1!A1+'Q1'!$A$1".into());
        book.sheets[0].copy_cells(
            &CellRef::new(0, 0),
            &CellRef::new(0, 0),
            &CellRef::new(1, 0),
        );
        let data = book.add_sheet("Q1".into());
        data.set_cell(0, 0, CellValue::Number(7.0));
        data.set_cell(1, 0, CellValue::Number(9.0));
        book.recalculate();
        let copied = book.sheets[0].get_cell(1, 0).unwrap();
        assert_eq!(copied.formula.as_deref(), Some("=Q1!A2+'Q1'!$A$1"));
        assert!(matches!(copied.value, CellValue::Number(16.0)));
    }

    #[test]
    fn rename_preserves_literals_and_only_changes_local_sheet_qualifiers() {
        assert_eq!(
            rename_sheet_references(
                r#"=SUM(Data!$A1 : DATA!B$2)+'Data'!B4+A1+"Data!A1"+[other.xlsx]Data!A1+Jan:Data!A1"#,
                "Data",
                "Q1's plan",
            ),
            r#"=SUM('Q1''s plan'!$A1 : 'Q1''s plan'!B$2)+'Q1''s plan'!B4+A1+"Data!A1"+[other.xlsx]Data!A1+Jan:Data!A1"#
        );
        assert_eq!(
            rename_sheet_references("='Q1''s plan'!A1:B2", "Q1's plan", "New"),
            "='New'!A1:B2"
        );
    }

    #[test]
    fn external_ranges_3d_references_and_lookalikes_stay_opaque() {
        let edit = AxisEdit::delete(SheetAxis::Row, 0, 1);
        let formula = "=SUM([other.xlsx]Sheet1!A1:B2,'[other.xlsx]Sheet1'!$A:$D,Sheet1:Sheet2!A1,'S1:S2'!B2,A1:B2!A1:C4,Table1[[#This Row],[A1]],named_A1,LOG10 (B2),1E3)";
        assert_eq!(
            edit.rewrite_formula(formula, "Sheet1", "Sheet1"),
            formula.replace("LOG10 (B2)", "LOG10 (B1)")
        );
        let last_row = AxisEdit::insert(SheetAxis::Row, CellRef::WORKSHEET_ROWS - 1, 1);
        assert_eq!(
            last_row.rewrite_formula(
                "=A1048576+A1048575:A1048576+1048576:1048576+XFE1+A1048577",
                "S",
                "S"
            ),
            "=#REF!+A1048575:A1048576+#REF!+XFE1+A1048577"
        );
    }

    #[test]
    fn moves_qualified_and_local_references_without_editing_names_or_literals() {
        let edit = AxisEdit::insert(SheetAxis::Row, 0, 2);
        let edited = "O'Brien";
        let other = "Q2";
        let input = r#"=LOG10(A1)+$A1+a$1+$C$9+'O''Brien'!$B2+Q2!C3+"say ""A1"""+范围A1+name.A1+T1[A1]+[book.xlsx]Q2!A1+'[book.xlsx]O''Brien'!A1+S1:S3!A1:B2"#;
        let expected = r#"=LOG10(A3)+$A3+a$3+$C$11+'O''Brien'!$B4+Q2!C3+"say ""A1"""+范围A1+name.A1+T1[A1]+[book.xlsx]Q2!A1+'[book.xlsx]O''Brien'!A1+S1:S3!A1:B2"#;
        assert_eq!(edit.rewrite_formula(input, edited, edited), expected);
        assert_eq!(
            edit.rewrite_formula("=$A1+'o''brien'!B2:C3+Q2!D4", other, edited),
            "=$A1+'o''brien'!B4:C5+Q2!D4"
        );
        assert_eq!(
            edit.rewrite_formula("=Q2!A1 + A1", edited, other),
            "=Q2!A3 + A1"
        );
    }

    #[test]
    fn shrinking_ranges_keep_order_markers_and_surviving_cells_on_both_axes() {
        let rows = AxisEdit::delete(SheetAxis::Row, 1, 2);
        assert_eq!(
            rows.rewrite_formula(
                "=SUM($b$4 : A$2,'Q 1'!B$2:A$4,2:4,$3:$2,A:C,A2,A4)",
                "Q 1",
                "Q 1"
            ),
            "=SUM($b$2 : A$2,'Q 1'!B$2:A$2,2:2,#REF!,A:C,#REF!,A2)"
        );
        let columns = AxisEdit::delete(SheetAxis::Column, 0, 2);
        assert_eq!(
            columns.rewrite_formula("SUM($A:$D,B:A,B2:C5,D$1:$b$9,1:3)", "Sheet1", "Sheet1"),
            "SUM($A:$B,#REF!,A2:A5,B$1:$a$9,1:3)"
        );
        let insert = AxisEdit::insert(SheetAxis::Column, 1, 1);
        assert_eq!(
            insert.rewrite_formula("=SUM(a1:$c$2,$a:$c,$1:$3,A1:XFD4,XFD1)", "A", "A"),
            "=SUM(a1:$d$2,$a:$d,$1:$3,A1:XFD4,#REF!)"
        );
    }

    #[test]
    fn sheet_structure_edits_recalculate_references_and_propagate_deleted_targets() {
        let mut sheet = Sheet::new("Inputs".into());
        sheet.set_cell(0, 0, CellValue::Number(7.));
        sheet.set_formula(0, 1, "=$A$1+1".into());
        sheet.insert_rows(0, 1);
        sheet.recalculate();
        let cell = sheet.get_cell(1, 1).unwrap();
        assert_eq!(cell.formula.as_deref(), Some("=$A$2+1"));
        assert!(matches!(cell.value, CellValue::Number(8.)));
        sheet.delete_cols(0, 1);
        sheet.recalculate();
        let cell = sheet.get_cell(1, 0).unwrap();
        assert_eq!(cell.formula.as_deref(), Some("=#REF!+1"));
        assert!(matches!(&cell.value, CellValue::Error(error) if error == "#REF!"));
        for formula in [
            "=-#REF!",
            "=A2>0",
            "=\"value\"&A2",
            "=SUM(#REF!)",
            "=SUMIF(#REF!,1)",
            "=ROUND(A2+1,2)",
            "=LEN(A2)",
            "=CONCATENATE(A2)",
            "=IFERROR(1/0,#REF!)",
        ] {
            assert!(
                matches!(sheet.evaluate_formula(formula), CellValue::Error(error) if error == "#REF!"),
                "{formula}"
            );
        }
        assert!(matches!(
            sheet.evaluate_formula("=IF(FALSE,#REF!,7)"),
            CellValue::Number(7.)
        ));
        for formula in [
            "=IFERROR(#REF!,7)",
            "=IFERROR(7,#REF!)",
            "=IFERROR(ABS(A2),7)",
        ] {
            assert!(
                matches!(sheet.evaluate_formula(formula), CellValue::Number(7.)),
                "{formula}"
            );
        }
        assert!(
            matches!(sheet.evaluate_formula(r#"=IFERROR("A1 ""B2""",#REF!)"#), CellValue::Text(s) if s == "A1 \"B2\"")
        );
        for (formula, expected) in [
            ("=COUNT(1,#REF!)", 1.),
            ("=COUNTA(1,#REF!)", 2.),
            ("=COUNT(#REF!)", 0.),
            ("=COUNTA(#REF!)", 1.),
        ] {
            assert!(
                matches!(sheet.evaluate_formula(formula), CellValue::Number(value) if value == expected),
                "{formula}"
            );
        }
    }
}
