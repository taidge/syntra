use super::*;
use syntra_doc_engine::calc::*;
#[cfg(test)]
use syntra_doc_engine::slides::{ChartData, Dataset};

pub(super) fn render(content: &Value, reader: bool) -> Result<PrintDocument, String> {
    let workbook: Workbook = serde_json::from_value(content.clone())
        .map_err(|error| format!("Cannot render Calc PDF: {error}"))?;
    let title = workbook.title.clone();
    let body = pages(workbook, reader, None)?;
    Ok(html(
        &title,
        &format!("{WORKSHEET_PAGE_RULE}{SHEET_CSS}"),
        &body,
        297.,
        210.,
    ))
}

/// Return isolated worksheet markup for a print-only shadow root. Recalculate
/// the entire book before selecting the sheet so cross-sheet references work.
pub fn worksheet_pages(content: Value, active: usize) -> Result<String, String> {
    let workbook: Workbook =
        serde_json::from_value(content).map_err(|err| format!("Cannot print worksheet: {err}"))?;
    if !workbook
        .sheets
        .get(active)
        .is_some_and(|sheet| sheet.is_visible())
    {
        return Err("No active worksheet".into());
    }
    let body = pages(workbook, false, Some(active))?;
    Ok(format!(
        "<style>*{{box-sizing:border-box}}{SHEET_CSS}</style>{body}"
    ))
}

// Keep the physical coordinates for formulas and formatting. Only the
// pagination grid is compacted. Titles preceding a print area are included.
fn visible_axis(
    bounds: [u32; 2],
    titles: Option<[u32; 2]>,
    hidden: impl Fn(u32) -> bool,
    limit: u32,
    sheet_limit: u32,
) -> Result<Vec<u32>, String> {
    let [lo, hi] = bounds;
    let valid = |[a, b]: [u32; 2]| a <= b && b < sheet_limit && b - a < limit;
    if !valid(bounds) || titles.is_some_and(|t| !valid(t)) {
        return Err("PDF worksheet exceeds the printable cell budget; export a smaller range or use XLSX for sparse sheets".into());
    }
    let preceding = titles
        .into_iter()
        .flat_map(|[a, b]| a..=b)
        .take_while(|&v| v < lo);
    Ok(preceding.chain(lo..=hi).filter(|&v| !hidden(v)).collect())
}

fn projected_span(axis: &[u32], start: u32, end: u32) -> Option<[u32; 2]> {
    let first = axis.partition_point(|&i| i < start);
    let stop = axis.partition_point(|&i| i <= end);
    (first < stop).then(|| [first as u32, (stop - 1) as u32])
}

/// A contiguous interval of the original worksheet projected onto a page.
/// Repeated titles and the body may have a gap between them in sheet space.
#[derive(Clone, Copy, Debug, PartialEq)]
struct DrawingBand {
    source: f64,
    page: f64,
    length: f64,
}

impl DrawingBand {
    fn axis(
        cells: &[u32],
        boundaries: &[f64],
        area_start: u32,
        offset: impl Fn(u32) -> f64,
    ) -> Vec<Self> {
        let split = cells.partition_point(|&i| i < area_start);
        [0..split, split..cells.len()]
            .into_iter()
            .filter(|span| !span.is_empty())
            .map(|span| Self {
                source: offset(cells[span.start]),
                page: boundaries[span.start],
                length: boundaries[span.end] - boundaries[span.start],
            })
            .collect()
    }

    fn slice(&self, from: f64, to: f64, dest: f64) -> Option<Self> {
        let start = self.page.max(from);
        let end = (self.page + self.length).min(to);
        (end > start).then_some(Self {
            source: self.source + (start - self.page),
            page: dest + (start - from),
            length: end - start,
        })
    }

    fn intersects(&self, center: f64, radius: f64) -> bool {
        center + radius > self.source && center - radius < self.source + self.length
    }
}

fn pages(mut workbook: Workbook, reader: bool, active: Option<usize>) -> Result<String, String> {
    workbook.validate_sheets()?;
    if workbook.sheets.len() > 100 {
        return Err("PDF workbook exceeds the 100-sheet limit".into());
    }
    let mut body = String::new();
    let mut budget_cells = MAX_OBJECTS;
    let mut budget_drawings = MAX_WORKBOOK_DRAWINGS;
    let mut budget_pages = 500usize;
    let (header_width, header_height) = if reader { (28., 20.) } else { (0., 0.) };
    workbook.recalculate();
    for (sheet_index, sheet) in workbook.sheets.iter().enumerate() {
        if !sheet.is_visible() || active.is_some_and(|index| index != sheet_index) {
            continue;
        }
        let mask = sheet.filter_mask(workbook.metadata.date1904);
        let rows = sheet
            .cells
            .keys()
            .map(|c| c.row.saturating_add(1))
            .chain(
                sheet
                    .merged_cells
                    .iter()
                    .map(|r| r.end.row.saturating_add(1)),
            )
            .max()
            .unwrap_or(1);
        let columns = sheet
            .cells
            .keys()
            .map(|c| c.col.saturating_add(1))
            .chain(
                sheet
                    .merged_cells
                    .iter()
                    .map(|r| r.end.col.saturating_add(1)),
            )
            .max()
            .unwrap_or(1);
        let default_area = MergedRange {
            start: CellRef::new(0, 0),
            end: CellRef::new(rows - 1, columns - 1),
        };
        let cropped = !reader && !sheet.print_areas.is_empty();
        let areas = if cropped {
            sheet.print_areas.as_slice()
        } else {
            std::slice::from_ref(&default_area)
        };
        if areas.len() > budget_pages {
            return Err("PDF workbook exceeds the 500-page print budget".into());
        }
        let layout = sheet.drawing_layout_with_filter(mask.clone());
        for area in areas {
            let title_rows = sheet.print_title_rows.filter(|_| !reader);
            let physical_rows = visible_axis(
                [area.start.row, area.end.row],
                title_rows,
                |r| sheet.hidden_rows.contains(&r) || mask.hidden(r),
                10_000,
                1_048_576,
            )?;
            let physical_cols = visible_axis(
                [area.start.col, area.end.col],
                sheet.print_title_columns.filter(|_| !reader),
                |c| sheet.hidden_columns.contains(&c),
                256,
                16_384,
            )?;
            if physical_rows.is_empty() || physical_cols.is_empty() {
                continue;
            }
            let rows = physical_rows.len() as u32;
            let columns = physical_cols.len() as u32;
            let dense = u64::from(rows) * u64::from(columns);
            if rows > 10_000 || columns > 256 || dense > budget_cells as u64 {
                return Err("PDF worksheet exceeds the printable cell budget; export a smaller range or use XLSX for sparse sheets".into());
            }
            let rules = sheet
                .merged_cells
                .len()
                .saturating_add(sheet.conditional_formats.len())
                .saturating_add(1);
            if dense.saturating_mul(rules as u64) > 5_000_000 {
                return Err("PDF worksheet merged cells and conditional formatting exceed the layout-work budget".into());
            }
            if sheet.images.len() + sheet.charts.len() > MAX_SHEET_DRAWINGS {
                return Err("PDF worksheet exceeds the drawing budget".into());
            }
            budget_drawings = budget_drawings
                .checked_sub(sheet.images.len() + sheet.charts.len())
                .ok_or("PDF workbook exceeds the drawing budget")?;
            let merges: Vec<_> = sheet
                .merged_cells
                .iter()
                .filter_map(|r| {
                    let [top, bottom] = projected_span(&physical_rows, r.start.row, r.end.row)?;
                    let [left, right] = projected_span(&physical_cols, r.start.col, r.end.col)?;
                    Some(MergedRange {
                        start: CellRef::new(top, left),
                        end: CellRef::new(bottom, right),
                    })
                })
                .collect();
            budget_cells -= dense as usize;
            // Model dimensions are already CSS pixels, also used by the editor.
            let widths = physical_cols
                .iter()
                .map(|&c| sheet.column_width_px(c))
                .collect::<Vec<_>>();
            let heights = physical_rows
                .iter()
                .map(|&r| sheet.row_height_px(r))
                .collect::<Vec<_>>();
            let grid_width = widths.iter().sum::<f64>() + header_width;
            let mut natural_width = grid_width.max(1.);
            let mut natural_height = (heights.iter().sum::<f64>() + header_height).max(1.);
            if !cropped {
                for picture in &sheet.images {
                    let (x, y, w, h) =
                        layout.drawing_bounds(&picture.anchor_start, &picture.drawing);
                    natural_width = natural_width.max(x + w + header_width);
                    natural_height = natural_height.max(y + h + header_height);
                }
                for chart in &sheet.charts {
                    let (x, y, w, h) = layout.chart_bounds(chart);
                    natural_width = natural_width.max(x + w + header_width);
                    natural_height = natural_height.max(y + h + header_height);
                }
            }
            // Fit the sheet horizontally once. Vertical pages retain all columns,
            // including merges and drawing anchors, rather than cutting each into
            // unrelated horizontal tables. Chrome's zoom scales layout and text.
            let scale = if reader {
                1.
            } else {
                (1040. / natural_width).min(1.)
            };
            let page_height = if reader { natural_height } else { 708. / scale };
            if (natural_height / page_height).ceil() > budget_pages as f64 {
                return Err("PDF workbook exceeds the 500-page print budget".into());
            }
            let mut row_boundaries = vec![0.];
            for height in &heights {
                row_boundaries.push(row_boundaries.last().copied().unwrap_or(0.) + height);
            }
            let mut column_boundaries = vec![0.];
            for width in &widths {
                column_boundaries.push(column_boundaries.last().copied().unwrap_or(0.) + width);
            }
            let (horizontal, vertical) = if sheet.images.is_empty() && sheet.charts.is_empty() {
                (vec![], vec![])
            } else if cropped {
                (
                    DrawingBand::axis(&physical_cols, &column_boundaries, area.start.col, |i| {
                        layout.column_offset(i)
                    }),
                    DrawingBand::axis(&physical_rows, &row_boundaries, area.start.row, |i| {
                        layout.row_offset(i)
                    }),
                )
            } else {
                (
                    vec![DrawingBand {
                        source: -header_width,
                        page: 0.,
                        length: natural_width,
                    }],
                    vec![DrawingBand {
                        source: -header_height,
                        page: 0.,
                        length: natural_height,
                    }],
                )
            };
            let title = title_rows
                .and_then(|[a, b]| projected_span(&physical_rows, a, b))
                .map(|[a, b]| a as usize..b as usize + 1)
                .unwrap_or_default();
            let title_height = row_boundaries[title.end] - row_boundaries[title.start];
            if title_height >= page_height && natural_height > page_height {
                return Err("Worksheet print titles leave no room for page content".into());
            }
            let mut cell_visits_left = 2_000_000u64;
            let mut page_top = 0.;
            while page_top < natural_height {
                budget_pages = budget_pages
                    .checked_sub(1)
                    .ok_or("PDF workbook exceeds the 500-page print budget")?;
                let repeat = if page_top >= row_boundaries[title.end] {
                    title.clone()
                } else {
                    0..0
                };
                let extra = if repeat.is_empty() { 0. } else { title_height };
                let mut page_bottom = (page_top + page_height - extra).min(natural_height);
                if page_bottom < natural_height {
                    let last = row_boundaries.partition_point(|y| *y <= page_bottom) - 1;
                    if row_boundaries[last] > page_top {
                        page_bottom = row_boundaries[last];
                    }
                    for merged in &merges {
                        let top = row_boundaries
                            .get(merged.start.row as usize)
                            .copied()
                            .unwrap_or(0.);
                        let bottom = row_boundaries
                            .get(merged.end.row.saturating_add(1) as usize)
                            .copied()
                            .unwrap_or(natural_height);
                        if top < page_bottom && bottom > page_bottom && top > page_top {
                            page_bottom = top;
                        }
                    }
                }
                if reader {
                    body.push_str(&format!(
                        "<section class=\"sheet\"><h1>{}</h1>",
                        escape(&sheet.name)
                    ));
                } else {
                    body.push_str(&format!(
                        "<section class=\"sheet\" aria-label=\"{}\">",
                        escape(&sheet.name)
                    ));
                }
                let first = row_boundaries
                    .partition_point(|y| *y <= page_top)
                    .saturating_sub(1)
                    .min(rows as usize);
                let end = row_boundaries
                    .partition_point(|y| *y < page_bottom)
                    .min(rows as usize);
                cell_visits_left = cell_visits_left
                    .checked_sub((end - first + repeat.len()) as u64 * u64::from(columns))
                    .ok_or("PDF repeated-page cell budget exceeded")?;
                let slice_height = page_bottom - page_top + extra;
                body.push_str(&format!(
                "<div class=\"sheet-page\" style=\"height:{}px;overflow:hidden\"><div class=\"sheet-surface\" style=\"zoom:{scale};width:{natural_width}px;height:{slice_height}px\"><table style=\"position:absolute;top:{}px;width:{grid_width}px\"><colgroup>",
                slice_height * scale, row_boundaries[first] - page_top
            ));
                if reader {
                    body.push_str(&format!("<col style=\"width:{header_width}px\">"));
                }
                for width in &widths {
                    body.push_str(&format!("<col style=\"width:{width}px\">"));
                }
                body.push_str("</colgroup>");
                if reader {
                    body.push_str(&format!(
                        "<thead><tr style=\"height:{header_height}px\"><th></th>"
                    ));
                    for &column in &physical_cols {
                        body.push_str(&format!(
                            "<th scope=\"col\">{}</th>",
                            CellRef::new(0, column).to_a1().trim_end_matches('1')
                        ));
                    }
                    body.push_str("</tr></thead>");
                }
                body.push_str("<tbody>");
                let mut crossing_merges = String::new();
                for row_index in repeat.clone().chain(first..end) {
                    let row = row_index as u32;
                    let (start_row, end_row) = if row_index < first {
                        (title.start, title.end)
                    } else {
                        (first, end)
                    };
                    body.push_str(&format!(
                        "<tr style=\"height:{}px\">",
                        heights[row as usize]
                    ));
                    if reader {
                        body.push_str(&format!(
                            "<th scope=\"row\">{}</th>",
                            physical_rows[row_index] + 1
                        ));
                    }
                    for column in 0..columns {
                        let merged = merges.iter().find(|r| {
                            row >= r.start.row
                                && row <= r.end.row
                                && column >= r.start.col
                                && column <= r.end.col
                        });
                        if merged.is_some_and(|r| {
                            row != r.start.row.max(start_row as u32) || column != r.start.col
                        }) {
                            continue;
                        }
                        let spans = merged
                            .map(|r| {
                                format!(
                                    " rowspan=\"{}\" colspan=\"{}\"",
                                    (r.end.row + 1).min(end_row as u32) - row,
                                    r.end.col - r.start.col + 1
                                )
                            })
                            .unwrap_or_default();
                        let source_row = merged.map_or(row, |r| r.start.row);
                        let physical_row = physical_rows[source_row as usize];
                        let physical_col = physical_cols[column as usize];
                        let cell = sheet.get_cell(physical_row, physical_col);
                        let mut format = sheet.effective_format(physical_row, physical_col);
                        let display = cell.map(|c| {
                            format_cell_in_system(
                                &c.value,
                                c.format.number_format.as_deref(),
                                workbook.metadata.date1904,
                            )
                        });
                        if let Some(color) = display.as_ref().and_then(|d| d.color.clone()) {
                            format.text_color = Some(color);
                        }
                        let iso_display;
                        let (short_date, text) = match cell {
                            Some(c) if reader && c.format.localized_short_date => match &c.value {
                                CellValue::Number(_) => {
                                    iso_display = format_cell_in_system(
                                        &c.value,
                                        Some("yyyy-mm-dd"),
                                        workbook.metadata.date1904,
                                    );
                                    (" data-short-date", iso_display.text.as_str())
                                }
                                CellValue::Date(iso) => {
                                    (" data-short-date", iso.split('T').next().unwrap_or(iso))
                                }
                                _ => ("", display.as_ref().map(|d| d.text.as_str()).unwrap_or("")),
                            },
                            _ => ("", display.as_ref().map(|d| d.text.as_str()).unwrap_or("")),
                        };
                        let style = cell_style(&format);
                        let text = if let Some(cell) = cell.filter(|c| {
                            !c.text_runs.is_empty()
                                && matches!(&c.value, CellValue::Text(raw) if raw == text)
                                && c.valid_text_runs()
                        }) {
                            syntra_doc_engine::calc::TextRun::parts(text, &cell.text_runs)
                                .map(|(part, color)| {
                                    let escaped = escape(part);
                                    match color.css() {
                                        Some(rgb) => {
                                            format!("<span style=\"color:{rgb}\">{escaped}</span>")
                                        }
                                        None => escaped,
                                    }
                                })
                                .collect::<String>()
                        } else {
                            escape(text)
                        };
                        if let Some(r) = merged.filter(|r| {
                            row_index >= first
                                && (r.start.row < first as u32 || r.end.row >= end as u32)
                        }) {
                            // Keep a merge taller than one page at its real size.
                            // The page clips its borders and vertically aligned text.
                            let left = column_boundaries[column as usize] + header_width;
                            let top = row_boundaries[source_row as usize] + header_height + extra
                                - page_top;
                            let width = column_boundaries[r.end.col as usize + 1]
                                - column_boundaries[column as usize];
                            let height = row_boundaries[r.end.row as usize + 1]
                                - row_boundaries[source_row as usize];
                            let justify = match format.vertical_align {
                                VAlign::Top => "flex-start",
                                VAlign::Middle => "center",
                                VAlign::Bottom => "flex-end",
                            };
                            body.push_str(&format!("<td{spans}></td>"));
                            crossing_merges.push_str(&format!("<div class=\"sheet-merge\" style=\"position:absolute;left:{left}px;top:{top}px;width:{width}px;height:{height}px;display:flex;flex-direction:column;justify-content:{justify};overflow:hidden;padding:1px;line-height:1.2;{style}\"><div{short_date}>{text}</div></div>"));
                        } else {
                            body.push_str(&format!(
                                "<td{spans}{short_date} style=\"{style}\">{text}</td>"
                            ));
                        }
                    }
                    body.push_str("</tr>");
                }
                body.push_str("</tbody></table>");
                body.push_str(&crossing_merges);
                let segments = vertical
                    .iter()
                    .filter_map(|b| {
                        b.slice(row_boundaries[repeat.start], row_boundaries[repeat.end], 0.)
                    })
                    .chain(
                        vertical
                            .iter()
                            .filter_map(|b| b.slice(page_top, page_bottom, extra)),
                    );
                for (band, row) in segments.enumerate() {
                    for (strip, col) in horizontal.iter().enumerate() {
                        let id = format!("{sheet_index}-{budget_pages}-{band}-{strip}");
                        drawing_window(&mut body, sheet, &layout, &workbook, &id, row, *col)?;
                    }
                }
                body.push_str("</div></div></section>");
                page_top = page_bottom;
                if body.len() > MAX_HTML_BYTES {
                    return Err("PDF print layout exceeds the rendering budget".into());
                }
            }
        }
    }
    if workbook.sheets.is_empty() {
        body.push_str("<section class=\"sheet\"></section>");
    }
    Ok(body)
}

fn drawing_window(
    body: &mut String,
    sheet: &Sheet,
    layout: &SheetDrawingLayout,
    workbook: &Workbook,
    id: &str,
    row: DrawingBand,
    col: DrawingBand,
) -> Result<(), String> {
    // Clip in page coordinates before translating the original SVG.
    // A drawing spanning a gap must never paint the omitted cells.
    let before = body.len();
    body.push_str(&format!(
        r#"<div class="sheet-window" style="left:{}px;top:{}px;width:{}px;height:{}px">"#,
        col.page, row.page, col.length, row.length
    ));
    let content = body.len();
    for (index, picture) in sheet.images.iter().enumerate() {
        let (x, y, w, h) = layout.drawing_bounds(&picture.anchor_start, &picture.drawing);
        let rotation = finite(f64::from(picture.rotation), 0., -360000., 360000.);
        let (sin, cos) = rotation.to_radians().sin_cos();
        let half_width = (w * cos.abs() + h * sin.abs()) / 2.;
        let half_height = (w * sin.abs() + h * cos.abs()) / 2.;
        if !col.intersects(x + w / 2., half_width) || !row.intersects(y + h / 2., half_height) {
            continue;
        }
        let (x, y) = (x - col.source, y - row.source);
        let clip = format!("sheet-image-{id}-{index}");
        let url = image(&picture.data_url)?;
        let [left, top, right, bottom] = picture.crop.map(|v| f64::from(v).clamp(0., 0.99));
        let iw = w / (1. - left - right).max(0.01);
        let ih = h / (1. - top - bottom).max(0.01);
        if body.len() > MAX_HTML_BYTES {
            return Err("PDF print layout exceeds the rendering budget".into());
        }
        body.push_str(&format!("<svg class=\"sheet-drawing sheet-image\" aria-label=\"{}\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" style=\"left:{x}px;top:{y}px;width:{w}px;height:{h}px;overflow:visible\"><defs><clipPath id=\"{clip}\"><rect width=\"{w}\" height=\"{h}\"/></clipPath></defs><g transform=\"rotate({rotation} {} {})\"><g clip-path=\"url(#{clip})\"><image href=\"{url}\" x=\"{}\" y=\"{}\" width=\"{iw}\" height=\"{ih}\" preserveAspectRatio=\"none\"/></g></g></svg>",escape(&picture.name),w/2.,h/2.,-iw*left,-ih*top));
    }
    for chart in &sheet.charts {
        let (x, y, w, h) = layout.chart_bounds(chart);
        if !col.intersects(x + w / 2., w / 2.) || !row.intersects(y + h / 2., h / 2.) {
            continue;
        }
        let (x, y) = (x - col.source, y - row.source);
        let data = workbook.chart_data(sheet, chart, 100_000)?.data;
        let value =
            serde_json::json!({"chart_type":chart.chart_type,"data":data,"title":chart.title});
        if body.len() > MAX_HTML_BYTES {
            return Err("PDF print layout exceeds the rendering budget".into());
        }
        body.push_str(&format!("<svg class=\"sheet-drawing sheet-chart\" aria-label=\"{}\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" style=\"left:{x}px;top:{y}px;width:{w}px;height:{h}px\"><rect class=\"worksheet-chart-background\" width=\"{w}\" height=\"{h}\" fill=\"#FFFFFF\"/>{}</svg>",escape(&chart.title),canvas::chart_svg(&value,w,h,Default::default(),None)?));
    }
    if body.len() == content {
        body.truncate(before);
    } else {
        body.push_str("</div>");
    }
    Ok(())
}

pub const WORKSHEET_PAGE_RULE: &str = "@page{size:297mm 210mm;margin:10mm}";

const SHEET_CSS: &str = ".sheet{break-before:page}.sheet:first-of-type{break-before:auto}.sheet-page{position:relative;break-inside:avoid}.sheet-surface{position:relative}table{border-collapse:collapse;table-layout:fixed;font-size:10pt}tr{break-inside:avoid}tr,col{border:0.5pt solid #cbd5e1}th{background:#f1f5f9;color:#475569;font-weight:normal;text-align:center;font-size:9pt}td{padding:1px;overflow:hidden;white-space:pre;vertical-align:bottom;line-height:1.2}.sheet-window{position:absolute;overflow:hidden}.sheet-drawing{position:absolute;display:block;background:transparent}svg text{font-family:Arial,'Office CJK',sans-serif}";

fn cell_style(format: &CellFormat) -> String {
    let align = format.horizontal_align.as_str();
    let vertical = match format.vertical_align {
        VAlign::Top => "top",
        VAlign::Middle => "middle",
        VAlign::Bottom => "bottom",
    };
    let mut result = format!(
        "text-align:{align};vertical-align:{vertical};font-family:{};font-size:{}pt;color:{};background:{};font-weight:{};font-style:{};text-decoration:{};white-space:{};",
        font(format.font_family.as_deref().unwrap_or("Arial")),
        finite(
            format.font_size.map(f64::from).unwrap_or(10.),
            10.,
            1.,
            1000.
        ),
        color(format.text_color.as_deref(), "#111827"),
        color(format.bg_color.as_deref(), "transparent"),
        if format.bold { "bold" } else { "normal" },
        if format.italic { "italic" } else { "normal" },
        if format.underline {
            "underline"
        } else {
            "none"
        },
        if format.wrap_text { "pre-wrap" } else { "pre" }
    );
    for (edge, border) in [
        ("top", &format.borders.top),
        ("right", &format.borders.right),
        ("bottom", &format.borders.bottom),
        ("left", &format.borders.left),
    ] {
        if let Some(border) = border {
            let (width, style) = match border.style {
                BorderStyle::Thin => (0.5, "solid"),
                BorderStyle::Medium => (1., "solid"),
                BorderStyle::Thick => (2., "solid"),
                BorderStyle::Dashed => (1., "dashed"),
                BorderStyle::Dotted => (1., "dotted"),
                BorderStyle::Double => (2., "double"),
            };
            result.push_str(&format!(
                "border-{edge}:{width}pt {style} {};",
                color(Some(&border.color), "#111827")
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_and_reader_skip_hidden_pages_but_use_hidden_inputs() {
        use syntra_doc_engine::calc::SheetVisibility;
        let mut book = Workbook::new("Scope".into());
        book.sheets[0].visibility = SheetVisibility::Hidden;
        book.sheets[0].set_cell(0, 0, CellValue::Number(17.));
        book.sheets[0].set_cell(0, 1, CellValue::Text("HiddenInput".into()));
        let internal = book.add_sheet("Internal".into());
        internal.visibility = SheetVisibility::VeryHidden;
        internal.set_cell(0, 0, CellValue::Number(25.));
        internal.set_cell(0, 1, CellValue::Text("InternalInput".into()));
        book.add_sheet("Report".into())
            .set_formula(0, 0, "=Sheet1!A1+Internal!A1".into());
        for index in 0..2 {
            assert!(worksheet_pages(serde_json::json!(book), index).is_err());
        }
        for reader in [false, true] {
            let html = pages(book.clone(), reader, None).unwrap();
            assert!(html.contains(">42<"));
            assert!(!html.contains("HiddenInput") && !html.contains("InternalInput"));
            assert_eq!(html.matches("<section").count(), 1);
        }
        book.sheets[2].visibility = SheetVisibility::Hidden;
        assert!(pages(book, false, None).is_err());
    }

    #[test]
    fn drawing_bands_keep_page_slices_separate_from_repeated_titles() {
        let bands = DrawingBand::axis(&[0, 3, 4, 5], &[0., 24., 48., 72., 96.], 3, |i| {
            f64::from(i) * 24.
        });
        assert_eq!(bands.len(), 2);
        let title = bands[0].slice(0., 24., 0.).unwrap();
        let page = bands[1].slice(48., 96., 24.).unwrap();
        assert_eq!(
            page,
            DrawingBand {
                source: 96.,
                page: 24.,
                length: 48.
            }
        );
        assert!(title.intersects(10., 5.));
        assert!(!title.intersects(40., 16.));
        assert!(!page.intersects(72., 24.));
        assert!(page.intersects(100., 30.));
        assert!(bands[0].slice(48., 96., 24.).is_none());
    }

    #[test]
    fn separate_print_areas_ignore_sparse_outliers_and_keep_visible_titles() {
        let mut book = Workbook::new("Scope".into());
        let sheet = &mut book.sheets[0];
        sheet.set_cell(0, 0, CellValue::Text("Repeated".into()));
        sheet.set_cell(2, 2, CellValue::Text("First".into()));
        sheet.set_cell(3, 3, CellValue::Text("Outside".into()));
        sheet.set_cell(50000, 300, CellValue::Text("Second".into()));
        sheet.print_title_rows = Some([0, 0]);
        sheet.print_title_columns = Some([0, 0]);
        for (row, col) in [(2, 2), (50000, 300)] {
            sheet.print_areas.push(MergedRange {
                start: CellRef::new(row, col),
                end: CellRef::new(row, col),
            });
        }
        let markup = worksheet_pages(serde_json::to_value(&book).unwrap(), 0).unwrap();
        assert_eq!(markup.matches("<section").count(), 2);
        assert_eq!(markup.matches("Repeated").count(), 2);
        assert_eq!(markup.matches("First").count(), 1);
        assert_eq!(markup.matches("Second").count(), 1);
        assert!(!markup.contains("Outside"));
        book.sheets[0].print_title_rows = Some([0, u32::MAX]);
        assert!(worksheet_pages(serde_json::to_value(book).unwrap(), 0).is_err());
    }

    #[test]
    fn rich_print_keeps_colors_and_escapes_each_run() {
        use syntra_doc_engine::calc::{CellRef, RunColor, TextRun};
        let mut book = Workbook::new("Print".into());
        let sheet = &mut book.sheets[0];
        sheet.set_cell(0, 0, CellValue::Text("<&>".into()));
        sheet.cells.get_mut(&CellRef::new(0, 0)).unwrap().text_runs = vec![
            TextRun {
                end: 1,
                color: RunColor::Inherit,
            },
            TextRun {
                end: 2,
                color: RunColor::Rgb([0x33, 0x66, 0xff]),
            },
            TextRun {
                end: 3,
                color: RunColor::Automatic,
            },
        ];
        let html = worksheet_pages(serde_json::to_value(book).unwrap(), 0).unwrap();
        assert!(html.contains(
            r#"&lt;<span style="color:#3366FF">&amp;</span><span style="color:#000000">&gt;</span>"#
        ));
    }

    #[test]
    fn browser_print_limits_layout_to_the_selected_sheet_and_escapes_text() {
        let mut book = Workbook::new("Print".into());
        book.sheets[0].set_cell(10_000, 0, CellValue::Text("Excluded".into()));
        book.add_sheet("Visible".into())
            .set_cell(0, 0, CellValue::Text("<b>label</b>".into()));
        let content = serde_json::to_value(book).unwrap();
        let markup = worksheet_pages(content.clone(), 1).unwrap();
        assert!(markup.contains("&lt;b&gt;label&lt;/b&gt;"));
        assert!(!markup.contains("Excluded"));
        assert!(
            worksheet_pages(content.clone(), 0)
                .unwrap_err()
                .contains("printable cell budget")
        );
        assert_eq!(
            worksheet_pages(content, 2).unwrap_err(),
            "No active worksheet"
        );
    }

    #[test]
    fn formulas_are_recalculated_and_merged_formatted_cells_are_printed() {
        let mut workbook = Workbook::new("账单".into());
        let sheet = &mut workbook.sheets[0];
        sheet.set_cell(0, 0, CellValue::Number(12.5));
        sheet.set_formula(1, 0, "=A1*Factors!A1".into());
        sheet
            .cells
            .get_mut(&CellRef::new(1, 0))
            .unwrap()
            .format
            .number_format = Some("0.00".into());
        sheet.merged_cells.push(MergedRange {
            start: CellRef::new(0, 1),
            end: CellRef::new(0, 2),
        });
        workbook
            .add_sheet("Factors".into())
            .set_cell(0, 0, CellValue::Number(2.0));
        let printed = render(&serde_json::to_value(workbook).unwrap(), false).unwrap();
        assert!(printed.html.contains("25.00"));
        assert!(printed.html.contains("colspan=\"2\""));
        assert!(printed.html.contains("@page{size:297mm 210mm"));
    }

    #[test]
    fn bound_chart_labels_and_values_use_the_current_sheet() {
        let mut workbook = Workbook::new("Current chart".into());
        let sheet = &mut workbook.sheets[0];
        sheet.set_cell(0, 0, CellValue::Text("Fresh label".into()));
        sheet.set_cell(0, 1, CellValue::Number(42.));
        let chart = SheetChart {
            drawing: None,
            id: uuid::Uuid::new_v4(),
            title: "Chart".into(),
            chart_type: SheetChartType::Bar,
            anchor_start: CellRef::new(2, 0),
            anchor_end: CellRef::new(10, 5),
            cached_data: Some(ChartData {
                presentation: None,
                labels: vec!["Stale label".into()],
                datasets: vec![Dataset {
                    x_values: None,
                    name: "Values".into(),
                    values: vec![1.],
                    color: None,
                }],
            }),
            source: ChartSource::Series(vec![SheetChartSource {
                values: ChartBinding::Cells {
                    sheet_id: None,
                    start: CellRef::new(0, 1),
                    end: CellRef::new(0, 1),
                },
                labels: ChartBinding::Cells {
                    sheet_id: None,
                    start: CellRef::new(0, 0),
                    end: CellRef::new(0, 0),
                },
                ..Default::default()
            }]),
        };
        let data = workbook
            .chart_data(&workbook.sheets[0], &chart, 100_000)
            .unwrap()
            .data;
        assert_eq!(data.labels, vec!["Fresh label"]);
        assert_eq!(data.datasets[0].values, vec![42.]);
    }

    #[test]
    fn long_worksheet_prints_each_cell_once() {
        let mut workbook = Workbook::new("Long worksheet".into());
        let sheet = &mut workbook.sheets[0];
        sheet.set_cell(0, 0, CellValue::Text("First row".into()));
        sheet.set_cell(2999, 9, CellValue::Text("Last row".into()));
        let html = render(&serde_json::to_value(workbook).unwrap(), false)
            .unwrap()
            .html;
        assert!(html.matches("class=\"sheet-page\"").count() > 100);
        assert_eq!(html.matches("<td").count(), 30_000);
        assert_eq!(html.matches("First row").count(), 1);
        assert_eq!(html.matches("Last row").count(), 1);
    }

    #[test]
    fn tall_merge_keeps_alignment_and_borders_across_pages() {
        let mut workbook = Workbook::new("Merged".into());
        let sheet = &mut workbook.sheets[0];
        sheet.set_cell(0, 0, CellValue::Text("Merged label".into()));
        sheet
            .cells
            .get_mut(&CellRef::new(0, 0))
            .unwrap()
            .format
            .borders
            .bottom = Some(Border {
            style: BorderStyle::Thick,
            color: "#123456".into(),
        });
        sheet.merged_cells.push(MergedRange {
            start: CellRef::new(0, 0),
            end: CellRef::new(40, 1),
        });
        sheet.images.push(SheetImage {
            id: uuid::Uuid::new_v4(),
            name: "Boundary image".into(),
            data_url: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC".into(),
            anchor_start: CellRef::new(28, 2),
            drawing: SheetDrawingPosition { offset_x: 0., offset_y: 0., width: 48., height: 64. },
            crop: [0.; 4],
            rotation: 0.,
        });
        sheet.set_cell(65, 2, CellValue::Text("Tail".into()));
        let html = render(&serde_json::to_value(workbook).unwrap(), false)
            .unwrap()
            .html;
        let pages: Vec<_> = html.split("class=\"sheet-page\"").skip(1).collect();
        assert_eq!(pages.len(), 3);
        for page in &pages[..2] {
            assert!(page.contains("height:984px"));
            assert!(page.contains("border-bottom:"));
            assert!(page.contains("#123456"));
            assert!(page.contains("Merged label"));
            assert!(page.contains("Boundary image"));
        }
        assert!(!pages[2].contains("Merged label"));
        assert!(!pages[2].contains("Boundary image"));
        assert!(pages[2].contains("Tail"));
    }

    #[test]
    fn dense_rows_and_many_merged_ranges_cannot_amplify_layout_work() {
        let mut workbook = Workbook::new("Bounded layout".into());
        let sheet = &mut workbook.sheets[0];
        sheet.set_cell(999, 0, CellValue::Text("Last row".into()));
        sheet.merged_cells = vec![
            MergedRange {
                start: CellRef::new(0, 0),
                end: CellRef::new(0, 0)
            };
            5_000
        ];
        assert!(
            render(&serde_json::to_value(workbook).unwrap(), false)
                .unwrap_err()
                .contains("layout-work budget")
        );
    }
}
