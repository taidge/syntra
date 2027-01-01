use super::*;
use serde_json::Value;

pub const MAX_TABLE_CELLS: usize = 50_000;
pub const MAX_TABLE_AXIS: usize = 1000;

pub struct PositionedCell<'a> {
    pub cell: &'a SlideTableCell,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl SlideTable {
    pub fn validate_grid(&self) -> Result<(), String> {
        self.grid_owners().map(drop)
    }

    /// Row-major index of the owning cell. Sparse native tables can have holes.
    /// Every occupied slot is visited exactly once, including merged rectangles.
    pub fn grid_owners(&self) -> Result<Vec<Option<&SlideTableCell>>, String> {
        self.check_grid()
            .map_err(|reason| format!("Slide table {}: {reason}", self.id))
    }

    fn check_grid(&self) -> Result<Vec<Option<&SlideTableCell>>, String> {
        let table = self;
        let rows = table.row_heights.len();
        let columns = table.column_widths.len();
        if rows > MAX_TABLE_AXIS || columns > MAX_TABLE_AXIS || self.cells.len() > MAX_TABLE_CELLS {
            return Err("cell or axis budget exceeded".into());
        }
        if rows == 0 && columns == 0 && self.cells.is_empty() {
            return Ok(Vec::new());
        }
        if rows == 0 || columns == 0 {
            return Err("incomplete grid".into());
        }
        let grid = rows * columns;
        if !table.width.is_finite()
            || !table.height.is_finite()
            || table.width <= 0.
            || table.height <= 0.
            || table.width > 100_000.
            || table.height > 100_000.
            || !table.x.is_finite()
            || !table.y.is_finite()
            || table.x.abs() > 10_000_000.
            || table.y.abs() > 10_000_000.
            || !table.rotation.is_finite()
        {
            return Err("Native table has invalid finite geometry".into());
        }
        if table
            .column_widths
            .iter()
            .chain(&table.row_heights)
            .any(|n| !n.is_finite() || *n <= 0. || *n > 10_000_000.)
        {
            return Err("Native table grid dimensions must be finite and positive".into());
        }
        let mut owners = vec![None; grid];
        for cell in &table.cells {
            let row_end = cell
                .row
                .checked_add(cell.row_span)
                .filter(|n| cell.row_span > 0 && *n <= rows)
                .ok_or("Native table owner row/span is outside the grid")?;
            let column_end = cell
                .column
                .checked_add(cell.column_span)
                .filter(|n| cell.column_span > 0 && *n <= columns)
                .ok_or("Native table owner column/span is outside the grid")?;
            if cell.row >= rows || cell.column >= columns {
                return Err("Native table owner is outside the grid".into());
            }
            for row in cell.row..row_end {
                for column in cell.column..column_end {
                    let owner = &mut owners[row * columns + column];
                    if owner.replace(cell).is_some() {
                        return Err("Native table merge owners overlap".into());
                    }
                }
            }
        }
        Ok(owners)
    }
}

/// Rotate cell centres around the table centre while retaining borrowed content.
pub fn table_render_cells(table: &SlideTable) -> Result<Vec<PositionedCell<'_>>, String> {
    table.validate_grid()?;
    if table.cells.is_empty() {
        return Ok(vec![]);
    }
    fn positions(sizes: &[f32], extent: f32) -> Vec<f64> {
        let scale = f64::from(extent) / sizes.iter().copied().map(f64::from).sum::<f64>();
        let mut result = vec![0.];
        let mut sum = 0.;
        for size in sizes {
            sum += f64::from(*size);
            result.push(sum * scale);
        }
        result
    }
    let cols = positions(&table.column_widths, table.width);
    let rows = positions(&table.row_heights, table.height);
    let (sin, cos) = table.rotation.to_radians().sin_cos();
    let (cx, cy) = (table.width / 2., table.height / 2.);
    Ok(table
        .cells
        .iter()
        .map(|cell| {
            let (left, top) = (cols[cell.column], rows[cell.row]);
            let (width, height) = (
                (cols[cell.column + cell.column_span] - left) as f32,
                (rows[cell.row + cell.row_span] - top) as f32,
            );
            let (mx, my) = (left as f32 + width / 2. - cx, top as f32 + height / 2. - cy);
            PositionedCell {
                cell,
                x: table.x + cx + mx * cos - my * sin - width / 2.,
                y: table.y + cy + mx * sin + my * cos - height / 2.,
                width,
                height,
            }
        })
        .collect())
}

/// Shared JSON boundary for the slide canvas and PDF. Validate the entire grid
/// before emitting a cell so neither renderer can silently draw a partial table.
pub fn render_table(
    value: &Value,
    colors: LayerColors<'_>,
    mut emit: impl FnMut(Value) -> Result<(), String>,
) -> Result<(), String> {
    let id = value["id"].as_str().unwrap_or("unknown");
    for (field, limit) in [
        ("cells", MAX_TABLE_CELLS),
        ("column_widths", MAX_TABLE_AXIS),
        ("row_heights", MAX_TABLE_AXIS),
    ] {
        if value[field].as_array().is_some_and(|v| v.len() > limit) {
            return Err(format!("Slide table {id}: cell or axis budget exceeded"));
        }
    }
    let mut table = SlideTable::deserialize(value).map_err(|e| format!("Slide table {id}: {e}"))?;
    colors.table_text(&mut table.cells);
    for layout in table_render_cells(&table)? {
        let cell = layout.cell;
        emit(
            serde_json::json!({"type":"TextBox","id":format!("{}-{}-{}",table.id,cell.row,cell.column),"x":layout.x,"y":layout.y,"width":layout.width,"height":layout.height,"rotation":table.rotation,"content":cell.content,"background_color":cell.background_color,"border":null,"padding":0.,"text_layout":cell.text_layout,"cell_borders":cell.borders}),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_budget_empty_and_invalid_span() {
        let mut t = SlideTable {
            id: Uuid::new_v4(),
            x: 0.,
            y: 0.,
            width: 250.,
            height: 200.,
            rotation: 0.,
            column_widths: vec![1.; 250],
            row_heights: vec![1.; 200],
            cells: vec![],
        };
        assert!(table_render_cells(&t).unwrap().is_empty());
        t.cells = (0..MAX_TABLE_CELLS)
            .map(|i| SlideTableCell {
                text_levels: Default::default(),
                row: i / 250,
                column: i % 250,
                row_span: 1,
                column_span: 1,
                content: vec![],
                background_color: None,
                borders: Default::default(),
                text_layout: SlideTextLayout {
                    clip_horizontal: false,
                    vertical_overflow: VerticalOverflow::Overflow,
                    wrap: false,
                    vertical_alignment: "top".into(),
                    inset_left: 0.,
                    inset_top: 0.,
                    inset_bottom: 0.,
                    inset_right: 0.,
                },
            })
            .collect();
        assert_eq!(table_render_cells(&t).unwrap().len(), 50_000);
        t.cells.push(t.cells[0].clone());
        assert!(t.validate_grid().unwrap_err().contains("budget"));
        t.cells.pop();
        t.cells.last_mut().unwrap().column_span = usize::MAX;
        let error = t.validate_grid().unwrap_err();
        assert!(error.contains("column/span") && error.contains(&t.id.to_string()));
    }
}
