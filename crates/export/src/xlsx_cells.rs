//! Sparse SpreadsheetML values and formulas, from the same nodes as styles and arrays.
use super::*;
use std::borrow::Cow;

pub(super) fn row_index(row: &Node, next: u32) -> Result<u32, String> {
    let n = match row.attr("r") {
        Some(r) => r
            .parse::<u32>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or("Invalid row number")?,
        None => next,
    };
    if n < next {
        return Err("Duplicate or out-of-order worksheet row".into());
    }
    if n >= CellRef::WORKSHEET_ROWS {
        return Err("Worksheet row exceeds coordinate bounds".into());
    }
    Ok(n)
}

pub(super) fn address(cell: &Node, row: u32, next: u32) -> Result<CellRef, String> {
    let pos = match cell.attr("r") {
        Some(s) => CellRef::from_a1(s).ok_or("Invalid cell address")?,
        None => CellRef::new(row, next),
    };
    if pos.row != row || pos.col >= CellRef::WORKSHEET_COLUMNS {
        return Err(format!(
            "Cell {} outside worksheet or its containing row",
            pos.to_a1()
        ));
    }
    Ok(pos)
}

// ST_Xstring escapes use UTF-16 units. Decode once so _x005F_x0041_
// remains the literal string "_x0041_". Phonetic guides are not cell text.
fn unit(s: &str) -> Option<u16> {
    let digits = s.strip_prefix("_x")?.get(..5)?.strip_suffix('_')?;
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(digits, 16).ok()
}

pub(super) fn decode(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_owned();
    }
    let mut decoded = String::with_capacity(s.len());
    let mut tail = s;
    while let Some(start) = tail.find("_x") {
        decoded.push_str(&tail[..start]);
        tail = &tail[start..];
        if unit(tail).is_none() {
            decoded.push('_');
            tail = &tail[1..];
            continue;
        }
        let units = std::iter::from_fn(|| {
            let u = unit(tail)?;
            tail = &tail[7..];
            Some(u)
        });
        decoded.extend(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
    }
    decoded.push_str(tail);
    decoded
}

pub(in crate::xlsx) fn encode(s: &str) -> Cow<'_, str> {
    use std::fmt::Write;
    let mut escaped = String::new();
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if (c == '_' && unit(&s[i..]).is_some())
            || (c < ' ' && !matches!(c, '\t' | '\n'))
            || matches!(c, '\u{fffe}' | '\u{ffff}')
        {
            escaped.push_str(&s[start..i]);
            write!(escaped, "_x{:04X}_", c as u32).unwrap();
            start = i + c.len_utf8();
        }
    }
    if start == 0 {
        return Cow::Borrowed(s);
    }
    escaped.push_str(&s[start..]);
    Cow::Owned(escaped)
}

pub(super) struct Values {
    shared: Vec<(String, Vec<TextRun>)>,
    remaining: usize,
}

impl Values {
    pub(super) fn new(table: Option<Node>, colors: &[String], warnings: &mut Vec<String>) -> Self {
        let shared = table
            .into_iter()
            .flat_map(|n| n.children)
            .filter(|n| n.name == "si")
            .map(|n| rich_text(&n, colors, warnings))
            .collect();
        Self {
            shared,
            remaining: syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES,
        }
    }

    fn reserve(&mut self, amount: usize) -> Result<(), String> {
        self.remaining = self
            .remaining
            .checked_sub(amount)
            .ok_or("Expanded cell contents exceed workbook budget")?;
        Ok(())
    }

    pub(super) fn cell(
        &mut self,
        node: &Node,
        colors: &[String],
        warnings: &mut Vec<String>,
    ) -> Result<Cell, String> {
        let mut text_runs = Vec::new();
        let raw = node.child("v").map(|v| v.text.as_str());
        let value = match (node.attr("t").unwrap_or("n"), raw) {
            ("inlineStr", _) => {
                let (text, runs) = node
                    .child("is")
                    .map(|n| rich_text(n, colors, warnings))
                    .unwrap_or_default();
                text_runs = runs;
                CellValue::Text(text)
            }
            ("n" | "s" | "d" | "str" | "e" | "b", None) | ("n", Some("")) => CellValue::Empty,
            ("n", Some(v)) => CellValue::Number(
                v.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or("Invalid number")?,
            ),
            ("s", Some(v)) => {
                let i = v
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|&i| i < self.shared.len())
                    .ok_or("Unresolved shared string index")?;
                let (text, runs) = &self.shared[i];
                let cost = text.len() + std::mem::size_of_val(runs.as_slice());
                if cost > self.remaining {
                    return Err("Expanded shared strings exceed workbook budget".into());
                }
                text_runs = runs.clone();
                CellValue::Text(text.clone())
            }
            ("str", Some(v)) => CellValue::Text(decode(v)),
            ("d", Some(v)) => CellValue::Date(v.to_owned()),
            ("e", Some(v)) => CellValue::Error(v.to_owned()),
            ("b", Some(v)) => CellValue::Boolean(match v.trim() {
                "0" | "false" => false,
                "1" | "true" => true,
                _ => return Err("Invalid boolean".into()),
            }),
            (kind, _) => return Err(format!("Unknown cell type {kind}")),
        };
        let bytes = match &value {
            CellValue::Text(s) | CellValue::Date(s) | CellValue::Error(s) => s.len(),
            _ => 0,
        };
        self.reserve(bytes + std::mem::size_of_val(text_runs.as_slice()))?;
        Ok(Cell {
            value,
            formula: None,
            array: None,
            format: CellFormat::default(),
            comment: None,
            text_runs,
        })
    }
}

#[derive(Default)]
pub(super) struct Formulas {
    anchors: BTreeMap<u32, (CellRef, Option<(CellRef, CellRef)>)>,
    pending: Vec<(CellRef, u32)>,
}

impl Formulas {
    pub(super) fn read(&mut self, pos: &CellRef, node: &Node) -> Result<Option<String>, String> {
        let text = node.text.trim_start_matches('=');
        if node.attr("t") == Some("shared") {
            let id = node
                .attr("si")
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or("Invalid shared formula ID")?;
            if text.is_empty() {
                self.pending.push((pos.clone(), id));
                return Ok(None);
            }
            let bounds = node
                .attr("ref")
                .map(|s| {
                    range(s)
                        .filter(|(a, b)| contains(a, b, pos))
                        .ok_or("Invalid shared formula range")
                })
                .transpose()?;
            if self.anchors.insert(id, (pos.clone(), bounds)).is_some() {
                return Err("Duplicate shared formula anchor".into());
            }
        }
        Ok((!text.is_empty()).then(|| format!("={text}")))
    }

    pub(super) fn finish(self, sheet: &mut Sheet, values: &mut Values) -> Result<(), String> {
        for (pos, id) in self.pending {
            let (origin, bounds) = self
                .anchors
                .get(&id)
                .ok_or("Missing shared formula anchor")?;
            if bounds.as_ref().is_some_and(|(a, b)| !contains(a, b, &pos)) {
                return Err("Cell outside shared formula range".into());
            }
            let template = sheet.cells[origin]
                .formula
                .as_deref()
                .ok_or("Missing shared formula")?;
            let expanded = calamine::expand_shared_formula(
                template,
                (origin.row, origin.col),
                (pos.row, pos.col),
            )
            .map_err(|e| e.to_string())?;
            values.reserve(expanded.len())?;
            sheet.import_formula(pos.row, pos.col, expanded);
        }
        Ok(())
    }
}
fn contains(a: &CellRef, b: &CellRef, p: &CellRef) -> bool {
    (a.row..=b.row).contains(&p.row) && (a.col..=b.col).contains(&p.col)
}
