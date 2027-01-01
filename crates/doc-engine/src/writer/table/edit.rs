//! Structural edits work in physical grid coordinates. A spanning cell owns
//! its blocks exactly once, even when an edit removes its top or left edge.
use super::{MAX_COLUMNS, MAX_SPAN, Slot};
use crate::writer::{Block, Paragraph, Table, TableCell, TableRow};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    RowBefore,
    RowAfter,
    DeleteRow,
    ColumnBefore,
    ColumnAfter,
    DeleteColumn,
    Merge { end_row: usize, end_cell: usize },
    Split,
}

struct Owner {
    row: usize,
    col: usize,
    cell: TableCell,
}

impl Owner {
    fn bottom(&self) -> usize {
        self.row + self.cell.row_span as usize
    }
    fn right(&self) -> usize {
        self.col + self.cell.col_span as usize
    }
    fn shift_borders(&mut self, row: usize, insert: bool) {
        let Some(layout) = &mut self.cell.layout else {
            return;
        };
        let cut = (row - self.row) as u32;
        let edges = &mut layout.continuation_borders;
        if edges.is_empty() && (cut != 0 || insert) {
            return;
        }
        if !insert {
            if cut == 0 {
                layout.borders = edges.remove(&1).unwrap_or_default();
            } else {
                edges.remove(&cut);
            }
        }
        for (offset, border) in edges.split_off(&cut) {
            edges.insert(if insert { offset + 1 } else { offset - 1 }, border);
        }
    }

    fn blank(row: usize, col: usize, style: Option<&TableCell>) -> Self {
        let cell = TableCell {
            blocks: vec![Block::Paragraph(Paragraph {
                id: Uuid::new_v4(),
                runs: Vec::new(),
                alignment: Default::default(),
                spacing: Default::default(),
            })],
            col_span: 1,
            row_span: 1,
            layout: style.and_then(|s| s.layout.clone()),
            background_color: style.and_then(|s| s.background_color.clone()),
        };
        Self { row, col, cell }
    }
}

// A single split must not expand a tiny input into millions of paragraphs.
const MAX_NEW_CELLS: usize = MAX_COLUMNS;

impl Table {
    /// Addresses are owner indices within a row (the same indices as the
    /// document model). Commit the returned table only on success.
    pub fn edited(mut self, row: usize, cell: usize, edit: Edit) -> Result<Self, String> {
        let grid = self.grid()?;
        let width = grid.columns;
        let mut ends = Vec::with_capacity(self.rows.len());
        let mut positions = Vec::with_capacity(self.rows.len());
        for (source, slots) in self.rows.iter().zip(grid.rows) {
            let mut col = source.grid_before as usize;
            let mut offsets = Vec::with_capacity(source.cells.len());
            for slot in slots {
                let owner = match slot {
                    Slot::Owner(i) => {
                        offsets.push(col);
                        &source.cells[i]
                    }
                    Slot::Continuation(cell, _) => cell,
                };
                col += owner.col_span as usize;
            }
            positions.push(offsets);
            ends.push(col);
        }
        let mut owners = Vec::new();
        let mut starts = Vec::with_capacity(self.rows.len());
        for (row, (source, cols)) in self.rows.iter_mut().zip(positions).enumerate() {
            starts.push(owners.len());
            for (cell, col) in source.cells.drain(..).zip(cols) {
                owners.push(Owner { row, col, cell });
            }
        }
        let index = |r: usize, c: usize| {
            let i = starts.get(r).and_then(|start| start.checked_add(c));
            i.filter(|&i| owners.get(i).is_some_and(|o| o.row == r))
                .ok_or("Missing table cell")
        };
        let start = index(row, cell)?;
        let selected = &owners[start];
        let col = selected.col;
        match edit {
            Edit::RowBefore | Edit::RowAfter => {
                let at = if matches!(edit, Edit::RowBefore) {
                    row
                } else {
                    selected.bottom()
                };
                let model = if at == row { row } else { at - 1 };
                let template = &self.rows[model];
                let mut covered = vec![false; width];
                for item in &mut owners {
                    if item.row >= at {
                        item.row += 1;
                    } else if item.bottom() > at {
                        item.shift_borders(at, true);
                        item.cell.row_span += 1;
                        covered[item.col..item.right()].fill(true);
                    }
                }
                for (x, occupied) in covered
                    .iter()
                    .enumerate()
                    .take(ends[model])
                    .skip(template.grid_before as usize)
                {
                    if !occupied {
                        owners.push(Owner::blank(at, x, None));
                    }
                }
                self.rows.insert(
                    at,
                    TableRow {
                        grid_before: template.grid_before,
                        grid_after: template.grid_after,
                        keep_together: template.keep_together,
                        repeat_header: at < self.repeating_rows(),
                        ..Default::default()
                    },
                );
            }
            Edit::DeleteRow => {
                if self.rows.len() == 1 {
                    return Err("Cannot remove the last row".into());
                }
                self.rows.remove(row);
                owners.retain_mut(|item| {
                    if item.row > row {
                        item.row -= 1;
                    } else if item.bottom() > row {
                        item.shift_borders(row, false);
                        item.cell.row_span -= 1;
                    }
                    item.cell.row_span > 0
                });
            }
            Edit::ColumnBefore | Edit::ColumnAfter => {
                if width >= MAX_COLUMNS {
                    return Err("Too many columns".into());
                }
                let at = if matches!(edit, Edit::ColumnBefore) {
                    col
                } else {
                    selected.right()
                };
                self.column_widths.resize(width, 0.);
                self.column_widths.insert(at, self.column_widths[col]);
                let mut covered = vec![false; self.rows.len()];
                for item in &mut owners {
                    if item.col >= at {
                        item.col += 1;
                    } else if item.right() > at {
                        item.cell.col_span += 1;
                        covered[item.row..item.bottom()].fill(true);
                    }
                }
                let mut inserted = 0;
                for (y, source) in self.rows.iter_mut().enumerate() {
                    if at < source.grid_before as usize {
                        source.grid_before += 1;
                    } else if at > ends[y] {
                        if at <= ends[y] + source.grid_after as usize {
                            source.grid_after += 1;
                        }
                    } else if !covered[y] {
                        inserted += 1;
                        if inserted > MAX_NEW_CELLS {
                            return Err("Too many new cells".into());
                        }
                        owners.push(Owner::blank(y, at, None));
                    }
                }
            }
            Edit::DeleteColumn => {
                if width == 1 {
                    return Err("Cannot remove the last column".into());
                }
                self.column_widths.resize(width, 0.);
                self.column_widths.remove(col);
                for (y, source) in self.rows.iter_mut().enumerate() {
                    if col < source.grid_before as usize {
                        source.grid_before -= 1;
                    } else if (ends[y]..ends[y] + source.grid_after as usize).contains(&col) {
                        source.grid_after -= 1;
                    }
                }
                owners.retain_mut(|item| {
                    if item.col > col {
                        item.col -= 1;
                    } else if item.right() > col {
                        item.cell.col_span -= 1;
                    }
                    item.cell.col_span > 0
                });
            }
            Edit::Split => {
                let (bottom, right) = (selected.bottom(), selected.right());
                let area = (bottom - row) * (right - col);
                if area == 1 || area - 1 > MAX_NEW_CELLS {
                    return Err("Invalid split size".into());
                }
                let inherited = owners[start]
                    .cell
                    .layout
                    .as_mut()
                    .map(|layout| std::mem::take(&mut layout.continuation_borders))
                    .unwrap_or_default();
                owners[start].cell.col_span = 1;
                owners[start].cell.row_span = 1;
                for y in row..bottom {
                    for x in col..right {
                        if (y, x) != (row, col) {
                            let mut owner = Owner::blank(y, x, Some(&owners[start].cell));
                            if y != row
                                && let Some(layout) = &mut owner.cell.layout
                            {
                                layout.borders = inherited
                                    .get(&((y - row) as u32))
                                    .cloned()
                                    .unwrap_or_default();
                            }
                            owners.push(owner);
                        }
                    }
                }
            }
            Edit::Merge { end_row, end_cell } => {
                let end = index(end_row, end_cell)?;
                if end == start {
                    return Err("Select two different cells".into());
                }
                let other = &owners[end];
                let (top, left) = (row.min(end_row), col.min(other.col));
                let (bottom, right) = (
                    selected.bottom().max(other.bottom()),
                    selected.right().max(other.right()),
                );
                if right - left > MAX_SPAN as usize || bottom - top > 65_534 {
                    return Err("Invalid merge size".into());
                }
                let mut area = 0usize;
                let mut blocks = Vec::new();
                for item in &mut owners {
                    if item.row >= bottom
                        || item.bottom() <= top
                        || item.col >= right
                        || item.right() <= left
                    {
                        continue;
                    }
                    if item.row < top
                        || item.col < left
                        || item.bottom() > bottom
                        || item.right() > right
                    {
                        return Err("Selection cuts through a merged cell".into());
                    }
                    area += item.cell.col_span as usize * item.cell.row_span as usize;
                    blocks.append(&mut item.cell.blocks);
                }
                if area != (bottom - top) * (right - left) {
                    return Err("Selection contains omitted cells".into());
                }
                owners.retain(|o| {
                    (o.row, o.col) == (top, left)
                        || !(top..bottom).contains(&o.row)
                        || !(left..right).contains(&o.col)
                });
                let target = owners
                    .iter_mut()
                    .find(|o| (o.row, o.col) == (top, left))
                    .ok_or("Missing merge origin")?;
                target.cell.blocks = blocks;
                target.cell.col_span = (right - left) as u32;
                target.cell.row_span = (bottom - top) as u32;
            }
        }
        owners.sort_unstable_by_key(|o| (o.row, o.col));
        for item in owners {
            self.rows[item.row].cells.push(item.cell);
        }
        if self.grid()?.rows.iter().any(Vec::is_empty) {
            return Err("Edit would leave a row without any cells".into());
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit::*, *};
    use crate::writer::TextRun;

    fn grid(height: usize, width: usize) -> Table {
        let rows = (0..height)
            .map(|y| TableRow {
                cells: (0..width)
                    .map(|x| {
                        let mut c = Owner::blank(y, x, None).cell;
                        let Block::Paragraph(p) = &mut c.blocks[0] else {
                            unreachable!()
                        };
                        p.runs.push(TextRun::plain(format!("{y}{x}")));
                        c
                    })
                    .collect(),
                ..Default::default()
            })
            .collect();
        Table {
            id: Uuid::new_v4(),
            rows,
            borders: Default::default(),
            sizing: Default::default(),
            column_widths: (1..=width).map(|x| x as f32 * 10.).collect(),
        }
    }

    fn contents(table: &Table) -> Vec<Vec<String>> {
        table
            .rows
            .iter()
            .map(|r| {
                r.cells
                    .iter()
                    .map(|c| {
                        c.blocks
                            .iter()
                            .flat_map(|b| match b {
                                Block::Paragraph(p) => p.runs.iter().map(|run| run.text.as_str()),
                                _ => panic!("unexpected content"),
                            })
                            .collect::<Vec<_>>()
                            .join("|")
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn table_edit_preserves_owners_through_crossing_inserts_and_deletes() {
        let mut t = grid(3, 3);
        t.rows[0].repeat_header = true;
        t.rows[0].cells[0].background_color = Some("#fab".into());
        let merged = t
            .edited(
                1,
                1,
                Merge {
                    end_row: 0,
                    end_cell: 0,
                },
            )
            .unwrap();
        assert_eq!(contents(&merged)[0], ["00|01|10|11", "02"]);
        assert_eq!(merged.header_span(), (1, 1));
        let resized = merged
            .clone()
            .edited(0, 1, RowAfter)
            .unwrap()
            .edited(3, 0, ColumnAfter)
            .unwrap();
        let origin = &resized.rows[0].cells[0];
        assert_eq!((origin.row_span, origin.col_span), (3, 3));
        assert_eq!(resized.column_widths, [10., 10., 20., 30.]);
        assert_eq!(contents(&resized)[1], [""]);
        assert!(!resized.rows[1].repeat_header);
        let back = resized
            .edited(1, 0, DeleteRow)
            .unwrap()
            .edited(2, 1, DeleteColumn)
            .unwrap();
        assert_eq!(
            serde_json::to_value(back).unwrap(),
            serde_json::to_value(&merged).unwrap()
        );
        let moved = merged
            .edited(0, 0, DeleteRow)
            .unwrap()
            .edited(0, 0, DeleteColumn)
            .unwrap();
        assert_eq!(
            contents(&moved),
            [vec!["00|01|10|11", "12"], vec!["21", "22"]]
        );
        let cell = &moved.rows[0].cells[0];
        assert_eq!((cell.row_span, cell.col_span), (1, 1));
        assert_eq!(cell.background_color.as_deref(), Some("#fab"));
        assert_eq!(moved.column_widths, [20., 30.]);
    }

    #[test]
    fn table_edit_split_preserves_blocks_and_styles_without_copying_text() {
        let mut table = grid(2, 2);
        table.rows[0].cells[0].background_color = Some("#ffe".into());
        let t = table
            .edited(
                0,
                0,
                Merge {
                    end_row: 1,
                    end_cell: 1,
                },
            )
            .unwrap();
        assert!(t.rows[1].cells.is_empty());
        let t = t.edited(0, 0, Split).unwrap();
        assert_eq!(contents(&t), [vec!["00|01|10|11", ""], vec!["", ""]]);
        let mut ids = std::collections::HashSet::new();
        for c in t.rows.iter().flat_map(|r| &r.cells) {
            assert_eq!(c.background_color.as_deref(), Some("#ffe"));
            for b in &c.blocks {
                let Block::Paragraph(p) = b else {
                    unreachable!()
                };
                assert!(ids.insert(p.id));
            }
        }
        assert_eq!(ids.len(), 7);
    }

    #[test]
    fn table_edit_respects_omissions_and_rejects_partial_rectangles() {
        let mut t = grid(3, 4);
        t.rows[0].grid_before = 1;
        t.rows[0].grid_after = 1;
        t.rows[0].cells = t.rows[0].cells[1..3].to_vec();
        assert!(
            t.clone()
                .edited(
                    0,
                    0,
                    Merge {
                        end_row: 1,
                        end_cell: 0
                    }
                )
                .is_err()
        );
        let mut wider = t.clone().edited(1, 0, ColumnBefore).unwrap();
        wider = wider.edited(1, 4, ColumnAfter).unwrap();
        assert_eq!(
            (wider.rows[0].grid_before, wider.rows[0].grid_after),
            (2, 2)
        );
        assert_eq!(contents(&wider)[0], ["01", "02"]);
        let back = wider
            .edited(1, 0, DeleteColumn)
            .unwrap()
            .edited(1, 4, DeleteColumn)
            .unwrap();
        assert_eq!(contents(&back), contents(&t));
        let t = t
            .edited(
                1,
                1,
                Merge {
                    end_row: 2,
                    end_cell: 2,
                },
            )
            .unwrap();
        assert!(
            t.clone()
                .edited(
                    0,
                    1,
                    Merge {
                        end_row: 2,
                        end_cell: 1
                    }
                )
                .is_err()
        );
        let inserted = t.edited(0, 0, RowBefore).unwrap();
        assert_eq!(contents(&inserted)[0], ["", ""]);
        assert_eq!(inserted.rows[0].grid_before, 1);
    }

    #[test]
    fn table_edit_rejects_missing_targets_empty_axes_and_unbounded_expansion() {
        for action in [
            DeleteColumn,
            DeleteRow,
            Split,
            Merge {
                end_row: 0,
                end_cell: 0,
            },
        ] {
            assert!(grid(1, 1).edited(0, 0, action).is_err());
        }
        assert!(grid(2, 2).edited(0, 2, RowAfter).is_err());
        assert!(grid(2, 2).edited(1, usize::MAX, RowAfter).is_err());
        let mut t = grid(11, 1);
        t.rows[0].cells[0].col_span = 1000;
        t.rows[0].cells[0].row_span = 11;
        for r in &mut t.rows[1..] {
            r.cells.clear();
        }
        assert!(t.edited(0, 0, Split).is_err());
    }
}
