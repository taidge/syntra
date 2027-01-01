//! Side-by-side paragraphs and nested tables share page boundaries.
//! Measure each story in its real cell before choosing cuts.
use super::*;

// Source row group, cell, first paragraph or grid row, and count. These
// survive rebanding, unlike the measured row or probe number.
pub(super) type CellKey = (usize, usize, usize, usize);

pub(super) struct Cell {
    candidate: Option<CellKey>,
    column: usize,
    probe: usize,
    covered: Option<usize>,
    tail: Option<usize>,
    head: Option<usize>,
}

impl Cell {
    fn height(&self, positions: &[PageProbe]) -> Option<f32> {
        let top = positions[self.probe];
        let bottom = positions[self.probe + 1];
        let h = bottom.y + bottom.height - top.y
            + self.covered.map_or(0., |i| positions[i].height)
            + self.tail.map_or(0., |i| positions[i].height);
        (top.page == bottom.page && h > 0. && h.is_finite()).then_some(h)
    }
}

#[derive(Default)]
pub(super) struct ColumnHeights {
    heights: Vec<f32>,
    tallest: f32,
}

impl ColumnHeights {
    // The next set of rows consumes only the increase in the tallest
    // column. On a fresh page it needs its entire height again.
    pub(super) fn push(
        &mut self,
        cells: &[Cell],
        probes: &[PageProbe],
        append: bool,
        minimum: f32,
    ) -> Option<(f32, f32)> {
        if !append {
            self.heights.clear();
            self.tallest = 0.;
        }
        let previous = self.tallest;
        // Further bands first fill the slack in the original row. A
        // continuation on a later page has no minimum of its own.
        let mut fresh = minimum;
        self.tallest = self.tallest.max(minimum);
        for cell in cells {
            let h = cell.height(probes)?;
            let head = cell.head.map_or(0., |p| probes[p].height);
            fresh = fresh.max(h + head);
            if cell.column >= self.heights.len() {
                self.heights.resize(cell.column + 1, 0.);
            }
            self.heights[cell.column] += h + if append { 0. } else { head };
            self.tallest = self.tallest.max(self.heights[cell.column]);
        }
        Some((fresh, fresh - (self.tallest - previous)))
    }
}

// Each pair is a cell index and the exclusive end of a range of row groups.
// Finished columns disappear from the schedule, not from the outer grid.
pub(super) type Bands = Vec<Vec<(usize, usize)>>;

fn bands(columns: &[Vec<f32>]) -> Bands {
    let mut active: Vec<_> = (0..columns.len()).map(|column| (column, 0, 0f32)).collect();
    let mut result = Vec::new();
    while !active.is_empty() {
        let mut band = Vec::new();
        let edge = active
            .iter()
            .map(|&(c, i, y)| y + columns[c][i])
            .fold(0f32, f32::max);
        active.retain_mut(|(c, i, y)| {
            let rows = &columns[*c];
            while *i < rows.len() && *y + rows[*i] <= edge + 0.5 {
                *y += rows[*i];
                *i += 1;
            }
            band.push((*c, *i));
            *i < rows.len()
        });
        result.push(band);
    }
    result
}

impl PageFlow {
    // Probe paragraph chains and merged row groups intact first. Only a
    // group that exceeds a fresh sheet can split. For one tall paragraph
    // ask the browser for the actual wraps at this cell width.
    pub(super) fn expand_cells(
        &mut self,
        probes: &[PageProbe],
        heights: &[f32],
        overflow: &BTreeSet<usize>,
        starts: &mut BTreeMap<usize, Vec<body::Point>>,
    ) -> Result<bool, String> {
        if !self.bands.is_empty() {
            return Ok(false);
        }
        let mut changed = false;
        for (i, row) in self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.cells.is_empty())
        {
            let header = row.frame_height(probes);
            let footer = if overflow.contains(&i) {
                NOTE_START
            } else {
                footer_space(self.note_heights(i, heights))
            };
            for cell in &row.cells {
                let Some(key) = cell.candidate else { continue };
                if let Some(cuts) = self.cell_cuts.get_mut(&key) {
                    let mut lines = starts
                        .remove(&cell.probe)
                        .ok_or("Missing measured cell lines")?;
                    if body::keep_pairs(&mut lines) {
                        *cuts = lines;
                        changed = true;
                    }
                } else if cell.height(probes).is_none_or(|h| {
                    h + cell.head.map_or(0., |p| probes[p].height) + header + footer > row.height
                }) {
                    self.cell_cuts.insert(key, Vec::new());
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    pub(super) fn measure_cells(
        &mut self,
        tables: &[std::ops::Range<usize>],
        probes: &[PageProbe],
    ) -> Option<bool> {
        if !self.bands.is_empty() || tables.is_empty() {
            return Some(false);
        }
        let mut changed = false;
        for range in tables {
            let mut columns = vec![Vec::new(); self.rows[range.start].cells.len()];
            for row in &self.rows[range.clone()] {
                for cell in &row.cells {
                    columns[cell.column].push(cell.height(probes)?);
                }
            }
            // The initial schedule takes one group from each active
            // column. Reuse its probes unless a column now advances faster.
            let schedule = bands(&columns);
            changed |= schedule
                .iter()
                .enumerate()
                .any(|(i, band)| band.iter().any(|&(_, end)| end != i + 1));
            self.bands.push(schedule);
        }
        Some(changed)
    }
}

fn vertical(cell: &TableCell) -> bool {
    matches!(
        cell.layout.as_ref().and_then(|l| l.text_flow),
        Some(
            TextFlow::VerticalRl
                | TextFlow::BottomUp
                | TextFlow::VerticalRlRotated
                | TextFlow::VerticalLrRotated
        )
    )
}

pub(super) fn can_flow(row: &TableRow) -> bool {
    multiple_groups(row) && supports_columns(row)
}

fn multiple_groups(row: &TableRow) -> bool {
    row.cells.iter().any(|c| {
        matches!(c.blocks.first(), Some(Block::Table(_))) || (c.blocks.len() > 1 && !vertical(c))
    })
}

fn supports_columns(row: &TableRow) -> bool {
    if row.height.is_some_and(|h| h.exact) || !row.cells.iter().any(|c| !vertical(c)) {
        return false;
    }
    row.cells.iter().all(|cell| match cell.blocks.as_slice() {
        [Block::Table(inner), tail @ ..] => {
            !vertical(cell)
                && BodyRows::new(inner).is_some()
                && tail
                    .iter()
                    .all(|b| matches!(b, Block::Paragraph(_)) && measurable(b, true, 0))
        }
        text => text_cell(text),
    })
}

fn text_cell(text: &[Block]) -> bool {
    !text.is_empty()
        && text
            .iter()
            .all(|b| matches!(b, Block::Paragraph(_) | Block::Heading(_)))
}

struct TextGroup<'a> {
    blocks: &'a [Block],
    part: Part,
    key: Option<CellKey>,
}

struct GridGroup<'a> {
    rows: &'a [TableRow],
    start: usize,
    key: Option<CellKey>,
}

enum Story<'a> {
    Grid {
        paint: TablePaint<'a>,
        covered: Option<usize>,
        groups: Vec<GridGroup<'a>>,
        grid: Option<table::Grid<'a>>,
    },
    Text(Vec<TextGroup<'a>>),
}

// A physical outer cell owns one frame. Its inner text cells advance
// independently, but the header, table shell and trailing blocks are shared.
#[derive(Default)]
struct Frame<'a> {
    columns: std::ops::Range<usize>,
    head: String,
    closing: String,
    repeats: bool,
    head_probe: Option<usize>,
    tail: &'a [Block],
    remaining: usize,
    end: String,
}

impl Frame<'_> {
    // Only this frame's active siblings share its trailing paragraphs.
    // Take the maximum after charging the tail, regardless of column order.
    fn charge_tail(&self, band: &mut [Cell], probe: usize) {
        for cell in band
            .iter_mut()
            .rev()
            .take_while(|c| self.columns.contains(&c.column))
        {
            cell.tail = Some(probe);
        }
    }
}

struct Column<'a> {
    frame: usize,
    opening: String,
    vertical: bool,
    story: Story<'a>,
    next: usize,
    html: String,
}

#[derive(Default)]
struct Columns<'a> {
    frames: Vec<Frame<'a>>,
    items: Vec<Column<'a>>,
}

impl Column<'_> {
    fn len(&self) -> usize {
        match &self.story {
            Story::Grid { groups, .. } => groups.len(),
            Story::Text(groups) => groups.len(),
        }
    }
}

impl WriterState<'_> {
    fn text_groups<'a>(
        &self,
        text: &'a [Block],
        column: usize,
        intact: bool,
    ) -> Result<Story<'a>, String> {
        let notes = self.notes.as_ref().unwrap();
        let flow = notes.flow.as_ref().unwrap();
        let mut groups = Vec::new();
        let mut first = 0;
        for chain in text.split_inclusive(|block| {
            if intact {
                return false;
            }
            let (id, default) = match block {
                Block::Paragraph(p) => (p.id, false),
                Block::Heading(h) => (h.id, true),
                _ => unreachable!(),
            };
            !self
                .formats
                .get(&id)
                .and_then(|f| f.keep_next)
                .unwrap_or(default)
        }) {
            let key = |i, len| (notes.source_group, column, i, len);
            let separate = chain.len() > 1 && flow.cell_cuts.contains_key(&key(first, chain.len()));
            for blocks in chain.chunks(if separate { 1 } else { chain.len() }) {
                let id = key(first, blocks.len());
                first += blocks.len();
                if let [block] = blocks
                    && let Some(cuts) = flow.cell_cuts.get(&id)
                    && (!cuts.is_empty() || flow.bands.is_empty() && notes.measuring())
                {
                    let runs = match block {
                        Block::Paragraph(p) => &p.runs,
                        Block::Heading(h) => &h.runs,
                        _ => unreachable!(),
                    };
                    for part in Part::split(runs, cuts, false)? {
                        groups.push(TextGroup {
                            blocks,
                            part,
                            key: part.measure.then_some(id),
                        });
                    }
                } else {
                    groups.push(TextGroup {
                        blocks,
                        part: Part::default(),
                        key: Some(id),
                    });
                }
            }
        }
        Ok(Story::Text(groups))
    }

    fn columns<'a>(&mut self, row: &'a TableRow, depth: usize) -> Result<Columns<'a>, String> {
        let mut columns = Columns::default();
        for (index, cell) in row.cells.iter().enumerate() {
            budget(&mut self.remaining)?;
            let column = columns.items.len();
            let mut frame = Frame::default();
            let mut html = String::new();
            match cell.blocks.as_slice() {
                [Block::Table(table), tail @ ..] => {
                    frame.repeats = table.repeating_rows() > 0;
                    frame.tail = tail;
                    let paint = TablePaint::new(table);
                    frame.head.push_str("<table");
                    self.table_head(&paint, table, depth, &mut frame.head)?;
                    let notes = self.notes.as_ref().unwrap();
                    let flow = notes.flow.as_ref().unwrap();
                    if let Some(inner) = single_row(table)
                        && inner.cells.iter().all(|c| text_cell(&c.blocks))
                    {
                        // Keep a short row whole. Once any cell overflows, all
                        // siblings need real paragraph boundaries, even those
                        // which could fit a page on their own.
                        let intact = !inner.cells.iter().enumerate().any(|(i, c)| {
                            flow.cell_cuts.contains_key(&(
                                notes.source_group,
                                column + i,
                                0,
                                c.blocks.len(),
                            ))
                        });
                        let mut tags = String::from("<tbody>");
                        let mut children = inner.cells.iter();
                        table_rows(
                            &paint,
                            std::slice::from_ref(inner),
                            &mut tags,
                            None,
                            |_, _, opening| {
                                let child = children.next().unwrap();
                                budget(&mut self.remaining)?;
                                columns.items.push(Column {
                                    frame: index,
                                    opening: std::mem::take(opening),
                                    vertical: false,
                                    story: self.text_groups(
                                        &child.blocks,
                                        columns.items.len(),
                                        intact,
                                    )?,
                                    next: 0,
                                    html: String::new(),
                                });
                                Ok::<_, String>(())
                            },
                        )?;
                        frame.closing = tags;
                        frame.closing.push_str("</tbody></table>");
                    } else {
                        let body = BodyRows::new(table).unwrap();
                        let mut groups = Vec::new();
                        let mut needs_grid = body.needs_grid();
                        for (first, rows) in row_groups(body.rows, body.overhang) {
                            let key = (notes.source_group, column, first, rows.len());
                            let split = flow.cell_cuts.contains_key(&key);
                            needs_grid |= split;
                            let expandable =
                                !split && rows[1..].iter().any(|r| !r.cells.is_empty());
                            for (offset, rows) in owner_groups(rows, split) {
                                groups.push(GridGroup {
                                    rows,
                                    start: body.first() + first + offset,
                                    key: expandable.then_some(key),
                                });
                            }
                        }
                        let grid = needs_grid.then(|| table.grid()).transpose()?;
                        let covered = body.prefix(
                            self.notes.as_mut().unwrap(),
                            grid.as_ref(),
                            &paint,
                            &mut html,
                        )?;
                        let story = Story::Grid {
                            paint,
                            covered,
                            groups,
                            grid,
                        };

                        columns.items.push(Column {
                            frame: index,
                            opening: String::new(),
                            vertical: false,
                            story,
                            next: 0,
                            html,
                        });
                        frame.closing.push_str("</table>");
                    }
                }
                text => {
                    let vertical = vertical(cell);
                    let story = if vertical {
                        // Vertical paragraphs progress sideways, so measure
                        // the entire cell once instead of adding their heights.
                        Story::Text(vec![TextGroup {
                            blocks: text,
                            part: Part::default(),
                            key: None,
                        }])
                    } else {
                        self.text_groups(text, column, false)?
                    };
                    columns.items.push(Column {
                        frame: index,
                        opening: String::new(),
                        vertical,
                        story,
                        next: 0,
                        html,
                    });
                }
            }
            frame.columns = column..columns.items.len();
            frame.remaining = frame.columns.len();
            columns.frames.push(frame);
        }
        Ok(columns)
    }
}

fn frame(
    paint: &TablePaint,
    rows: &[TableRow],
    resume: Option<&[table::Slot<'_>]>,
    columns: &mut Columns<'_>,
    mut measure: Option<&mut Notes>,
    fragment: RowFragment<'_>,
    out: &mut String,
) -> Result<(), String> {
    let mut cells = columns.frames.iter_mut();
    out.push_str("<tbody>");
    render_rows(paint, rows, out, resume, fragment, |_, _, out| {
        let cell = cells.next().unwrap();
        let items = &mut columns.items[cell.columns.clone()];
        if measure.is_none() && items.iter().all(|c| c.html.is_empty()) {
            return Ok(());
        }
        let size: usize = items.iter().map(|c| c.opening.len() + c.html.len()).sum();
        if out.len() + cell.head.len() + size + cell.end.len() + cell.closing.len() > MAX_HTML_BYTES
        {
            return Err("PDF print layout exceeds the rendering budget".into());
        }
        if let Some(notes) = measure.as_mut()
            && cell.repeats
        {
            cell.head_probe = Some(notes.count);
            out.push_str(r#"<div style="position:relative;display:flow-root">"#);
            notes.probe(out, "width:1pt;height:100%");
        }
        out.push_str(&cell.head);
        for item in items {
            out.push_str(&item.opening);
            if measure.is_none() {
                out.push_str(&item.html);
                item.html.clear();
            }
        }
        out.push_str(&cell.closing);
        if measure.is_none() {
            out.push_str(&cell.end);
            cell.end.clear();
            if cell.head.contains(pages::FIELD) {
                cell.head = cell.head.replace(pages::FIELD, "");
            }
        } else if cell.head_probe.is_some() {
            out.push_str("</div>");
        }
        Ok::<_, String>(())
    })?;
    out.push_str("</tbody>");
    Ok(())
}
impl WriterState<'_> {
    pub(in super::super) fn parallel_row(
        &mut self,
        group: &[TableRow],
        resume: Option<&[table::Slot<'_>]>,
        shell: &mut TableShell<'_>,
        anchors: &mut String,
        out: &mut String,
    ) -> Result<bool, String> {
        let notes = self.notes.as_mut().unwrap();
        if notes.flow.is_none() || group[1..].iter().any(|r| !r.cells.is_empty()) {
            return Ok(false);
        }
        let row = &group[0];
        // Keep the cheap native path for ordinary one-paragraph rows.
        // Revisit them only when the complete row overflows a fresh page.
        if !supports_columns(row)
            || (row.keep_together || !multiple_groups(row)) && !notes.split_group()
        {
            return Ok(false);
        }
        let depth = shell.depth + 1;
        notes.begin_header();
        let mut columns = self.columns(row, depth)?;
        let notes = self.notes.as_mut().unwrap();
        let flow = notes.flow.as_ref().unwrap();
        let schedule = if let Some(schedule) = flow.bands.get(notes.parallel.len()) {
            schedule.clone()
        } else {
            // First pass: one probe pair per source group, in its own cell.
            bands(
                &columns
                    .items
                    .iter()
                    .map(|c| vec![1.; c.len()])
                    .collect::<Vec<_>>(),
            )
        };
        let first = notes.block;
        notes.parallel.push(first..first + schedule.len());
        let mut destinations = String::new();
        notes.release_header(&mut destinations, "absolute");
        let inner = if notes.prefix.is_empty() {
            None
        } else {
            let mut sample = shell.opening.clone();
            let first_head = notes.count;
            frame(
                &shell.paint,
                group,
                resume,
                &mut columns,
                Some(notes),
                RowFragment::Continued,
                &mut sample,
            )?;
            notes
                .measure_header(&sample, &shell.closing)
                .map(|p| (p, first_head))
        };
        let mut marks = std::mem::take(anchors);
        let mut fragment = RowFragment::Start;
        for (i, band) in schedule.iter().enumerate() {
            let notes = self.notes.as_mut().unwrap();
            if i > 0 {
                notes.row(
                    shell.header,
                    &mut marks,
                    Spacing {
                        after: 0.,
                        ..Default::default()
                    },
                );
            }
            let row = &mut notes.flow.as_mut().unwrap().rows[notes.block];
            row.inner_header = inner;
            if i == 0
                && let Some(height) = group[0].height
            {
                row.minimum = row_points(height);
            }
            for (j, &(index, end)) in band.iter().enumerate() {
                let column = &mut columns.items[index];
                let wrapper = &mut columns.frames[column.frame];
                let notes = self.notes.as_mut().unwrap();
                let probe = if j == 0 {
                    notes.flow.as_ref().unwrap().rows[notes.block].probe
                } else {
                    notes.probe_pair(&mut marks)
                };
                let mut cell = Cell {
                    candidate: None,
                    column: index,
                    probe,
                    covered: None,
                    tail: None,
                    head: wrapper.head_probe,
                };
                let range = column.next..end;
                column.next = end;
                match &mut column.story {
                    Story::Text(groups) => {
                        column.html.push_str(
                            r#"<div style="position:relative;display:flow-root;break-inside:avoid"#,
                        );
                        if column.vertical {
                            // Stretching to the full row would make the probes
                            // span several pages before we know where to cut.
                            column.html.push_str(";inline-size:max-content");
                        }
                        column.html.push_str(r#"">"#);
                        column.html.push_str(&marks);
                        marks.clear();
                        if range.len() == 1 {
                            cell.candidate = groups[range.start].key;
                        }
                        let depth = if !column.opening.is_empty() {
                            column.html.push_str(&destinations);
                            destinations.clear();
                            depth + 1
                        } else {
                            depth
                        };
                        for item in &groups[range] {
                            for block in item.blocks {
                                self.block_part(block, &mut column.html, depth, item.part)?;
                            }
                        }
                        column.html.push_str("</div>");
                    }
                    Story::Grid {
                        paint,
                        groups,
                        covered,
                        grid,
                    } => {
                        cell.covered = covered.take();
                        note_group_open(&mut column.html, false);
                        if range.len() == 1 {
                            cell.candidate = groups[range.start].key;
                        }
                        for group in &groups[range] {
                            table_rows(
                                paint,
                                group.rows,
                                &mut column.html,
                                grid.as_ref().map(|g| g.rows[group.start].as_slice()),
                                |_, c, out| {
                                    out.push_str(&marks);
                                    marks.clear();
                                    out.push_str(&destinations);
                                    destinations.clear();
                                    self.cell(c, out, depth)
                                },
                            )?;
                        }
                        column.html.push_str("</tbody>");
                    }
                }
                let notes = self.notes.as_mut().unwrap();
                notes.flow.as_mut().unwrap().rows[notes.block]
                    .cells
                    .push(cell);
                if end == column.len() {
                    wrapper.remaining -= 1;
                }
                if wrapper.remaining == 0 && !wrapper.tail.is_empty() {
                    wrapper
                        .end
                        .push_str(r#"<div style="position:relative;display:flow-root">"#);
                    if !notes.prefix.is_empty() {
                        let active = &mut notes.flow.as_mut().unwrap().rows[notes.block].cells;
                        wrapper.charge_tail(active, notes.count);
                        notes.probe(&mut wrapper.end, "width:1pt;height:100%");
                    }
                    for b in wrapper.tail {
                        self.block(b, &mut wrapper.end, depth)?;
                    }
                    wrapper.end.push_str("</div>");
                }
            }
            let notes = self.notes.as_mut().unwrap();
            let last = i + 1 == schedule.len();
            let flow = notes.flow.as_ref().unwrap();
            let split =
                flow.breaks.contains(&(notes.block + 1)) || flow.turns.contains(&(notes.block + 1));
            let close = split || notes.continues();
            if last || close {
                frame(
                    &shell.paint,
                    group,
                    resume,
                    &mut columns,
                    None,
                    fragment,
                    out,
                )?;
                fragment = RowFragment::Continued;
            }
            if !last {
                if close {
                    out.push_str(&shell.closing);
                }
                notes.end_block(out, false);
                if close {
                    notes.grid_boundary(out);
                    shell.open(out, split && !notes.has_grid())?;
                }
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_oversized_cells_expand_and_line_starts_use_the_correct_column() {
        let mut probes = [PageProbe::default(); 6];
        probes[1].height = 220.;
        probes[3].height = 221.;
        probes[4].height = 12.;
        probes[5].height = 36.;
        let row = Row {
            height: 284.,
            inner_header: Some((5, 4)),
            cells: (0..2)
                .map(|column| Cell {
                    column,
                    candidate: Some((7, column, 0, 1)),
                    probe: column * 2,
                    covered: None,
                    tail: None,
                    head: None,
                })
                .collect(),
            ..Default::default()
        };
        let mut flow = PageFlow {
            rows: vec![row],
            ..Default::default()
        };
        let mut lines = BTreeMap::new();
        let expand = |flow: &mut PageFlow, starts: &mut BTreeMap<_, _>| {
            flow.expand_cells(&probes, &[17., 17.], &BTreeSet::new(), starts)
        };
        // The 24pt frame and 40pt footer leave exactly 220pt.
        assert!(expand(&mut flow, &mut lines).unwrap());
        let key = (7, 1, 0, 1);
        assert_eq!(flow.cell_cuts, BTreeMap::from([(key, vec![])]));
        assert!(expand(&mut flow, &mut lines).is_err());
        lines.insert(2, vec![(0, 4), (0, 9), (3, 0), (3, 5)]);
        assert!(expand(&mut flow, &mut lines).unwrap());
        assert_eq!(flow.cell_cuts[&key], [(0, 9), (3, 0)]);
        assert!(lines.is_empty());
    }

    #[test]
    fn remeasure_only_when_a_band_collects_multiple_source_groups() {
        // The right cell ends after one paragraph. The left cell can fit
        // two groups alongside it only if the right cell is tall enough.
        for (height, changed) in [(16., false), (24., false), (32., true)] {
            let mut flow = PageFlow::default();
            let mut probes = vec![];
            for heights in [vec![16., height], vec![16.], vec![16.]] {
                let mut row = Row::default();
                for (column, height) in heights.into_iter().enumerate() {
                    row.cells.push(Cell {
                        candidate: None,
                        column,
                        probe: probes.len(),
                        covered: None,
                        tail: None,
                        head: None,
                    });
                    probes.push(PageProbe::default());
                    probes.push(PageProbe {
                        height,
                        ..Default::default()
                    });
                }
                flow.rows.push(row);
            }
            let range = 0..3;
            let tables = std::slice::from_ref(&range);
            assert_eq!(flow.measure_cells(tables, &probes), Some(changed));
            assert_eq!(flow.measure_cells(tables, &probes), Some(false));
        }
    }

    #[test]
    fn unequal_rows_pack_by_height_and_exhaust_independently() {
        let groups = bands(&[vec![16.; 7], vec![32.; 2], vec![12., 20., 16., 16., 16.]]);
        assert_eq!(
            groups,
            [
                vec![(0, 2), (1, 1), (2, 2)],
                vec![(0, 4), (1, 2), (2, 4)],
                vec![(0, 5), (2, 5)],
                vec![(0, 6)],
                vec![(0, 7)]
            ]
        );
    }

    #[test]
    fn text_column_uses_its_full_height_without_a_neighboring_header() {
        let mut probes = [PageProbe::default(); 5];
        probes[0].height = 14.;
        probes[2].height = 10.;
        probes[4].height = 29.;
        let cells = [
            Cell {
                candidate: None,
                column: 0,
                probe: 1,
                head: Some(0),
                covered: None,
                tail: None,
            },
            Cell {
                candidate: None,
                column: 1,
                probe: 3,
                head: None,
                covered: None,
                tail: None,
            },
        ];
        let mut heights = ColumnHeights::default();
        assert_eq!(heights.push(&cells, &probes, false, 0.), Some((29., 0.)));
        // The grid continues alone. Five points of its next row fit
        // beside the taller text. The header returns on a fresh page.
        assert_eq!(
            heights.push(&cells[..1], &probes, true, 0.),
            Some((24., 19.))
        );
        assert_eq!(
            heights.push(&cells[..1], &probes, false, 0.),
            Some((24., 0.))
        );
    }

    #[test]
    fn minimum_applies_once_and_later_bands_fill_the_remaining_space() {
        let mut probes = [PageProbe::default(); 3];
        probes[0].height = 18.;
        probes[2].height = 32.;
        let cells = [Cell {
            candidate: None,
            column: 0,
            probe: 1,
            head: Some(0),
            covered: None,
            tail: None,
        }];
        let mut heights = ColumnHeights::default();
        assert_eq!(heights.push(&cells, &probes, false, 112.), Some((112., 0.)));
        // Three rows plus their header need 114pt, only 2pt more than the minimum.
        assert_eq!(heights.push(&cells, &probes, true, 0.), Some((50., 50.)));
        assert_eq!(heights.push(&cells, &probes, true, 0.), Some((50., 48.)));
        assert_eq!(heights.push(&cells, &probes, false, 0.), Some((50., 0.)));
    }

    #[test]
    fn inner_tail_follows_tallest_active_cell_without_reserving_space_in_adjacent_tables() {
        let frame = Frame {
            columns: 1..4,
            ..Default::default()
        };
        let mut probes = [PageProbe::default(); 7];
        probes[6].height = 16.;
        for (left, right) in [(32., 16.), (16., 32.)] {
            let mut band = [0, 1, 3].map(|column| Cell {
                candidate: None,
                column,
                probe: match column {
                    0 => 0,
                    1 => 2,
                    _ => 4,
                },
                head: None,
                covered: None,
                tail: None,
            });
            probes[1].height = 40.;
            probes[3].height = left;
            probes[5].height = right;
            frame.charge_tail(&mut band, 6);
            assert_eq!(band[0].tail, None);
            let mut heights = ColumnHeights::default();
            assert_eq!(heights.push(&band, &probes, false, 0.), Some((48., 0.)));
        }
    }

    #[test]
    fn only_incremental_height_is_charged_until_the_page_changes() {
        let mut probes = [PageProbe::default(); 9];
        for (i, h) in [(1, 30.), (3, 12.), (5, 10.), (7, 32.), (8, 3.)] {
            probes[i].height = h;
        }
        let cell = |column, probe, tail| Cell {
            candidate: None,
            column,
            probe,
            covered: None,
            tail,
            head: None,
        };
        let mut heights = ColumnHeights::default();
        let a = [cell(0, 0, None), cell(1, 2, None)];
        let b = [cell(0, 4, None), cell(1, 6, Some(8))];
        assert_eq!(heights.push(&a, &probes, false, 0.), Some((30., 0.)));
        assert_eq!(heights.push(&b, &probes, true, 0.), Some((35., 18.)));
        assert_eq!(heights.push(&b, &probes, false, 0.), Some((35., 0.)));
        probes[7].page = 1;
        assert!(heights.push(&b, &probes, false, 0.).is_none());
    }
}
