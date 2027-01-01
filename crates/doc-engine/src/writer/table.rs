//! Word omits vertical continuations from the editable row. Keep revision
//! addresses in owner-cell space and reconstruct the physical grid only here.
mod edit;
pub use edit::Edit;

use super::{Table, TableCell};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Preferred table width is independent of the grid, including after
/// column edits. Word stores percentages in fiftieths of one percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Width {
    Auto,
    Nil,
    Twips(u32),
    Percent50(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Fixed,
    Autofit,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sizing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<Width>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
}

impl Sizing {
    pub fn is_empty(&self) -> bool {
        self.width.is_none() && self.layout.is_none()
    }
}

/// Ordered as in CT_TblBorders and CT_TcBorders. An absent edge inherits;
/// explicit "nil" and "none" participate in border conflict resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Edge {
    Top,
    Left,
    Bottom,
    Right,
    InsideH,
    InsideV,
    Tl2br,
    Tr2bl,
}

// A conditional table style can supply the same line to every cell.
pub type Borders = BTreeMap<Edge, std::sync::Arc<Border>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Border {
    pub style: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eighths_pt: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_tint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_shade: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_pt: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<bool>,
}

pub const MAX_COLUMNS: usize = 10_000;
pub const MAX_SPAN: u32 = 1000;

pub enum Slot<'a> {
    Owner(usize),
    /// Original owner and number of rows left, including this one.
    Continuation(&'a TableCell, u32),
}

pub struct Grid<'a> {
    pub columns: usize,
    pub rows: Vec<Vec<Slot<'a>>>,
}

impl Table {
    pub fn repeating_rows(&self) -> usize {
        self.rows.iter().take_while(|r| r.repeat_header).count()
    }

    /// Repeating rows and the number of data rows covered by their merges.
    pub fn header_span(&self) -> (usize, usize) {
        let count = self.repeating_rows();
        let overhang = self.rows[..count]
            .iter()
            .enumerate()
            .flat_map(|(i, row)| {
                row.cells
                    .iter()
                    .map(move |cell| (cell.row_span as usize).saturating_sub(count - i))
            })
            .max()
            .unwrap_or_default();
        (count, overhang)
    }

    /// Sweep active merges by their left edge, without allocating a dense grid.
    pub fn grid(&self) -> Result<Grid<'_>, String> {
        let mut active = BTreeMap::<usize, (usize, &TableCell)>::new();
        let mut columns = self.column_widths.len();
        if columns > MAX_COLUMNS {
            return Err("Too many table columns".into());
        }
        let mut rows = Vec::with_capacity(self.rows.len());
        let mut remaining = 1_000_000usize;
        for (r, row) in self.rows.iter().enumerate() {
            let error = |reason| format!("Table {} row {}: {reason}", self.id, r + 1);
            if row.grid_before > MAX_SPAN || row.grid_after > MAX_SPAN {
                return Err(error("invalid omitted column count"));
            }
            let mut column = row.grid_before as usize;
            let mut next = BTreeMap::new();
            let mut cells = row.cells.iter().enumerate();
            let mut slots = Vec::new();
            let mut continuations = active.into_iter().peekable();
            while cells.len() > 0 || continuations.len() > 0 {
                remaining = remaining
                    .checked_sub(1)
                    .ok_or_else(|| error("expanded cell limit"))?;
                if let Some(&(start, (end, owner))) = continuations.peek() {
                    if start < column {
                        return Err(error("cell overlaps vertical merge"));
                    }
                    if start == column {
                        continuations.next();
                        slots.push(Slot::Continuation(owner, (end - r) as u32));
                        if r + 1 < end {
                            next.insert(start, (end, owner));
                        }
                        column += owner.col_span as usize;
                        continue;
                    }
                }
                let (index, cell) = cells
                    .next()
                    .ok_or_else(|| error("gap before vertical merge"))?;
                if !(1..=MAX_SPAN).contains(&cell.col_span)
                    || !(1..=65_534).contains(&cell.row_span)
                    || cell.row_span as usize > self.rows.len() - r
                {
                    return Err(error("invalid merge extent"));
                }
                if let Some(layout) = &cell.layout
                    && layout
                        .continuation_borders
                        .keys()
                        .any(|offset| *offset == 0 || *offset >= cell.row_span)
                {
                    return Err(error("border outside merged rows"));
                }
                slots.push(Slot::Owner(index));
                if cell.row_span > 1 {
                    next.insert(column, (r + cell.row_span as usize, cell));
                }
                column += cell.col_span as usize;
                if column > MAX_COLUMNS {
                    return Err(error("too many grid columns"));
                }
            }
            column += row.grid_after as usize;
            if column > MAX_COLUMNS {
                return Err(error("too many grid columns"));
            }
            columns = columns.max(column);
            rows.push(slots);
            active = next;
        }
        Ok(Grid { columns, rows })
    }
}
