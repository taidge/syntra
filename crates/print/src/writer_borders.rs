use super::*;
use Edge::*;
use table::{Borders, Edge, Grid, Slot};

const SIDES: [(Edge, &str); 4] = [
    (Top, "top"),
    (Right, "right"),
    (Bottom, "bottom"),
    (Left, "left"),
];

fn has_borders(cell: &TableCell) -> bool {
    cell.layout
        .as_ref()
        .is_some_and(|l| !l.borders.is_empty() || !l.continuation_borders.is_empty())
}

/// Resolve table defaults on the original grid, before row groups, repeated
/// headers or page cuts can turn an interior edge into a false outside edge.
pub(super) struct TablePaint<'a> {
    borders: &'a Borders,
    edges: HashMap<*const TableCell, [Edge; 4]>,
}

impl<'a> TablePaint<'a> {
    pub(super) fn new(table: &'a Table) -> Self {
        let grid = (!table.borders.is_empty()
            || table.rows.iter().flat_map(|r| &r.cells).any(has_borders))
        .then(|| table.grid().ok())
        .flatten();
        Self::from_grid(table, grid.as_ref())
    }

    pub(super) fn from_grid(table: &'a Table, grid: Option<&Grid<'_>>) -> Self {
        let mut paint = Self {
            borders: &table.borders,
            edges: HashMap::new(),
        };
        let Some(grid) = grid else { return paint };
        for (i, (row, slots)) in table.rows.iter().zip(&grid.rows).enumerate() {
            let mut x = row.grid_before as usize;
            for slot in slots {
                let cell = match *slot {
                    Slot::Continuation(owner, _) => {
                        x += owner.col_span as usize;
                        continue;
                    }
                    Slot::Owner(index) => &row.cells[index],
                };
                let end = x + cell.col_span as usize;
                let edges = [
                    if i == 0 { Top } else { InsideH },
                    if end == grid.columns { Right } else { InsideV },
                    if i + cell.row_span as usize == grid.rows.len() {
                        Bottom
                    } else {
                        InsideH
                    },
                    if x == 0 { Left } else { InsideV },
                ];
                if !table.borders.is_empty() || has_borders(cell) {
                    paint.edges.insert(cell, edges);
                }
                x = end;
            }
        }
        paint
    }

    pub(super) fn write(
        &self,
        cell: &TableCell,
        offset: u32,
        span: u32,
        out: &mut String,
        mut vectors: Option<&mut String>,
    ) {
        let defaults = self.edges.get(&std::ptr::from_ref(cell));
        for (index, (edge, side)) in SIDES.into_iter().enumerate() {
            if (edge == Top && offset != 0) || (edge == Bottom && offset + span < cell.row_span) {
                continue;
            }
            let physical = if edge == Bottom {
                cell.row_span.saturating_sub(1)
            } else {
                offset
            };
            let direct = cell.layout.as_ref().and_then(|layout| {
                layout
                    .continuation_borders
                    .get(&physical)
                    .and_then(|row| row.get(&edge))
                    .or_else(|| layout.borders.get(&edge))
            });
            let Some(line) = direct.or_else(|| self.borders.get(&defaults?[index])) else {
                continue;
            };
            let mut width = line.eighths_pt.unwrap_or(4).clamp(1, 96) as f32 / 8.;
            let style = match line.style.as_str() {
                "nil" | "none" => continue,
                "double" => {
                    width *= 3.;
                    "double"
                }
                "dotted" => "dotted",
                "dashed" | "dotDash" | "dotDotDash" | "dashSmallGap" | "dashDotStroked" => "dashed",
                "inset" => "inset",
                "outset" => "outset",
                _ => "solid",
            };
            let rgb = line
                .color
                .as_deref()
                .filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
                .unwrap_or("000000");
            // Chrome snaps CSS borders to whole pixels even in vector PDFs.
            // Preserve the layout border, but draw fractional outside dashes
            // as paths. Shared edges still need CSS border conflict resolution.
            if let Some(svg) = vectors.as_deref_mut()
                && style == "dashed"
                && (width * 8.) % 6. != 0.
                && defaults.is_some_and(|sides| sides[index] == edge)
            {
                write!(out, "border-{side}:{width}pt dashed transparent;").unwrap();
                let end = match edge {
                    Top => r#"x2="100%""#,
                    Right => r#"x1="100%" x2="100%" y2="100%""#,
                    Bottom => r#"y1="100%" x2="100%" y2="100%""#,
                    Left => r#"y2="100%""#,
                    _ => unreachable!(),
                };
                write!(svg, r##"<line {end} stroke="#{rgb}" stroke-width="{width}pt" stroke-dasharray="{}pt {}pt"/>"##, width*3.,width*2.).unwrap();
            } else {
                write!(out, "border-{side}:{width}pt {style} #{rgb};").unwrap();
            }
        }
    }
}

/// Editor requests contain only grid geometry and formatting, in owner order.
pub fn writer_table_borders(table: &Table) -> Vec<String> {
    let paint = TablePaint::new(table);
    table
        .rows
        .iter()
        .flat_map(|r| &r.cells)
        .map(|cell| {
            let mut css = String::new();
            paint.write(cell, 0, cell.row_span, &mut css, None);
            css
        })
        .collect()
}
