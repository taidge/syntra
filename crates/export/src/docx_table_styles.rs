//! Resolve table and conditional cell styles at import, edge by edge.
//! Export writes effective formatting without requiring the source styles part.
use super::borders;
use super::{BytesStart, Table, TextFlow, attr_val, text_flow};
use crate::ooxml_import::{Node, parse};
use std::collections::{HashMap, HashSet};
use syntra_doc_engine::writer::table::{Borders, Slot};

#[derive(Default)]
pub(super) struct Styles {
    default: Option<String>,
    entries: HashMap<String, Style>,
}

#[derive(Default)]
struct Style {
    parent: Option<String>,
    directions: HashMap<String, TextFlow>,
    table_edges: Borders,
    cell_edges: HashMap<String, Borders>,
    row_band: Option<usize>,
    col_band: Option<usize>,
}

fn band(value: Option<&str>) -> Option<usize> {
    value?.parse().ok().filter(|&n| n > 0)
}

fn inherit(edges: &mut Borders, source: &Borders) {
    for (edge, line) in source {
        edges.entry(*edge).or_insert_with(|| line.clone());
    }
}

impl Style {
    fn read_cell(&mut self, kind: &str, node: &Node) -> Result<(), String> {
        if let Some(properties) = node.child("tcPr") {
            if let Some(flow) = properties.child("textDirection") {
                self.directions
                    .insert(kind.to_owned(), text_flow(flow.attr("val"))?);
            }
            if let Some(edges) = properties.child("tcBorders") {
                self.cell_edges
                    .insert(kind.to_owned(), borders::from_style(edges)?);
            }
        }
        Ok(())
    }
}

impl Styles {
    pub(super) fn insert(&mut self, id: String, xml: &str) -> Result<(), String> {
        let node = parse(xml)?;
        if node.flag("default") == Some(true) {
            self.default = Some(id.clone());
        }
        let mut style = Style {
            parent: node
                .child("basedOn")
                .and_then(|p| p.attr("val"))
                .map(str::to_owned),
            ..Default::default()
        };
        style.read_cell("wholeTable", &node)?;
        if let Some(properties) = node.child("tblPr") {
            if let Some(edges) = properties.child("tblBorders") {
                style.table_edges = borders::from_style(edges)?;
            }
            let size = |name| band(properties.child(name)?.attr("val"));
            style.row_band = size("tblStyleRowBandSize");
            style.col_band = size("tblStyleColBandSize");
        }
        for part in node.children.iter().filter(|c| c.name == "tblStylePr") {
            if let Some(kind) = part.attr("type") {
                style.read_cell(kind, part)?;
            }
        }
        self.entries.insert(id, style);
        Ok(())
    }

    fn resolve(&self, name: Option<&str>) -> Result<Style, String> {
        let mut style = Style::default();
        let mut next = name.or(self.default.as_deref());
        let mut seen = HashSet::new();
        while let Some(id) = next
            && let Some(entry) = self.entries.get(id)
        {
            if !seen.insert(id) {
                return Err("Cyclic DOCX table style inheritance".into());
            }
            for (kind, &flow) in &entry.directions {
                style.directions.entry(kind.clone()).or_insert(flow);
            }
            inherit(&mut style.table_edges, &entry.table_edges);
            for (kind, edges) in &entry.cell_edges {
                inherit(style.cell_edges.entry(kind.clone()).or_default(), edges);
            }
            style.row_band = style.row_band.or(entry.row_band);
            style.col_band = style.col_band.or(entry.col_band);
            next = entry.parent.as_deref();
        }
        Ok(style)
    }
}

const FIRST_ROW: u16 = 0x20;
const LAST_ROW: u16 = 0x40;
const FIRST_COL: u16 = 0x80;
const LAST_COL: u16 = 0x100;
const NO_ROWS: u16 = 0x200;
const NO_COLS: u16 = 0x400;

#[derive(Default)]
pub(super) struct Look {
    style: Option<String>,
    flags: u16,
    row_band: Option<usize>,
    col_band: Option<usize>,
}

impl Look {
    pub(super) fn read(&mut self, e: &BytesStart<'_>) {
        let value = attr_val(e, b"val");
        match e.local_name().as_ref() {
            b"tblStyle" => self.style = value,
            b"tblStyleRowBandSize" => self.row_band = band(value.as_deref()),
            b"tblStyleColBandSize" => self.col_band = band(value.as_deref()),
            b"tblLook" => {
                self.flags = value
                    .and_then(|v| u16::from_str_radix(&v, 16).ok())
                    .unwrap_or_default();
                for (name, flag) in [
                    ("firstRow", FIRST_ROW),
                    ("lastRow", LAST_ROW),
                    ("firstColumn", FIRST_COL),
                    ("lastColumn", LAST_COL),
                    ("noHBand", NO_ROWS),
                    ("noVBand", NO_COLS),
                ] {
                    if let Some(value) = attr_val(e, name.as_bytes()) {
                        if matches!(value.as_str(), "1" | "true" | "on") {
                            self.flags |= flag;
                        } else {
                            self.flags &= !flag;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn apply(self, table: &mut Table, styles: &Styles) -> Result<(), String> {
        let style = styles.resolve(self.style.as_deref())?;
        inherit(&mut table.borders, &style.table_edges);
        let grid = table.grid()?;
        if style.directions.is_empty() && style.cell_edges.is_empty() {
            return Ok(());
        }
        let enabled = |flag| self.flags & flag != 0;
        let headers = if enabled(FIRST_ROW) {
            table.repeating_rows().max(1)
        } else {
            0
        };
        let row_band = self.row_band.or(style.row_band).unwrap_or(1);
        let col_band = self.col_band.or(style.col_band).unwrap_or(1);
        let mut updates = Vec::new();
        for (r, slots) in grid.rows.iter().enumerate() {
            let row = &table.rows[r];
            let first_row = enabled(FIRST_ROW) && (r == 0 || row.repeat_header);
            let mut col = row.grid_before as usize;
            for slot in slots {
                let index = match *slot {
                    Slot::Continuation(owner, _) => {
                        col += owner.col_span as usize;
                        continue;
                    }
                    Slot::Owner(i) => i,
                };
                let cell = &row.cells[index];
                let start = col;
                col += cell.col_span as usize;
                let first_col = enabled(FIRST_COL) && start == 0;
                let last_col = enabled(LAST_COL) && col == grid.columns;
                let last_row = enabled(LAST_ROW) && r + cell.row_span as usize == grid.rows.len();
                // ECMA-376 Part 1 §17.7.6.6, highest precedence first.
                let x = start.saturating_sub(usize::from(enabled(FIRST_COL))) / col_band;
                let y = r.saturating_sub(headers) / row_band;
                let candidates = [
                    (last_row && last_col, "seCell"),
                    (last_row && first_col, "swCell"),
                    (first_row && last_col, "neCell"),
                    (first_row && first_col, "nwCell"),
                    (last_col, "lastCol"),
                    (first_col, "firstCol"),
                    (last_row, "lastRow"),
                    (first_row, "firstRow"),
                    (!enabled(NO_ROWS), ["band1Horz", "band2Horz"][y % 2]),
                    (!enabled(NO_COLS), ["band1Vert", "band2Vert"][x % 2]),
                    (true, "wholeTable"),
                ];
                let mut flow = None;
                let mut edges = Borders::new();
                for (_, name) in candidates.into_iter().filter(|(on, _)| *on) {
                    flow = flow.or_else(|| style.directions.get(name).copied());
                    if let Some(rules) = style.cell_edges.get(name) {
                        inherit(&mut edges, rules);
                    }
                }
                if flow.is_some() || !edges.is_empty() {
                    updates.push((r, index, flow, edges));
                }
            }
        }
        for (r, i, flow, edges) in updates {
            let layout = table.rows[r].cells[i].layout.get_or_insert_default();
            layout.text_flow = layout.text_flow.or(flow);
            for (edge, line) in edges {
                layout.borders.entry(edge).or_insert(line);
            }
        }
        Ok(())
    }
}
