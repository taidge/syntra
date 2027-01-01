use super::*;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use syntra_doc_engine::writer::*;

#[path = "writer_borders.rs"]
mod borders;
use borders::TablePaint;
pub use borders::writer_table_borders;
#[path = "writer_sections.rs"]
mod pages;
#[path = "writer_placement.rs"]
mod placement;
pub use pages::{RunningLine, bind_page_fields, note_preview, running_lines};
#[path = "writer_pagination.rs"]
mod pagination;
pub use pagination::{PageProbe, PageProbes, render_pdf_layers};

/// Keep grid offsets, headers, pagination and cell formatting identical for
/// HTML downloads, Markdown table fragments and printed Writer documents.
pub fn writer_table_html<E>(
    table: &Table,
    out: &mut String,
    mut contents: impl FnMut(&TableCell, &mut String) -> Result<(), E>,
) -> Result<(), E> {
    table_html(table, out, |_, cell, out| contents(cell, out))
}

fn table_html<E>(
    table: &Table,
    out: &mut String,
    mut contents: impl FnMut(bool, &TableCell, &mut String) -> Result<(), E>,
) -> Result<(), E> {
    let paint = TablePaint::new(table);
    open_table(table, out, false);
    // HTML row spans stop at row group boundaries. Resume only the
    // crossing cells in the first body row, without replaying their blocks.
    let (count, overhang) = table.header_span();
    let mut boundary = header_boundary(table, count, overhang).unwrap_or_default();
    let (head, body) = table.rows.split_at(count);
    if !head.is_empty() {
        out.push_str("<thead>");
        table_rows(&paint, head, out, None, |_, cell, out| {
            contents(true, cell, out)
        })?;
        out.push_str("</thead>");
    }
    // Keep the same safe cut points as the editor and the note planner.
    for (_, rows) in row_groups(body, overhang) {
        out.push_str("<tbody>");
        table_rows(
            &paint,
            rows,
            out,
            boundary.take().as_deref(),
            |_, cell, out| contents(false, cell, out),
        )?;
        out.push_str("</tbody>");
    }
    out.push_str("</table>");
    Ok(())
}

/// Return CSS for the table and its columns. A complete grid supplies the
/// initial width when no preference is given. A preferred width scales the
/// grid, including in a nested cell or in a repeated header on a new page.
pub fn writer_table_geometry(table: &Table) -> (String, Vec<String>) {
    use table::{Layout, Width};
    let widths = &table.column_widths;
    let total: f64 = widths.iter().map(|&n| f64::from(n)).sum();
    let complete = total.is_finite() && total > 0. && widths.iter().all(|&w| w > 0.);
    let width = match table.sizing.width {
        Some(Width::Twips(n)) if n > 0 => format!("{}pt", f64::from(n) / 20.),
        Some(Width::Percent50(n)) if n > 0 => format!("{}%", f64::from(n) / 50.),
        _ if complete => format!("{total}px"),
        _ => "100%".into(),
    };
    let layout = match table.sizing.layout {
        Some(Layout::Autofit) => "auto",
        _ => "fixed",
    };
    let columns = widths
        .iter()
        .map(|&n| {
            if complete {
                format!("{}%", f64::from(n) * 100. / total)
            } else if n.is_finite() && n > 0. {
                format!("{n}px")
            } else {
                "auto".into()
            }
        })
        .collect();
    (
        format!("width:{width};max-width:100%;table-layout:{layout}"),
        columns,
    )
}

fn open_table(table: &Table, out: &mut String, note: bool) {
    out.push_str("<table");
    let compact = note
        || table
            .rows
            .iter()
            .any(|row| row.cells.iter().any(|cell| cell.layout.is_some()));
    table_attributes(table, out, compact);
}

fn table_attributes(table: &Table, out: &mut String, compact: bool) {
    let (style, columns) = writer_table_geometry(table);
    let margin = if compact { "margin:0;" } else { "" };
    write!(out, r#" style="{margin}{style}">"#).unwrap();
    if !columns.is_empty() {
        out.push_str("<colgroup>");
        for width in columns {
            write!(out, r#"<col style="width:{width}">"#).unwrap();
        }
        out.push_str("</colgroup>");
    }
}

fn table_rows<E>(
    paint: &TablePaint,
    rows: &[TableRow],
    out: &mut String,
    first: Option<&[table::Slot<'_>]>,
    contents: impl FnMut(usize, &TableCell, &mut String) -> Result<(), E>,
) -> Result<(), E> {
    render_rows(paint, rows, out, first, RowFragment::Start, contents)
}

fn row_points(height: RowHeight) -> f32 {
    height.twips.min(31680) as f32 / 20.
}

enum RowFragment<'a> {
    Start,
    Continued,
    Covered(&'a str),
}

fn render_rows<E>(
    paint: &TablePaint,
    rows: &[TableRow],
    out: &mut String,
    mut first: Option<&[table::Slot<'_>]>,
    fragment: RowFragment<'_>,
    mut contents: impl FnMut(usize, &TableCell, &mut String) -> Result<(), E>,
) -> Result<(), E> {
    use std::fmt::Write;
    fn gap(out: &mut String, width: u32) {
        if width > 0 {
            write!(
                out,
                r#"<td aria-hidden="true" colspan="{width}" style="border:0;padding:0"></td>"#
            )
            .unwrap();
        }
    }
    let mut continuation_probe = match fragment {
        RowFragment::Covered(mark) => mark,
        _ => "",
    };
    for (i, row) in rows.iter().enumerate() {
        let height = row
            .height
            .filter(|h| h.exact || i > 0 || !matches!(fragment, RowFragment::Continued));
        if row.keep_together || height.is_some() {
            out.push_str("<tr style=\"");
            if let Some(height) = height {
                write!(out, "height:{}pt;", row_points(height)).unwrap();
            }
            if row.keep_together {
                out.push_str("break-inside:avoid");
            }
            out.push_str("\">");
        } else {
            out.push_str("<tr>");
        }
        gap(out, row.grid_before);
        let mut render = |cell: &TableCell, span: u32, continuation: bool| -> Result<(), E> {
            // A CSS row height is a minimum. Only take content out of table
            // sizing if every row spanned by the cell has a fixed height.
            let offset = cell.row_span.saturating_sub(span);
            let span = (span as usize).min(rows.len() - i);
            let fixed = !continuation
                && span > 0
                && rows[i..i + span]
                    .iter()
                    .all(|r| r.height.is_some_and(|h| h.exact));
            let background = color(cell.background_color.as_deref(), "transparent");
            write!(
                out,
                r#"<td colspan="{}" rowspan="{}"{} style="background:{background};"#,
                cell.col_span,
                span,
                rotation_attribute(cell.layout.as_ref().and_then(|l| l.text_flow))
            )
            .unwrap();
            let mut vectors = String::new();
            paint.write(cell, offset, span as u32, out, Some(&mut vectors));
            if !fixed && !vectors.is_empty() {
                out.push_str("position:relative;");
            }
            if fixed {
                out.push_str(r#"position:relative;padding:0;vertical-align:top;"><div data-writer-fixed style="position:absolute;inset:0;overflow:clip;display:flow-root;"#);
            }
            if let Some(layout) = &cell.layout {
                if let Some(flow) = layout.text_flow {
                    out.push_str(flow.css());
                }
                let align = match (fixed, layout.vertical_alignment) {
                    (true, CellVerticalAlignment::Top) => "align-content:start",
                    (true, CellVerticalAlignment::Center) => "align-content:safe center",
                    (true, CellVerticalAlignment::Bottom) => "align-content:safe end",
                    (false, CellVerticalAlignment::Top) => "vertical-align:top",
                    (false, CellVerticalAlignment::Center) => "vertical-align:middle",
                    (false, CellVerticalAlignment::Bottom) => "vertical-align:bottom",
                };
                let [t, r, b, l] = layout
                    .padding
                    .map(|v| finite(v.unwrap_or(0.) as f64, 0., 0., 1000.));
                write!(out, "{align};padding:{t}pt {r}pt {b}pt {l}pt").unwrap();
            }
            if continuation {
                out.push_str("\" aria-hidden=\"true\">");
                out.push_str(std::mem::take(&mut continuation_probe));
            } else {
                out.push_str("\">");
                contents(i, cell, out)?;
                if fixed {
                    out.push_str("</div>");
                }
            }
            if !vectors.is_empty() {
                write!(out, r#"<svg aria-hidden="true" style="position:absolute;inset:0;width:100%;height:100%;pointer-events:none;overflow:visible" xmlns="http://www.w3.org/2000/svg">{vectors}</svg>"#).unwrap();
            }
            out.push_str("</td>");
            Ok(())
        };
        if let Some(slots) = first.take() {
            for slot in slots {
                match *slot {
                    table::Slot::Owner(index) => {
                        let cell = &row.cells[index];
                        render(cell, cell.row_span, false)?;
                    }
                    table::Slot::Continuation(owner, remaining) => render(owner, remaining, true)?,
                }
            }
        } else {
            for cell in &row.cells {
                render(cell, cell.row_span, false)?;
            }
        }
        gap(out, row.grid_after);
        out.push_str("</tr>");
    }
    Ok(())
}

fn header_boundary(
    table: &Table,
    count: usize,
    overhang: usize,
) -> Result<Option<Vec<table::Slot<'_>>>, String> {
    if overhang == 0 {
        return Ok(None);
    }
    Ok(table.grid()?.rows.into_iter().nth(count))
}

// A vertical merge can overlap the start of another merge. Start with
// the header overhang, then close each group over all intersecting merges.
fn row_groups(
    mut rows: &[TableRow],
    mut overhang: usize,
) -> impl Iterator<Item = (usize, &[TableRow])> {
    let total = rows.len();
    std::iter::from_fn(move || {
        if rows.is_empty() {
            return None;
        }
        let start = total - rows.len();
        let mut end = std::mem::take(&mut overhang).max(1);
        for (i, row) in rows.iter().enumerate() {
            if i == end {
                break;
            }
            for cell in &row.cells {
                end = end.max(i.saturating_add(cell.row_span as usize));
            }
        }
        let (group, rest) = rows.split_at(end.min(rows.len()));
        rows = rest;
        Some((start, group))
    })
}

fn printable_document(content: &Value) -> Result<WriterDocument, String> {
    let view = review_changes(content, None, ReviewDecision::Accept)?;
    serde_json::from_value::<WriterDocument>(view)
        .map_err(|error| format!("Cannot render Writer PDF: {error}"))
}

pub(super) fn render(content: &Value) -> Result<PrintDocument, String> {
    let document = printable_document(content)?;
    render_document(&document, false)
}

pub(super) fn render_document(
    document: &WriterDocument,
    editing: bool,
) -> Result<PrintDocument, String> {
    let fields = pages::BodyPages::seed(false);
    let (labels, _) = fields.evaluate(document)?;
    let mut plan = LayoutPlan::new(document);
    plan.editing = editing;
    if plan.pictures == PictureFlow::Paper {
        // A standalone reader has no separate artwork layer or page probes.
        plan.pictures = PictureFlow::Continuous;
    }
    render_layout(document, &plan, None, false, &fields, &labels)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PictureFlow {
    Normal,
    Continuous,
    Paper,
}

struct LayoutPlan<'a> {
    editing: bool,
    sections: Vec<&'a DocumentSection>,
    columns: ColumnPlan,
    measured_columns: bool,
    shared: bool,
    pictures: PictureFlow,
    note_overhang: bool,
    exclusions: placement::Exclusions,
}

impl<'a> LayoutPlan<'a> {
    fn new(doc: &'a WriterDocument) -> Self {
        let sections = doc.ordered_sections();
        let mut columns = doc.column_plan(&sections);
        let mut layouts = std::iter::once(&doc.professional.first_section)
            .chain(sections.iter().map(|s| &s.layout));
        // A fixed set of line cuts cannot be reused across unequal tracks
        // or when a continuous section changes the number of columns.
        let mut previous = 1;
        let mut multiple = false;
        let mut measured_columns = layouts.any(|s| {
            let grid = s.columns.as_ref().unwrap_or(&TextColumns::SINGLE);
            multiple |= grid.count() > 1;
            let changed = grid.count() != previous;
            previous = grid.count();
            !grid.uniform()
                || (grid.count() > 1 && !s.flow_style().is_empty())
                || (changed && s.break_kind.as_deref() == Some("continuous"))
        });
        let shared = !columns.joins.is_empty()
            || sections
                .iter()
                .any(|s| s.layout.break_kind.as_deref() == Some("continuous"));
        let mut anchored_wrap = false;
        let mut anchors = 0;
        let mut separate_pictures = false;
        let mut note_overhang = false;
        WriterDocument::visit_body_runs(&doc.body, &mut |r| {
            if let Some(note) = &r.note {
                note_overhang |= note.paragraph_formats.iter().any(|f| {
                    [
                        f.start_indent_chars.or(f.start_indent_pt),
                        f.end_indent_chars.or(f.end_indent_pt),
                        f.first_line_indent_chars.or(f.first_line_indent_pt),
                    ]
                    .into_iter()
                    .flatten()
                    .any(|d| d < 0.)
                });
            }
            if let Some(anchor) = r.picture.as_ref().and_then(|p| p.anchor.as_ref()) {
                anchored_wrap |= anchor.wraps_both_sides();
                anchors += 1;
                separate_pictures |= !anchor.allow_overlap;
            }
        });
        // Native multicol clips the part of a picture extending into
        // the next column and cannot reserve space in that column.
        measured_columns |= anchored_wrap && multiple;
        if measured_columns {
            columns.wraps.clear();
        }
        Self {
            sections,
            columns,
            editing: false,
            measured_columns,
            shared,
            pictures: if anchors > 1 && separate_pictures {
                PictureFlow::Paper
            } else {
                PictureFlow::Normal
            },
            note_overhang,
            exclusions: Default::default(),
        }
    }
}

fn render_layout(
    document: &WriterDocument,
    plan: &LayoutPlan,
    mut notes: Option<&mut pagination::Notes>,
    defer_running: bool,
    fields: &pages::BodyPages,
    labels: &[String],
) -> Result<PrintDocument, String> {
    let first = &document.professional.first_section;
    let mut running = RunningParts::default();
    running.advance(first);
    let (width, height, mut css) = page_css(
        "writer_base",
        &document.page_settings,
        plan.note_overhang,
        (!defer_running).then_some((running.normal, first)),
    )?;
    let page = &document.page_settings;
    let [top, right, bottom, left] = page.body_margins_mm();
    css.push_str(&format!(
        ":root{{{}--writer-page-margins:{}mm {}mm {}mm {}mm}}",
        page.picture_variables(),
        top,
        right,
        bottom,
        left
    ));
    // Unresolved page offsets are relative to the wrong column. Showing
    // them in a measurement pass can overflow a grid and move section probes.
    css.push_str("[data-paper],[data-page-anchor]:not([data-measured]){display:none!important}body{line-height:1.15}p,div[role=paragraph],h1,h2,h3,h4,h5,h6,li{position:relative;isolation:isolate}.writer-minimum-line>span{line-height:normal}.writer-section{page:writer_base}p,div[role=paragraph]{margin:0 0 8pt;min-height:1em;white-space:pre-wrap;overflow-wrap:anywhere;orphans:2;widows:2}h1,h2,h3,h4,h5,h6{margin:12pt 0 8pt;break-after:avoid;white-space:pre-wrap}table{writing-mode:horizontal-tb;text-orientation:mixed;border-collapse:collapse;width:100%;table-layout:fixed;margin:8pt 0}td{padding:5pt;vertical-align:top;overflow-wrap:anywhere}td :is(p,div[role=paragraph]):last-child{margin-bottom:0}pre{font-family:monospace,'Office CJK',sans-serif;white-space:pre-wrap;overflow-wrap:anywhere;background:#f3f4f6;padding:8pt;font-size:10pt}blockquote{border-left:3pt solid #9ca3af;margin:8pt 0;padding-left:12pt}figure{margin:8pt 0;break-inside:avoid}figure img{max-width:100%;object-fit:contain}li{white-space:pre-wrap}li :is(p,div[role=paragraph]){margin:0}.writer-page-break{break-after:page;height:0}a{color:inherit}ul,ol{padding-left:24pt}");
    for (index, size) in Heading::SIZES_PT.into_iter().enumerate() {
        write!(css, "h{}{{font-size:{size}pt}}", index + 1).unwrap();
    }
    // Word suppresses paragraph space-before on the first block after an
    // explicit page break; applying the heading's normal before-spacing here
    // would move every new-page heading down by an extra paragraph gap.
    css.push_str(".writer-page-break+*{margin-top:0!important}");
    if !defer_running && first.different_first_page {
        css.push_str("@page:first{@top-left{content:none}@top-center{content:none}@top-right{content:none}@bottom-left{content:none}@bottom-center{content:none}@bottom-right{content:none}}");
    }
    // Chromium clips glyphs to the @page content rectangle. Keep the same
    // column width but put horizontal margins on the section when a note
    // needs to print in either side margin.
    if plan.note_overhang {
        css.push_str("@media print{.writer-section{margin-left:var(--writer-margin-left);margin-right:var(--writer-margin-right)}}");
    }
    // Chrome runs beforeprint while screen layout is still active. Measure
    // tabs with each section's printable width, including landscape sections.
    css.push_str("@media screen{.writer-section{width:calc(var(--writer-page-width) - var(--writer-margin-left) - var(--writer-margin-right))}}");
    css.push_str(WRITER_CSS);
    for (key, [x, y, w, h]) in &plan.exclusions {
        // Identities come from body drawing order or note paragraph and ordinal.
        write!(
            css,
            r#"[data-writer-exclusion="{key}"]{{--writer-wrap-rect:{x} {y} {w} {h}}}"#
        )
        .unwrap();
    }
    if let Some(layout) = &mut notes {
        layout.begin(&document.professional.first_section, page, &mut css, 1)?;
    } else {
        writer_note_styles(document, &mut css);
    }
    let formats = document
        .professional
        .paragraph_formats
        .iter()
        .map(|format| (format.block_id, format))
        .collect::<HashMap<_, _>>();
    let mut state = WriterState {
        editing: plan.editing,
        fields: FieldLabels::collect(document, labels, fields.track_sequences)?,
        wrap_pages: fields.wrap_pages.iter(),
        physical: 1,
        pictures: plan.pictures,
        wrapped: 0,
        professional: &document.professional,
        notes,
        formats,
        remaining: MAX_OBJECTS,
    };
    // A disposable measurement PDF only needs link rectangles. Chrome
    // otherwise emits several tagged objects per probe, often more than
    // the entire final document. Preserve the tags on every delivered PDF.
    let mut body = String::from(if state.notes.as_ref().is_some_and(|n| n.measuring()) {
        r#"<main aria-hidden="true">"#
    } else {
        "<main>"
    });
    let sections = &plan.sections;
    let mut section_index = 0;
    let end_index = |i: usize| {
        sections
            .get(i)
            .map_or(document.body.len(), |s| s.start_block)
    };
    let open_sheet = |body: &mut String,
                      notes: &Option<&mut pagination::Notes>,
                      section: usize,
                      start: usize|
     -> Result<(ColumnFlow, bool), String> {
        if notes.as_ref().is_some_and(|n| n.has_grid()) {
            body.push_str(r#"<div class="writer-sheet">"#);
            return Ok((ColumnFlow::default(), false));
        }
        let layout = if section == 0 {
            first
        } else {
            &sections[section - 1].layout
        };
        let forced = plan.columns.starts.get(&start).copied().unwrap_or_default();
        // An omitted w:cols still occupies one track. Its last physical
        // page and footnotes determine the room left for a continuous section.
        let columns = layout.columns.as_ref().unwrap_or(&TextColumns::SINGLE);
        // A continued note switches to physical row breaks. Its page-wide
        // head and tail must not be fragmented again by a single-track grid.
        let mut flow = if plan.measured_columns && notes.as_ref().is_none_or(|n| n.measure_sheet())
        {
            columns.measured_flow()?
        } else {
            columns.flow(forced)?
        };
        let writing = layout.flow_style();
        if !writing.is_empty() && flow.css.is_empty() {
            write!(
                body,
                r#"<div class="writer-sheet" data-writer-column-flow="vertical"><div data-writer-track style="{writing}">"#
            )
            .unwrap();
            return Ok((flow, true));
        }
        let rotation = rotation_attribute(layout.text_flow);
        flow.css.insert_str(0, &writing);
        if plan.columns.flowing.contains(&start) {
            if flow.grid() {
                write!(body, r#"<div class="writer-sheet"{rotation} data-writer-column-flow {}style="{}"><div data-writer-track>"#, flow.balance_attribute(), flow.css).unwrap();
            } else {
                write!(body, r#"<div class="writer-sheet"{rotation} style="{}column-fill:auto;"><div style="position:relative">"#, flow.css).unwrap();
            }
            return Ok((flow, true));
        }
        write!(
            body,
            r#"<div class="writer-sheet"{rotation} {}style="{}">"#,
            flow.balance_attribute(),
            flow.css
        )
        .unwrap();
        if flow.grid() {
            body.push_str(r#"<div style="position:relative">"#);
        }
        Ok((flow, false))
    };
    let close_sheet = |body: &mut String, flow: &ColumnFlow, flowing: bool| {
        if flowing || flow.grid() {
            body.push_str("</div>");
        }
        body.push_str("</div>");
    };
    body.push_str(pages::SECTION);
    body.push_str(r#"<section class="writer-section">"#);
    let mut group = 1;
    let (mut flow, mut flowing) = open_sheet(&mut body, &state.notes, 0, 0)?;
    let mut column = 0;
    let mut page_name = "writer_base".to_string();
    if plan.shared {
        css.push_str(".writer-section{position:relative}");
    }
    for (index, block) in document.body.iter().enumerate() {
        if let Some(section) = sections
            .get(section_index)
            .filter(|section| section.start_block == index)
        {
            let previous = section_index
                .checked_sub(1)
                .map_or(page, |i| &sections[i].page_settings);
            let joined = plan.columns.joins.contains(&index);
            running.advance(&section.layout);
            section_index += 1;
            if joined && let Some(layout) = state.notes.as_mut().filter(|n| n.has_grid()) {
                layout.join_column(&mut body);
            } else if joined {
                // A section may consume multiple columns and pages. Let
                // the print engine fragment the text before advancing.
                body.push_str(pages::COLUMN_END);
                body.push_str("</div>");
                body.push_str(pages::SECTION);
                body.push_str(if flow.grid() {
                    "<div data-writer-track>"
                } else {
                    r#"<div style="position:relative;break-before:column">"#
                });
            } else {
                group += 1;
                let continuous = section.continues_on(previous);
                if !continuous {
                    if !matches!(document.body[index - 1], Block::PageBreak)
                        && !plan.columns.wraps.contains(&(index - 1))
                    {
                        state.physical += 1;
                    }
                    state.physical += usize::from(section.layout.blank_before(state.physical));
                    page_name = format!("writer_section_{}", section_index - 1);
                    let (_, _, section_css) = page_css(
                        &page_name,
                        &section.page_settings,
                        plan.note_overhang,
                        (!defer_running).then_some((running.normal, &section.layout)),
                    )?;
                    css.push_str(&section_css);
                }
                if let Some(notes) = &mut state.notes {
                    notes.close_grid(&mut body);
                }
                close_sheet(&mut body, &flow, flowing);
                if !continuous && let Some(layout) = &mut state.notes {
                    layout.end_sheet(&mut body);
                }
                write!(
                    body,
                    "{}</section>{}<section class=\"writer-section\"{} style=\"page:{page_name};{}{}\">",
                    pages::COLUMN_END, pages::SECTION,
                    if continuous { " data-writer-continuous" } else { "" },
                    section.page_settings.picture_variables(),
                    if continuous { "" } else { "break-before:page" }
                )
                .unwrap();
            }
            if let Some(layout) = &mut state.notes {
                layout.begin(&section.layout, &section.page_settings, &mut css, group)?;
            }
            if !joined {
                (flow, flowing) = open_sheet(&mut body, &state.notes, section_index, index)?;
                column = 0;
            }
        }
        if matches!(block, Block::PageBreak) || plan.columns.wraps.contains(&index) {
            if let Some(layout) = &mut state.notes {
                layout.close_grid(&mut body);
            }
            state.physical += 1;
            // A page break inside a grid cell only fragments that track.
            close_sheet(&mut body, &flow, flowing);
            state.block(&Block::PageBreak, &mut body, 0)?;
            if let Some(layout) = &mut state.notes {
                layout.start_page();
            }
            (flow, flowing) = open_sheet(&mut body, &state.notes, section_index, index + 1)?;
            column = 0;
        } else if matches!(block, Block::ColumnBreak { .. })
            && let Some(layout) = state.notes.as_mut().filter(|n| n.has_grid())
        {
            layout.force_column();
        } else if flowing && flow.grid() && matches!(block, Block::ColumnBreak { .. }) {
            body.push_str("</div><div data-writer-track>");
        } else if flow.grid() && matches!(block, Block::ColumnBreak { .. }) {
            column += 1;
            column_divider(&mut body, &flow, column);
        } else {
            let part = state
                .notes
                .as_ref()
                .filter(|_| document.body.len() >= 128)
                .map(|notes| {
                    notes.paragraph_batch(
                        &document.body[index..end_index(section_index)],
                        &state.formats,
                    )
                })
                .unwrap_or_default();
            let keep_next = state.block_part(block, &mut body, 0, part)?;
            if let Some(layout) = &mut state.notes {
                let keep = keep_next
                    && index + 1 < end_index(section_index)
                    && !matches!(
                        document.body[index + 1],
                        Block::PageBreak | Block::ColumnBreak { .. }
                    );
                layout.end_block(&mut body, keep);
            }
        }
    }
    if document.body.is_empty() {
        body.push_str("<p>&#160;</p>");
    }
    if !document.professional.bibliography.is_empty() {
        body.push_str("<section><h2>References</h2><ol>");
        for reference in &document.professional.bibliography {
            body.push_str(&format!(
                "<li>{}. {}{}</li>",
                escape(&reference.author),
                escape(&reference.title),
                reference
                    .year
                    .map(|year| format!(" ({year})"))
                    .unwrap_or_default()
            ));
        }
        body.push_str("</ol></section>");
    }
    if let Some(layout) = &mut state.notes {
        layout.close_grid(&mut body);
    }
    close_sheet(&mut body, &flow, flowing);
    if let Some(layout) = &mut state.notes {
        layout.finish(&mut body);
    } else {
        notes_html(document, &mut body, &state.fields)?;
    }
    body.push_str("</section></main>");
    append_writer_tabs(document, &mut body);
    Ok(html(&document.title, &css, &body, width, height))
}

fn page_css(
    name: &str,
    settings: &PageSettings,
    note_overhang: bool,
    running: Option<(RunningPair, &SectionLayout)>,
) -> Result<(f64, f64, String), String> {
    let mut width = f64::from(settings.width_mm);
    let mut height = f64::from(settings.height_mm);
    if !width.is_finite()
        || !height.is_finite()
        || !(20.0..=2000.).contains(&width)
        || !(20.0..=2000.).contains(&height)
    {
        return Err("PDF page dimensions must be finite and between 20 and 2000 mm".into());
    }
    if settings.orientation == Orientation::Landscape && width < height {
        std::mem::swap(&mut width, &mut height);
    }
    let margins = settings.body_margins_mm().map(f64::from);
    if margins
        .iter()
        .any(|margin| !margin.is_finite() || *margin < 0.)
        || margins[0] + margins[2] > height - 5.
        || margins[1] + margins[3] > width - 5.
    {
        return Err("PDF page margins leave no printable content area".into());
    }
    let [top, right, bottom, left] = margins;
    let (left, right) = if note_overhang {
        (0., 0.)
    } else {
        (left, right)
    };
    let mut css = format!(
        "@page {name}{{size:{width}mm {height}mm;margin:{top}mm {right}mm {bottom}mm {left}mm;"
    );
    if let Some((pair, layout)) = running {
        pages::simple(&mut css, pair, layout);
    }
    css.push('}');
    Ok((width, height, css))
}

// Pagination can interleave cells and relocate notes. Associate each result
// with its immutable source run for this render only. The address is an
// identity key, never dereferenced or retained beyond the layout pass.
#[derive(Default)]
struct FieldLabels<'a>(HashMap<*const TextRun, (&'a str, Option<usize>)>);

impl<'a> FieldLabels<'a> {
    fn new() -> Self {
        Self::default()
    }

    fn collect(doc: &WriterDocument, labels: &'a [String], track: bool) -> Result<Self, String> {
        let mut fields = Self::new();
        if labels.is_empty() {
            return Ok(fields);
        }
        let mut location = 0;
        let mut source = labels.iter();
        for (_, blocks) in doc.field_stories() {
            WriterDocument::visit_body_runs(blocks, &mut |run| {
                if let Some(field) = &run.field
                    && let Some(value) = source.next()
                {
                    let slot = field.needs_location(track).then(|| {
                        let n = location;
                        location += 1;
                        n
                    });
                    fields.0.insert(std::ptr::from_ref(run), (value, slot));
                }
            });
        }
        if fields.0.len() != labels.len() {
            return Err("Unused Writer field result".into());
        }
        Ok(fields)
    }

    fn get(&self, run: &TextRun) -> Result<(&'a str, Option<usize>), String> {
        self.0
            .get(&std::ptr::from_ref(run))
            .copied()
            .ok_or_else(|| "Missing Writer field result".into())
    }
}

fn styled_field(
    run: &TextRun,
    fields: &FieldLabels,
    out: &mut String,
    line: Option<&FontLineBox>,
    metrics: &std::collections::BTreeMap<String, FontMetrics>,
) -> Result<(), String> {
    let (label, slot) = fields.get(run)?;
    if let Some(index) = slot {
        write!(
            out,
            r#"<span style="display:inline-block">{}<!--field:{index}-->"#,
            pages::FIELD
        )
        .unwrap();
    }
    styled_run(run, label, out, line, metrics, None, None)?;
    if slot.is_some() {
        out.push_str("</span>");
    }
    Ok(())
}

struct WriterState<'a> {
    editing: bool,
    fields: FieldLabels<'a>,
    wrap_pages: std::slice::Iter<'a, bool>,
    // Initial parity for explicit breaks before PDF measurements exist.
    physical: usize,
    pictures: PictureFlow,
    wrapped: usize,
    professional: &'a ProfessionalLayout,
    notes: Option<&'a mut pagination::Notes>,
    formats: HashMap<uuid::Uuid, &'a ParagraphFormat>,
    remaining: usize,
}

fn alignment(value: Alignment) -> &'static str {
    match value {
        Alignment::Left => "left",
        Alignment::Center => "center",
        Alignment::Right => "right",
        Alignment::Justify => "justify",
    }
}

struct ParagraphIndents {
    start: String,
    end: String,
    first: String,
    dir: &'static str,
    align: &'static str,
}

fn paragraph_indents(format: Option<&ParagraphFormat>, align: Alignment) -> ParagraphIndents {
    let distance = |chars: Option<f32>, points: Option<f32>| {
        if let Some(value) = chars {
            format!("{}em", finite(f64::from(value), 0., -100., 100.))
        } else {
            format!(
                "{}pt",
                finite(points.map(f64::from).unwrap_or_default(), 0., -1000., 1000.)
            )
        }
    };
    let start = distance(
        format.and_then(|f| f.start_indent_chars),
        format.and_then(|f| f.start_indent_pt),
    );
    let end = distance(
        format.and_then(|f| f.end_indent_chars),
        format.and_then(|f| f.end_indent_pt),
    );
    let first = distance(
        format.and_then(|f| f.first_line_indent_chars),
        format.and_then(|f| f.first_line_indent_pt),
    );
    let mut align = format.and_then(|f| f.alignment).unwrap_or(align);
    let direction = format.and_then(|f| f.direction);
    let dir = if direction.is_some_and(|d| d.rtl) {
        align = match align {
            Alignment::Left => Alignment::Right,
            Alignment::Right => Alignment::Left,
            other => other,
        };
        "direction:rtl;"
    } else if direction.is_some() {
        "direction:ltr;"
    } else {
        ""
    };
    ParagraphIndents {
        start,
        end,
        first,
        dir,
        align: alignment(align),
    }
}

pub fn writer_paragraph_style(
    runs: &[TextRun],
    format: Option<&ParagraphFormat>,
    align: Alignment,
    spacing: Spacing,
) -> String {
    let spacing = format.and_then(|format| format.spacing).unwrap_or(spacing);
    let keep = match format.and_then(|f| f.keep_next) {
        Some(true) => ";break-after:avoid",
        Some(false) => ";break-after:auto",
        None => "",
    };
    let ParagraphIndents {
        start,
        end,
        first,
        dir,
        align,
    } = paragraph_indents(format, align);
    let line = format
        .and_then(|f| f.line_height_pt)
        .map(|value| {
            let points = finite(f64::from(value), 14., 1., 1000.);
            if format.is_some_and(|f| f.line_height_at_least) {
                format!("max(1em,{points}pt)")
            } else {
                format!("{points}pt")
            }
        })
        .unwrap_or_else(|| {
            // Single spacing follows the font's line box. A 1em line can
            // push fallback glyphs across the preceding page boundary.
            if spacing.line_height == 1. {
                "normal".to_owned()
            } else {
                finite(f64::from(spacing.line_height), 1.15, 0.5, 10.).to_string()
            }
        });
    // The paragraph is the reference for em indents and proportional spacing.
    // Notes have a separate superscript box. Unstyled field results
    // inherit the surrounding text instead of introducing a second
    // baseline on every line of a fixed-pitch paragraph.
    let exact = format.is_some_and(|f| f.line_height_pt.is_some() && !f.line_height_at_least);
    let text = runs.iter().filter(|run| {
        let inherit = run.field.is_some() && run.font_size.is_none() && run.font_family.is_none();
        run.picture.is_none() && !(exact && (run.note.is_some() || inherit))
    });
    let first_text = text.clone().next();
    let mut size = first_text
        .and_then(|run| run.font_size)
        .filter(|size| text.clone().all(|run| run.font_size == Some(*size)))
        .map(|size| format!("font-size:{}pt;", finite(f64::from(size), 11., 1., 400.)))
        .unwrap_or_default();
    // A different fallback font on the paragraph adds a second baseline
    // to every line, making even an exact line height grow on each wrap.
    if exact
        && let Some(family) = first_text.and_then(|run| run.font_family.as_deref())
        && text
            .clone()
            .all(|run| run.font_family.as_deref() == Some(family))
    {
        write!(size, "font-family:{};", font(family)).unwrap();
    }
    format!(
        "{size}{dir}margin-block:{}pt {}pt;margin-inline:{start} {end};line-height:{line};text-align:{align};text-indent:{first}{keep}",
        finite(f64::from(spacing.before), 0., 0., 1000.),
        finite(f64::from(spacing.after), 8., 0., 1000.)
    )
}

fn minimum_line_class(format: Option<&ParagraphFormat>) -> &'static str {
    if format.is_some_and(|f| f.line_height_at_least && f.line_height_pt.is_some()) {
        " class=\"writer-minimum-line\""
    } else {
        ""
    }
}

impl WriterState<'_> {
    fn cell(&mut self, cell: &TableCell, out: &mut String, depth: usize) -> Result<(), String> {
        budget(&mut self.remaining)?;
        for block in &cell.blocks {
            self.block(block, out, depth + 1)?;
        }
        Ok(())
    }

    fn table_head(
        &mut self,
        paint: &TablePaint,
        table: &Table,
        depth: usize,
        out: &mut String,
    ) -> Result<(), String> {
        table_attributes(table, out, true);
        let head = &table.rows[..table.repeating_rows()];
        if !head.is_empty() {
            out.push_str("<thead>");
            table_rows(paint, head, out, None, |_, cell, out| {
                self.cell(cell, out, depth)
            })?;
            out.push_str("</thead>");
        }
        Ok(())
    }

    // Use the regular cell renderer to build the shell. Its opening and
    // closing tags surround each fragment, while cell text occurs only once.
    fn table_frame<'a>(
        &mut self,
        frame: &'a Table,
        level: usize,
        opening: &mut String,
    ) -> Result<(&'a [Block], String), String> {
        let paint = TablePaint::new(frame);
        self.table_head(&paint, frame, level, opening)?;
        opening.push_str("<tbody>");
        let row = &frame.rows[frame.repeating_rows()..];
        let mut split = 0;
        table_rows(&paint, row, opening, None, |_, _, out| {
            split = out.len();
            Ok::<_, String>(())
        })?;
        let mut end = opening.split_off(split);
        end.push_str("</tbody></table>");
        Ok((&row[0].cells[0].blocks, end))
    }

    fn note_table(
        &mut self,
        plan: pagination::TableFlow<'_>,
        out: &mut String,
    ) -> Result<(), String> {
        let table = plan.grid;
        let depth = plan.frames.len();
        let body = plan.body;
        let count = body.header;
        let mut parts = Vec::new();
        let mut grid = None;
        let mut shell = TableShell {
            paint: TablePaint::new(table),
            opening: String::new(),
            closing: "</table>".into(),
            header: None,
            depth,
        };
        let mut ends = Vec::new();
        let mut open = true;
        let spacing = Spacing {
            after: 0.,
            ..Default::default()
        };
        for (start, rows, resumed) in self.notes.as_ref().unwrap().body_groups(body) {
            self.notes
                .as_mut()
                .unwrap()
                .group_fragments(start, rows, &mut parts);
            for (index, group, split) in parts.drain(..) {
                if grid.is_none() && (body.needs_grid() || split || resumed) {
                    grid = Some(table.grid()?);
                }
                let notes = self.notes.as_mut().unwrap();
                let page_break = notes.break_here();
                let mut anchors = String::new();
                if !open && page_break {
                    out.push_str(&shell.closing);
                }
                notes.grid_boundary(out);
                let grid_page = notes.has_grid();
                notes.row(shell.header, &mut anchors, spacing);
                if index == 0 {
                    if count > 0 || depth > 0 {
                        notes.begin_header();
                    }
                    for (level, frame) in plan.frames.iter().enumerate() {
                        let (blocks, end) = self.table_frame(frame, level, &mut shell.opening)?;
                        shell.opening.push_str("<table");
                        ends.push((&blocks[1..], end));
                    }
                    for (_, end) in ends.iter().rev() {
                        shell.closing.push_str(end);
                    }
                    self.table_head(&shell.paint, table, depth, &mut shell.opening)?;
                    if count > 0 || depth > 0 {
                        shell.header = self.notes.as_mut().unwrap().end_header(
                            &shell.opening,
                            &shell.closing,
                            &mut anchors,
                        );
                    }
                }
                // Chromium duplicates link annotations for each native thead
                // fragment. Give every planned page its own copy of the header.
                if open || page_break {
                    shell.open(out, page_break && !grid_page)?;
                }
                if index == 0 {
                    self.notes.as_mut().unwrap().covered_rows(
                        body,
                        grid.as_ref(),
                        &shell.paint,
                        out,
                    )?;
                }
                let resume = grid
                    .as_ref()
                    .map(|g| g.rows[body.first() + index].as_slice());
                if split || !self.parallel_row(group, resume, &mut shell, &mut anchors, out)? {
                    note_group_open(out, split);
                    let mut current = 0;
                    table_rows(&shell.paint, group, out, resume, |row, cell, out| {
                        if split && row != current {
                            let notes = self.notes.as_mut().unwrap();
                            notes.end_block(out, false);
                            notes.row(shell.header, &mut anchors, spacing);
                            current = row;
                        }
                        if !anchors.is_empty() {
                            out.push_str(&anchors);
                            anchors.clear();
                        }
                        self.cell(cell, out, depth)
                    })?;
                    out.push_str("</tbody>");
                }
                if index + group.len() == body.rows.len() {
                    out.push_str("</table>");
                    for (level, (tail, end)) in ends.iter().enumerate().rev() {
                        if !tail.is_empty() {
                            out.push_str(r#"<div style="display:flow-root;position:relative">"#);
                            self.notes.as_mut().unwrap().cell_end(out);
                            for block in *tail {
                                self.block(block, out, level + 1)?;
                            }
                            out.push_str("</div>");
                        }
                        out.push_str(end);
                    }
                    break;
                }
                let notes = self.notes.as_mut().unwrap();
                open = notes.continues();
                if open {
                    out.push_str(&shell.closing);
                }
                notes.end_block(out, false);
            }
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, out: &mut String, depth: usize) -> Result<bool, String> {
        self.block_part(block, out, depth, pagination::Part::default())
    }

    fn block_part(
        &mut self,
        block: &Block,
        out: &mut String,
        depth: usize,
        fragment: pagination::Part,
    ) -> Result<bool, String> {
        let mut keep_next = false;
        budget(&mut self.remaining)?;
        if depth > 32 {
            return Err("PDF document nesting exceeds the layout limit".into());
        }
        match block {
            Block::Paragraph(_) | Block::Heading(_) => {
                let (id, content, tag, align, spacing) = match block {
                    Block::Paragraph(p) => (p.id, &p.runs, "p", p.alignment, p.spacing),
                    Block::Heading(h) => (
                        h.id,
                        &h.runs,
                        ["h1", "h2", "h3", "h4", "h5", "h6"][usize::from(h.level.clamp(1, 6) - 1)],
                        Alignment::Left,
                        Spacing {
                            before: 12.,
                            after: 8.,
                            line_height: 1.2,
                        },
                    ),
                    _ => unreachable!(),
                };
                let format = self.formats.get(&id).copied();
                keep_next = format.and_then(|f| f.keep_next).unwrap_or(tag != "p");
                let line_box =
                    office_line_box(content, spacing, format, &self.professional.font_metrics);
                let mut style = writer_paragraph_style(content, format, align, spacing);
                style.push_str(&self.font_style(line_box.as_ref()));
                let class = minimum_line_class(format);
                let notes = self.notes.as_ref().filter(|_| depth == 0);
                // A continued note follows the paragraph in normal flow.
                // Include its floats in the measured height so they cannot
                // push the separator or note text into the next page.
                if notes.as_ref().is_some_and(|n| n.continues())
                    && content.iter().any(|r| {
                        r.picture
                            .as_ref()
                            .and_then(|p| p.anchor.as_ref())
                            .is_some_and(|a| a.wrap != "wrapNone")
                    })
                {
                    style.push_str(";display:flow-root");
                }
                let parts = self
                    .notes
                    .as_mut()
                    .filter(|_| depth == 0 && tag == "p")
                    .map(|notes| notes.parts(content))
                    .transpose()?
                    .flatten();
                let tabs = tab_attributes(content, format);
                let (tag, role) = if tag == "p" {
                    paragraph_element(content)
                } else {
                    (tag, "")
                };
                let full = [fragment];
                for &part in parts.as_deref().unwrap_or(&full) {
                    let mut notes = self.notes.as_deref_mut().filter(|_| depth == 0);
                    let mut spacing = format.and_then(|f| f.spacing).unwrap_or(spacing);
                    let mut extra = String::new();
                    if !part.first() {
                        if let Some(notes) = notes.as_mut() {
                            notes.end_block(out, false);
                        }
                        extra.push_str(";margin-block-start:0;text-indent:0");
                        spacing.before = 0.;
                    }
                    if !part.last() {
                        extra.push_str(";margin-block-end:0;break-after:auto");
                        if align == Alignment::Justify && part.soft_wrap(content) {
                            extra.push_str(";text-align-last:justify");
                        }
                        spacing.after = 0.;
                    }
                    if let Some(notes) = notes.as_mut().filter(|n| n.has_grid()) {
                        notes.grid_boundary(out);
                        extra.push_str(";break-inside:avoid");
                    }
                    let measure = part.measurement(notes.as_deref_mut());
                    let boundary = if notes
                        .as_ref()
                        .is_some_and(|n| !n.has_grid() && n.break_here())
                    {
                        " data-note-break"
                    } else {
                        ""
                    };
                    let identity = if self.editing {
                        format!(r#" data-writer-id="{id}""#)
                    } else {
                        String::new()
                    };
                    write!(
                        out,
                        r#"<{tag}{role}{class}{boundary}{tabs}{measure}{identity} style="{style}{extra}">"#
                    )
                    .unwrap();
                    if let Some(notes) = notes {
                        notes.row(None, out, spacing);
                    }
                    if part.first() {
                        if self.editing && format.is_some_and(|f| f.numbering_label.is_some()) {
                            out.push_str(r#"<span contenteditable="false" data-writer-marker>"#);
                            self.numbering(format, out, line_box.as_ref(), None);
                            out.push_str("</span>");
                        } else {
                            self.numbering(format, out, line_box.as_ref(), None);
                        }
                    }
                    self.runs(content, out, line_box.as_ref(), part)?;
                    if tag == "p"
                        && part.first()
                        && part.last()
                        && content.iter().all(|run| run.text.is_empty())
                    {
                        out.push_str(if self.editing { "<br>" } else { "&#160;" });
                    }
                    write!(out, "</{tag}>").unwrap();
                }
            }
            Block::List(list) => self.list(&list.items, list.ordered, out, depth + 1)?,
            Block::Table(table) => {
                if depth == 0
                    && self.notes.is_some()
                    && let Some(plan) = pagination::table_flow(table)
                {
                    self.note_table(plan, out)?;
                } else {
                    // A nested table may share an outer row with other cells.
                    // Even without a separate page plan its thead can repeat.
                    let headers = table.repeating_rows();
                    let mut defer = headers > 0
                        && table.rows[headers..].iter().any(|r| !r.cells.is_empty())
                        && self.notes.as_mut().is_some_and(|n| n.begin_header());
                    table_html(table, out, |head, cell, out| {
                        if !head && defer {
                            defer = false;
                            self.notes.as_mut().unwrap().release_header(out, "relative");
                        }
                        self.cell(cell, out, depth)
                    })?
                }
            }
            Block::Image(picture) => {
                let source = image(&picture.url)?;
                let width = picture
                    .width
                    .map(|width| {
                        format!("width:{}px;", finite(f64::from(width), 100., 1., 20_000.))
                    })
                    .unwrap_or_default();
                let height = picture
                    .height
                    .map(|height| {
                        format!("height:{}px;", finite(f64::from(height), 100., 1., 20_000.))
                    })
                    .unwrap_or_default();
                out.push_str(&format!("<figure style=\"text-align:{}\"><img src=\"{source}\" alt=\"{}\" style=\"{width}{height}\"></figure>",alignment(picture.alignment),escape(&picture.alt_text)));
            }
            Block::CodeBlock(code) => out.push_str(&format!("<pre>{}</pre>", escape(&code.code))),
            Block::Blockquote(quote) => {
                out.push_str("<blockquote>");
                for block in &quote.blocks {
                    self.block(block, out, depth + 1)?;
                }
                out.push_str("</blockquote>");
            }
            Block::HorizontalRule => out.push_str("<hr>"),
            Block::ColumnBreak { .. } => out.push_str(r#"<div class="writer-column-break"></div>"#),
            Block::PageBreak => out.push_str("<div class=\"writer-page-break\"></div>"),
        }
        if out.len() > MAX_HTML_BYTES {
            return Err("PDF print layout exceeds the rendering budget".into());
        }
        Ok(keep_next)
    }

    fn font_style(&self, line: Option<&FontLineBox>) -> String {
        line.map(|line| {
            format!(
                ";font-family:{};font-size:{}pt;line-height:{}pt",
                font(&line.font_family),
                line.font_size,
                line.line_height_pt
            )
        })
        .unwrap_or_default()
    }

    fn numbering(
        &self,
        format: Option<&ParagraphFormat>,
        out: &mut String,
        line: Option<&FontLineBox>,
        layout: Option<&ListItemLayout>,
    ) {
        if let Some(label) = format.and_then(|format| format.numbering_label.as_deref()) {
            let (mut style, suffix) = layout
                .map(|l| l.label_style(self.professional))
                .unwrap_or_else(|| (String::new(), " "));
            let family = layout
                .and_then(|l| l.label_font_family.as_deref())
                .or_else(|| line.map(|line| line.font_family.as_str()));
            let size = layout
                .and_then(|l| l.label_font_size)
                .or_else(|| line.map(|line| line.font_size));
            if let Some(family) = family {
                style.push_str(&format!("font-family:{};", font(family)));
            }
            if let Some(size) = size {
                style.push_str(&format!(
                    "font-size:{}pt;",
                    finite(f64::from(size), 12., 1., 1000.)
                ));
            }
            if let Some(line) = line {
                let run = TextRun {
                    text: label.into(),
                    font_family: family.map(str::to_owned),
                    font_size: size,
                    ..Default::default()
                };
                if let Some(offset) = office_run_offset(&run, line, &self.professional.font_metrics)
                {
                    style.push_str(&format!(
                        "vertical-align:top;position:relative;top:{offset}pt;line-height:inherit;"
                    ));
                }
            }
            out.push_str(&format!(
                r#"<span data-writer-numbering="true" style="{style}">"#
            ));
            if suffix == "\t" {
                out.push_str(r#"<span style="display:inline-block">"#);
                out.push_str(&escape(label));
                out.push_str("</span>");
            } else {
                out.push_str(&escape(label));
            }
            out.push_str(suffix);
            out.push_str("</span>");
        }
    }

    fn list(
        &mut self,
        items: &[ListItem],
        ordered: bool,
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err("PDF list nesting exceeds the layout limit".into());
        }
        let tag = if ordered { "ol" } else { "ul" };
        let imported = items.iter().any(|item| item.layout.is_some());
        out.push_str(&format!(
            "<{tag}{}>",
            if imported {
                " style=\"padding-left:0;margin:0\""
            } else {
                ""
            }
        ));
        for (index, item) in items.iter().enumerate() {
            budget(&mut self.remaining)?;
            if let Some(layout) = &item.layout {
                let mut spacing = layout.spacing;
                if layout.format.contextual_spacing == Some(true)
                    && items
                        .get(index + 1)
                        .and_then(|item| item.layout.as_ref())
                        .is_some_and(|layout| layout.format.contextual_spacing == Some(true))
                {
                    spacing.after = 0.;
                }
                let mut style = writer_paragraph_style(
                    &item.runs,
                    Some(&layout.format),
                    Alignment::Left,
                    spacing,
                );
                let mut line_runs = item.runs.clone();
                if let Some(family) = &layout.label_font_family {
                    line_runs.push(TextRun {
                        text: layout.format.numbering_label.clone().unwrap_or_default(),
                        font_family: Some(family.clone()),
                        font_size: layout.label_font_size,
                        ..Default::default()
                    });
                }
                let line_box = office_line_box(
                    &line_runs,
                    spacing,
                    Some(&layout.format),
                    &self.professional.font_metrics,
                );
                style.push_str(&self.font_style(line_box.as_ref()));
                let tabs = tab_attributes(&item.runs, Some(&layout.format));
                let (tag, role) = paragraph_element(&item.runs);
                out.push_str(&format!(
                    "<li style=\"list-style:none\"><{tag}{role}{tabs} style=\"{style}\">"
                ));
                self.numbering(Some(&layout.format), out, line_box.as_ref(), Some(layout));
                if self.editing {
                    write!(
                        out,
                        r#"<span data-writer-id="{}" data-list-item>"#,
                        layout.format.block_id
                    )
                    .unwrap();
                }
                self.runs(&item.runs, out, line_box.as_ref(), Default::default())?;
                if self.editing {
                    out.push_str("</span>");
                }
                write!(out, "</{tag}>").unwrap();
            } else {
                let tabs = tab_attributes(&item.runs, None);
                write!(out, "<li{tabs}>").unwrap();
                self.runs(&item.runs, out, None, Default::default())?;
            }
            if !item.children.is_empty() {
                self.list(&item.children, ordered, out, depth + 1)?;
            }
            out.push_str("</li>");
        }
        out.push_str(&format!("</{tag}>"));
        Ok(())
    }
}

/// Give an explicit gutter its own grid track. Only the last track can
/// span additional automatically balanced columns.
pub fn column_divider(out: &mut String, flow: &ColumnFlow, column: usize) {
    out.push_str(r#"</div><div class="writer-column-break" style="break-after:auto;height:auto;width:1px;justify-self:center;background:var(--writer-rule,transparent)"></div>"#);
    let tail = if column == flow.forced {
        flow.tail.as_str()
    } else {
        ""
    };
    write!(out, r#"<div style="position:relative;{tail}">"#).unwrap();
}

pub const WRITER_CSS: &str = r#"@media print{[data-writer-column-flow="vertical"]{display:block!important}[data-writer-column-flow="vertical"]>[data-writer-track]{break-inside:avoid}}.writer-notes{list-style:none;padding:0;margin-top:18pt;border-top:1px solid #9ca3af;white-space:pre-wrap}.writer-notes li:has(.writer-note-anchor){display:flow-root}.writer-note-anchor{position:relative;isolation:isolate;break-inside:avoid}.writer-note-anchor::before{content:"";break-inside:avoid;float:right;width:0;height:var(--note-bottom)}.writer-notes li>sup{float:left;margin-right:.3em}.writer-column-break{break-after:column;height:0}.writer-sheet{display:contents}.writer-sheet:has([data-page-anchor]){display:flow-root;position:relative;isolation:isolate}.writer-page-break+.writer-sheet>:first-child{margin-top:0!important}"#;

const CHARACTER_AXIS: &str = r#" data-text-axis="character""#;
const NOTE_MARGIN: &str = " data-note-margin";
const LINE_AXIS: &str = r#" data-text-axis="line""#;
const FRAME: &str = " data-page-anchor style=\"";
const MEASURED: &str = " data-page-anchor data-measured style=\"";

/// The content PDF plus optional full-bleed artwork. Chromium clips the
/// content to @page margins and can shrink *every* sheet on overflow.
#[derive(Debug)]
pub struct Printed {
    pub bytes: Vec<u8>,
    pub artwork: Option<Artwork>,
}

#[derive(Debug)]
pub struct Artwork {
    pub bytes: Vec<u8>,
    pub targets: Vec<(usize, bool)>,
}

impl Printed {
    fn body(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            artwork: None,
        }
    }
}

/// Prepare the physical page offsets from a disposable print of this layout.
/// All documents without page-relative drawings still print in one pass.
pub fn print_with_page_anchors(
    doc: &WriterDocument,
    html: &str,
    origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Printed, String> {
    print_with_layers(doc, html, PaperLayers::new(), origins, print)
}

type PaperLayers<'a> = std::collections::BTreeMap<(usize, bool), (&'a PageSettings, String)>;

fn paper_sheet(
    index: usize,
    settings: &PageSettings,
    frames: &str,
    css: &mut String,
    body: &mut String,
) -> Result<[f32; 2], String> {
    let (w, h, _) = page_css("paper", settings, false, None)?;
    write!(css, "@page paper{index}{{size:{w}mm {h}mm;margin:0}}").unwrap();
    write!(body,r#"<div style="page:paper{index};position:relative;height:1pt;isolation:isolate;{}">{frames}</div>"#,settings.picture_variables()).unwrap();
    Ok([w, h].map(|mm| (mm * 72. / 25.4) as f32))
}

fn print_with_layers<'a>(
    doc: &'a WriterDocument,
    html: &str,
    mut layers: PaperLayers<'a>,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Printed, String> {
    let (layout, resolved) = locate_drawings(doc, html, &mut layers, &mut origins, &mut print)?;
    print_placed(doc, &layout, layers, &resolved.shifts, print)
}

fn print_placed(
    doc: &WriterDocument,
    layout: &str,
    layers: PaperLayers<'_>,
    shifts: &str,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Printed, String> {
    let mut result = Printed::body(print(layout)?);
    if !layers.is_empty() {
        let mut css = String::new();
        let mut body = String::new();
        let mut targets = Vec::new();
        for (i, (target, (settings, frames))) in layers.into_iter().enumerate() {
            paper_sheet(i, settings, &frames, &mut css, &mut body)?;
            targets.push(target);
        }
        append_writer_tabs(doc, &mut body);
        css.push_str(shifts);
        let drawing = super::html("Writer artwork", &css, &body, 0., 0.);
        result.artwork = Some(Artwork {
            bytes: print(&drawing.html)?,
            targets,
        });
    }
    Ok(result)
}

// Use the same physical sheet assignment, crop and collision resolution
// for the note editor and PDF. The preview needs no final PDF or bitmap layer.
fn locate_drawings<'a, 'b>(
    doc: &'a WriterDocument,
    html: &'b str,
    layers: &mut PaperLayers<'a>,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<(std::borrow::Cow<'b, str>, placement::Resolved), String> {
    let mut placement = placement::Placement::default();
    let layout = if html.contains(FRAME) {
        let prefix = format!("https://writer.invalid/{}/", uuid::Uuid::new_v4());
        let mut layout = String::with_capacity(html.len());
        let mut count = 0;
        let mut rest = html;
        while let Some((before, after)) = rest.split_once(FRAME) {
            // Text and attribute values are escaped. Insert before the entire
            // frame, including its optional hyperlink, so links never nest.
            let (text, tag) = before.rsplit_once('<').ok_or("Missing picture frame")?;
            layout.push_str(text);
            // Keep the containing width for column alignment. A mixed anchor
            // needs the caret or line on its text-relative axis, even when
            // the other axis puts the artwork in a separate margin layer.
            let horizontal = if tag.contains(NOTE_MARGIN) {
                "left:var(--note-column);width:1pt"
            } else if tag.contains(CHARACTER_AXIS) {
                "left:auto;width:1pt"
            } else {
                "left:0;width:100%"
            };
            // A caret in a later paragraph fragment must report that
            // fragment's sheet, even for a fixed vertical page coordinate.
            let top = if tag.contains(LINE_AXIS) || tag.contains(CHARACTER_AXIS) {
                "auto"
            } else {
                "0"
            };
            write!(layout, r#"<a href="{prefix}{count}" style="position:absolute;{horizontal};top:{top};height:1pt"></a><{tag}{MEASURED}display:none!important;"#).unwrap();
            rest = after;
            count += 1;
        }
        layout.push_str(rest);
        let measurement = print(&layout)?;
        layout.clear();
        let positions = origins(&measurement, &prefix, count)?.positions;
        drop(measurement);
        if positions.len() != count {
            return Err("Incomplete PDF anchor measurements".into());
        }
        let mut parts = html.split(FRAME);
        let mut before = parts.next().unwrap();
        layout.push_str(before);
        let sections = doc.ordered_sections();
        let mut section = 0;
        for (
            PageProbe {
                page, x, y, width, ..
            },
            tail,
        ) in positions.into_iter().zip(parts)
        {
            section += before.matches(pages::SECTION).count();
            let even = page % 2;
            let offset = format!(
                "--writer-even:{even};--writer-dx:calc(var(--writer-margin-left) - {x}pt);--writer-dy:calc(var(--writer-margin-top) - {y}pt);"
            );
            if before.ends_with(" data-paper=front") || before.ends_with(" data-paper=back") {
                // Only markup emitted by writer_picture_html can contain FRAME.
                // Keep the same crop, stacking, link and coordinate calculations.
                let (_, tag) = before.rsplit_once('<').ok_or("Missing paper drawing")?;
                let end = if tag.starts_with("a ") {
                    "</a>"
                } else {
                    "</span>"
                };
                let (image, _) = tail.split_once(end).ok_or("Incomplete paper drawing")?;
                let settings = match section {
                    1 => &doc.page_settings,
                    n if n >= 2 && n <= sections.len() + 1 => &sections[n - 2].page_settings,
                    _ => return Err("Missing paper drawing section".into()),
                };
                let (_, frames) = layers
                    .entry((page, tag.ends_with("=back")))
                    .or_insert((settings, String::new()));
                let position = format!("position:absolute;left:{x}pt;top:{y}pt;width:{width}pt");
                let shift = placement.register(page, [x, y], tag, &position, &offset, image)?;
                write!(
                    frames,
                    r#"<div style="{position}{shift}"><{tag}{MEASURED}{offset}{image}{end}</div>"#
                )
                .unwrap();
                layout.push_str(MEASURED);
            } else {
                // Keep the layout box one pixel inside the page to prevent an
                // extra fragment from rounding, then translate the ink and link.
                write!(layout, "{MEASURED}{offset}--writer-box-top:calc(var(--writer-dy) + 1px);translate:0 calc(var(--writer-top) - var(--writer-box-top));").unwrap();
            }
            layout.push_str(tail);
            before = tail;
        }
        std::borrow::Cow::Owned(layout)
    } else {
        std::borrow::Cow::Borrowed(html)
    };
    let resolved = placement.resolve(layers, &mut origins, &mut print)?;
    Ok((layout, resolved))
}

pub fn writer_picture_html(
    picture: &Picture,
    link: Option<&str>,
    out: &mut String,
) -> Result<(), String> {
    picture_frame(picture, link, out, Frame::Normal)
}

#[derive(Clone, Copy)]
enum Frame {
    Normal,
    Note,
    InlineBounds,
    Paper,
    NotePage(uuid::Uuid, usize),
    Separate,
    Wrapped(usize),
    Local,
    Binding { even: bool, measured: bool },
}

fn picture_frame(
    picture: &Picture,
    link: Option<&str>,
    out: &mut String,
    mode: Frame,
) -> Result<(), String> {
    let force_paper = matches!(
        mode,
        Frame::Paper | Frame::Separate | Frame::Wrapped(_) | Frame::NotePage(..)
    );
    let (mut frame, bitmap) = if matches!(mode, Frame::Wrapped(_) | Frame::Local) {
        picture.paper_styles()?
    } else if matches!(mode, Frame::Note | Frame::Paper | Frame::NotePage(..)) {
        picture.note_styles()?
    } else {
        picture.styles()?
    };
    if matches!(mode, Frame::InlineBounds) {
        // The cropped bitmap is absolutely positioned. Only its inline
        // frame participates in line layout on disposable note prints.
        write!(out, r#"<span data-writer-inline style="{frame}"></span>"#).unwrap();
        return Ok(());
    }
    let margin = matches!(mode, Frame::Paper);
    if margin {
        // The outer frame participates in collision and wrap measurements.
        // Probe at the column edge even when the entire bitmap is outside
        // Chrome's content clip. Paint only the inner crop on the paper layer.
        let [x, y, right, bottom] = picture
            .note_bounds()
            .ok_or("Missing note drawing offsets")?;
        let origin = -x;
        write!(
            out,
            r#"<span style="{frame}overflow:visible;--note-column:{origin}px;--note-local:0px">"#
        )
        .unwrap();
        let layer = picture.anchor.as_ref().unwrap().z_index();
        frame = format!(
            "position:absolute;overflow:hidden;top:0;left:var(--note-local,{x}px);width:{}px;height:{}px;z-index:{layer};",
            right - x,
            bottom - y
        );
    }
    let absolute = picture
        .anchor
        .as_ref()
        .filter(|a| force_paper || (!matches!(mode, Frame::Local) && a.page_relative()));
    let reference = if absolute.is_some() {
        FRAME
    } else {
        " style=\""
    };
    let axis = match absolute {
        _ if margin => NOTE_MARGIN,
        Some(a) if a.follows_character() => CHARACTER_AXIS,
        Some(a) if a.follows_line() => LINE_AXIS,
        _ => "",
    };
    // A mixed character/page frame is tied to its measured sheet. In the
    // body, top:0 would instead anchor it to the paragraph's first sheet.
    let paper = match absolute {
        Some(a) if force_paper || a.in_paper_margin() || a.follows_character() => {
            if a.behind {
                " data-paper=back"
            } else {
                " data-paper=front"
            }
        }
        _ => "",
    };
    let source = image(&picture.image.url)?;
    let alt = escape(&picture.image.alt_text);
    let (tag, href) = match link.filter(|v| safe_hyperlink(v)) {
        Some(url) => ("a", format!(" href=\"{}\"", escape(url))),
        None => ("span", String::new()),
    };
    if let Frame::Binding { even, measured } = mode {
        // A binding-relative offset may put the entire picture outside
        // the sheet until the first pass determines its physical parity.
        // Measure the anchor paragraph in that case, not the missing ink.
        let local = picture
            .anchor
            .as_ref()
            .is_some_and(PictureAnchor::wraps_both_sides);
        let sheet = PictureAnchor::sheet_style(even);
        let probe = [pages::FIELD, pages::WRAP].concat();
        let (before, inside) = if local {
            (probe.as_str(), "")
        } else {
            ("", probe.as_str())
        };
        write!(out, "{before}<span").unwrap();
        if local && !measured {
            write!(out, r#" data-writer-binding="{}""#, u8::from(even)).unwrap();
        }
        write!(out, r#" style="{sheet}{frame}">{inside}"#).unwrap();
        if tag == "a" {
            write!(out, r#"<a{href} style="position:absolute;inset:0">"#).unwrap();
        }
    } else {
        let overlap = match mode {
            Frame::Separate | Frame::Wrapped(_) | Frame::NotePage(..) => {
                if absolute.is_some_and(|a| a.allow_overlap) {
                    placement::ALLOW
                } else {
                    placement::AVOID
                }
            }
            _ => "",
        };
        write!(out, "<{tag}{href}").unwrap();
        if matches!(mode, Frame::Normal)
            && picture
                .anchor
                .as_ref()
                .is_some_and(|a| a.binding_wrap() && a.wraps_both_sides())
        {
            out.push_str(" data-writer-binding");
        }
        if let Frame::Wrapped(order) = mode {
            write!(out, r#"{}body-{order}""#, placement::WRAPPED).unwrap();
        }
        if let Frame::NotePage(paragraph, ordinal) = mode {
            if absolute.is_some_and(|a| a.wrap != "wrapNone") {
                write!(out, r#"{}{paragraph}/{ordinal}""#, placement::WRAPPED).unwrap();
            }
            write!(out, r#" data-note-box="{paragraph}/{ordinal}""#).unwrap();
        }
        write!(out, r#"{overlap}{axis}{paper}{reference}{frame}">"#).unwrap();
    }
    write!(
        out,
        r#"<img style="{bitmap}" src="{source}" alt="{alt}"></{tag}>"#
    )
    .unwrap();
    if margin || matches!(mode, Frame::Binding { .. }) && tag == "a" {
        out.push_str("</span>");
    }
    Ok(())
}

fn note_class(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Footnote => "writer-footnote",
        NoteKind::Endnote => "writer-endnote",
    }
}

pub fn writer_note_html(note: &DocumentNote, out: &mut String) {
    let class = note_class(note.kind);
    write!(
        out,
        r##"<sup class="{class}"><a href="#{class}-{}" title="{}"></a></sup>"##,
        note.id,
        escape(&note.text())
    )
    .unwrap();
}

pub fn writer_note_styles(doc: &WriterDocument, out: &mut String) {
    for (note, label) in doc.numbered_notes() {
        write!(
            out,
            r##"sup>a[href="#{}-{}"]::before{{content:"{}"}}"##,
            note_class(note.kind),
            note.id,
            css_string(&label)
        )
        .unwrap();
    }
}

pub fn writer_notes_html(doc: &WriterDocument, out: &mut String) {
    if notes_html(doc, out, &FieldLabels::new()).is_err() {
        out.push_str("[unsupported note]");
    }
}

fn notes_html(doc: &WriterDocument, out: &mut String, fields: &FieldLabels) -> Result<(), String> {
    let notes = doc.numbered_notes();
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        let mut group = notes
            .iter()
            .filter(|(note, _)| note.kind == kind)
            .peekable();
        if group.peek().is_none() {
            continue;
        }
        out.push_str(r#"<ol class="writer-notes">"#);
        for (note, label) in group {
            write!(out, r#"<li id="{}-{}">"#, note_class(kind), note.id).unwrap();
            NoteLayout::new(note, &doc.professional.font_metrics, fields).blocks(
                &note.blocks,
                out,
                NotePart::Whole,
                None,
                Some(&escape(label)),
            )?;
            out.push_str("</li>");
        }
        out.push_str("</ol>");
    }
    Ok(())
}

// Coordinates in the original document. Render both sides directly from
// the borrowed runs, including their links, fonts and inline pictures.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct Cut {
    entry: usize,
    block: usize,
    at: Offset,
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Offset {
    Text { run: usize, byte: usize },
    Row { index: usize, merged: bool },
}

impl Offset {
    fn is_start(self) -> bool {
        matches!(
            self,
            Self::Row { index: 0, .. } | Self::Text { run: 0, byte: 0 }
        )
    }
}

enum NotePart<'a> {
    Whole,
    Measure(pagination::Markers<'a>),
    Head(Cut),
    Tail(Cut),
}

// HTML closes a p at the first table start tag, even through an absolute
// footnote span. Keep the reference, positioned body and following text in
// a single flow container during both measurement and final printing.
fn paragraph_element(runs: &[TextRun]) -> (&'static str, &'static str) {
    if runs.iter().filter_map(|r| r.note.as_deref()).any(|note| {
        note.kind == NoteKind::Footnote && note.blocks.iter().any(|b| matches!(b, Block::Table(_)))
    }) {
        ("div", r#" role="paragraph""#)
    } else {
        ("p", "")
    }
}

#[cfg(test)]
fn note_body(
    note: &DocumentNote,
    metrics: &std::collections::BTreeMap<String, FontMetrics>,
    fields: &FieldLabels,
    out: &mut String,
    part: NotePart<'_>,
) -> Result<(), String> {
    NoteLayout::new(note, metrics, fields).blocks(&note.blocks, out, part, None, None)
}

struct TableShell<'a> {
    paint: TablePaint<'a>,
    opening: String,
    closing: String,
    header: Option<usize>,
    depth: usize,
}

impl TableShell<'_> {
    fn open(&mut self, out: &mut String, page_break: bool) -> Result<(), String> {
        if out.len() + self.opening.len() > MAX_HTML_BYTES {
            return Err("PDF print layout exceeds the rendering budget".into());
        }
        let boundary = if page_break { " data-note-break" } else { "" };
        write!(out, "<table{boundary}{}", self.opening).unwrap();
        // Only the source header participates in field evaluation.
        if self.opening.contains(pages::FIELD) {
            self.opening = self.opening.replace(pages::FIELD, "");
        }
        Ok(())
    }
}

fn note_group_open(out: &mut String, split: bool) {
    out.push_str(if split {
        r#"<tbody class="writer-tall" style="position:relative">"#
    } else {
        r#"<tbody style="position:relative;break-inside:avoid">"#
    });
}

fn note_grid(
    table: &Table,
    out: &mut String,
    block: usize,
    part: &mut NotePart<'_>,
    splits: Option<&BTreeSet<(usize, usize)>>,
    mut cell: impl FnMut(&TableCell, &mut String) -> Result<(), String>,
) -> Result<(), String> {
    let grid = table.grid()?;
    let paint = TablePaint::from_grid(table, Some(&grid));
    let count = table.repeating_rows();
    let (header, body) = table.rows.split_at(count);
    let (rows, start_row) = match part {
        NotePart::Head(Cut {
            block: i,
            at: Offset::Row { index, .. },
            ..
        }) if *i == block => (&body[..*index], 0),
        NotePart::Tail(Cut {
            block: i,
            at: Offset::Row { index, .. },
            ..
        }) if *i == block => (&body[*index..], *index),
        _ => (body, 0),
    };
    let repeated = start_row != 0;
    open_table(table, out, true);
    if !header.is_empty() {
        out.push_str("<thead>");
        let start = out.len();
        table_rows(&paint, header, out, None, |_, c, out| cell(c, out))?;
        // A copy of a header displays the original labels, but does not
        // introduce a second source field in the page-counter pass.
        if repeated && out[start..].contains(pages::FIELD) {
            let copy = out[start..].replace(pages::FIELD, "");
            out.truncate(start);
            out.push_str(&copy);
        }
        out.push_str("</thead>");
    }
    // The cut may be inside a forced split, or directly after the
    // header. In both cases resume the grid without copying owner content.
    let resume = grid.rows.get(count + start_row);
    let overhang = resume
        .into_iter()
        .flatten()
        .filter_map(|slot| match slot {
            table::Slot::Continuation(_, left) => Some(*left as usize),
            _ => None,
        })
        .max()
        .unwrap_or_default();
    for (index, group) in row_groups(rows, overhang) {
        let index = start_row + index;
        // Chrome fragments a multi-page rowspan independently of the rows
        // beside it. Once a merge has proved too tall, use the same physical
        // row boundaries for painting and measurement. Continue the owner's
        // fill and side borders without replaying its content or internal rules.
        let forced = splits.is_some_and(|s| s.contains(&(block, index)));
        let step = if forced { 1 } else { group.len() };
        for (offset, rows) in group.chunks(step).enumerate() {
            let first = index + offset * step;
            note_group_open(out, false);
            table_rows(
                &paint,
                rows,
                out,
                Some(&grid.rows[count + first]),
                |row, c, out| {
                    if let NotePart::Measure(m) = part {
                        m.row(block, first + row, out);
                    }
                    cell(c, out)
                },
            )?;
            out.push_str("</tbody>");
        }
    }
    out.push_str("</table>");
    Ok(())
}

struct NoteLayout<'a> {
    formats: HashMap<uuid::Uuid, &'a ParagraphFormat>,
    metrics: &'a std::collections::BTreeMap<String, FontMetrics>,
    fields: &'a FieldLabels<'a>,
}

impl<'a> NoteLayout<'a> {
    fn new(
        note: &'a DocumentNote,
        metrics: &'a std::collections::BTreeMap<String, FontMetrics>,
        fields: &'a FieldLabels<'a>,
    ) -> Self {
        Self {
            formats: note
                .paragraph_formats
                .iter()
                .map(|f| (f.block_id, f))
                .collect(),
            metrics,
            fields,
        }
    }
    fn blocks(
        &self,
        blocks: &[Block],
        out: &mut String,
        mut part: NotePart<'_>,
        splits: Option<&BTreeSet<(usize, usize)>>,
        escaped_label: Option<&str>,
    ) -> Result<(), String> {
        let fragment = out.len();
        if let Some(label) = escaped_label {
            write!(out, "<sup>{label}</sup>").unwrap();
        }
        let mut headroom = 0_f64;
        for (i, block) in blocks.iter().enumerate() {
            match part {
                NotePart::Head(c) if i > c.block || (i == c.block && c.at.is_start()) => {
                    break;
                }
                NotePart::Tail(c) if i < c.block => continue,
                _ => {}
            }
            let p = match block {
                Block::Paragraph(p) => p,
                Block::Table(table) => {
                    note_grid(table, out, i, &mut part, splits, |cell, out| {
                        self.blocks(&cell.blocks, out, NotePart::Whole, None, None)
                    })?;
                    continue;
                }
                _ => return Err("Unsupported block in note".into()),
            };
            let mut spacing = p.spacing;
            match part {
                NotePart::Head(c) if i == c.block => spacing.after = 0.,
                NotePart::Tail(c) if i == c.block && !c.at.is_start() => spacing.before = 0.,
                _ => {}
            }
            if p.runs.iter().any(|r| r.note.is_some()) {
                return Err("Unsupported nested object in note".into());
            }
            let opening = out.len();
            // The outer box anchors drawings to the column. Signed margins
            // move only the text, including paragraphs in nested note tables.
            let mut bottom = None::<f64>;
            let format = self.formats.get(&p.id).copied();
            let ParagraphIndents {
                start,
                end,
                first,
                dir,
                align,
            } = paragraph_indents(format, p.alignment);
            write!(out, r#"<span style="display:block;margin:{}pt 0 {}pt;line-height:{}"><span data-writer-note-line style="display:block;{dir}margin-inline:{start} {end};text-align:{align};text-indent:{first}">"#,
            spacing.before, spacing.after, spacing.line_height).unwrap();
            let mut pictures = 0;
            for (j, run) in p.runs.iter().enumerate() {
                // Count before applying the fragment cut. Ordinals are local
                // to the original paragraph even in a later continuation.
                let ordinal = pictures;
                pictures += usize::from(run.picture.is_some());
                let mut text = run.text.as_str();
                let mut marker = None;
                match &mut part {
                    NotePart::Head(Cut {
                        block,
                        at: Offset::Text { run, byte },
                        ..
                    }) if i == *block => {
                        if j > *run || (j == *run && *byte == 0) {
                            break;
                        }
                        if j == *run {
                            text = &text[..*byte];
                        }
                    }
                    NotePart::Tail(Cut {
                        block,
                        at: Offset::Text { run, byte },
                        ..
                    }) if i == *block => {
                        if j < *run {
                            continue;
                        }
                        if j == *run {
                            text = &text[*byte..];
                        }
                    }
                    NotePart::Measure(m) => marker = Some((m, i, j)),
                    _ => {}
                }
                if run.field.is_some() {
                    styled_field(run, self.fields, out, None, self.metrics)?;
                } else if let Some(picture) = run.picture.as_deref()
                    && picture.note_on_paper()
                {
                    bottom.get_or_insert(0.);
                    picture_frame(
                        picture,
                        run.link.as_deref(),
                        out,
                        Frame::NotePage(p.id, ordinal),
                    )?;
                } else if let Some(picture) = run.picture.as_deref()
                    && let Some([left, top, _, edge]) = picture.note_bounds()
                {
                    headroom = headroom.max(-top);
                    bottom = Some(bottom.unwrap_or_default().max(edge));
                    // The page's content clip excludes even a partially visible
                    // margin drawing. Measure its paragraph, then paint on paper.
                    picture_frame(
                        picture,
                        run.link.as_deref(),
                        out,
                        if left < 0. { Frame::Paper } else { Frame::Note },
                    )?;
                } else {
                    styled_run(run, text, out, None, self.metrics, marker, None)?;
                }
            }
            // Count only pictures in this fragment. A zero-width float reserves
            // depth in the note without moving the following paragraph's text.
            if let Some(bottom) = bottom {
                out.replace_range(
                    opening..opening + r#"<span style=""#.len(),
                    &format!(
                        r#"<span class="writer-note-anchor" style="--note-bottom:{bottom}px;"#
                    ),
                );
            }
            out.push_str("</span></span>");
        }
        // Reserve space before the number too, so the floating label stays
        // aligned with the text even when the entire image is above the line.
        if headroom > 0. {
            out.insert_str(
                fragment,
                &format!(r#"<span style="display:block;height:{headroom}px"></span>"#),
            );
        }
        Ok(())
    }
}

impl WriterState<'_> {
    fn runs(
        &mut self,
        runs: &[TextRun],
        out: &mut String,
        line: Option<&FontLineBox>,
        part: pagination::Part,
    ) -> Result<(), String> {
        let metrics = &self.professional.font_metrics;
        for (j, run, text) in part.runs(runs) {
            if self.editing && run.is_object() {
                write!(
                    out,
                    r#"<span contenteditable="false" data-writer-object="{j}">"#
                )
                .unwrap();
            }
            if run.field.is_some() {
                if part.measure {
                    write!(out, r#"<span data-writer-run="{j}" data-writer-counter>"#).unwrap();
                }
                styled_field(run, &self.fields, out, line, metrics)?;
                if part.measure || self.editing {
                    out.push_str("</span>");
                }
                continue;
            }
            if let Some(note) = &run.note {
                if let Some(plan) = &mut self.notes {
                    plan.reference(note, metrics, &self.fields, out)?;
                } else {
                    writer_note_html(note, out);
                }
                if self.editing {
                    out.push_str("</span>");
                }
                continue;
            }
            if part.joins_word(runs, j) {
                // A word joiner places the zero-width anchor after the soft break.
                out.push_str("&#8288;");
            }
            if self.notes.as_ref().is_some_and(|n| n.measuring())
                && run
                    .picture
                    .as_ref()
                    .and_then(|p| p.anchor.as_ref())
                    .is_some_and(|a| a.wrap == "wrapNone")
            {
                // An absolute drawing takes no space. Keep its inline position
                // without decoding or painting the cropped bitmap on note probes.
                out.push_str(r#"<span style="position:absolute"></span>"#);
                continue;
            }
            let measure = part.measure;
            if measure {
                let drawing = if run.picture.is_some() {
                    " data-writer-drawing"
                } else {
                    ""
                };
                write!(out, r#"<span data-writer-run="{j}"{drawing}>"#).unwrap();
            }
            if let Some(picture) = &run.picture {
                let mode = match picture.anchor.as_ref() {
                    Some(_) if self.pictures == PictureFlow::Continuous => Frame::Local,
                    Some(a) if self.pictures == PictureFlow::Paper => {
                        if a.wrap == "wrapNone" {
                            Frame::Separate
                        } else {
                            self.wrapped += 1;
                            Frame::Wrapped(self.wrapped)
                        }
                    }
                    Some(a) if a.binding_wrap() => {
                        let parity = self.wrap_pages.next();
                        Frame::Binding {
                            even: parity
                                .copied()
                                .unwrap_or_else(|| self.physical.is_multiple_of(2)),
                            measured: parity.is_some(),
                        }
                    }
                    None if self.notes.as_ref().is_some_and(|n| n.measuring()) => {
                        Frame::InlineBounds
                    }
                    _ => Frame::Normal,
                };
                picture_frame(picture, run.link.as_deref(), out, mode)?;
            } else {
                styled_run(
                    run,
                    text,
                    out,
                    line,
                    metrics,
                    None,
                    self.editing.then_some(j),
                )?;
            }
            if measure || (self.editing && run.picture.is_some()) {
                out.push_str("</span>");
            }
        }
        Ok(())
    }
}

fn styled_run(
    run: &TextRun,
    text: &str,
    out: &mut String,
    line: Option<&FontLineBox>,
    metrics: &std::collections::BTreeMap<String, FontMetrics>,
    marker: Option<(&mut pagination::Markers<'_>, usize, usize)>,
    editable_run: Option<usize>,
) -> Result<(), String> {
    if let Some(picture) = &run.picture {
        return writer_picture_html(picture, run.link.as_deref(), out);
    }
    let family = run
        .font_family
        .as_deref()
        .map(font)
        .map(|family| format!("font-family:{family};"))
        .unwrap_or_default();
    let size = run
        .font_size
        .map(|size| format!("font-size:{}pt;", finite(f64::from(size), 11., 1., 1000.)))
        .unwrap_or_default();
    let decoration = match (run.underline, run.strikethrough) {
        (true, true) => "underline line-through",
        (true, false) => "underline",
        (false, true) => "line-through",
        _ => "none",
    };
    let baseline = if !run.superscript && !run.subscript {
        line.and_then(|line| office_run_offset(run, line, metrics))
            .map(|offset| {
                format!(";vertical-align:top;position:relative;top:{offset}pt;line-height:inherit")
            })
            .unwrap_or_default()
    } else {
        String::new()
    };
    let direction = if run.rtl {
        "direction:rtl;unicode-bidi:isolate;"
    } else {
        ""
    };
    out.push_str("<span");
    if let Some(index) = editable_run {
        write!(
            out,
            r#" class="writer-surface-run" data-writer-run="{index}""#
        )
        .unwrap();
    }
    out.push_str(&format!(" style=\"{direction}{family}{size}color:{};background:{};font-weight:{};font-style:{};text-decoration:{decoration};vertical-align:{}{baseline}\">",color(run.color.as_deref(),"inherit"),color(run.background_color.as_deref(),"transparent"),if run.bold {"bold"} else {"normal"},if run.italic {"italic"} else {"normal"},if run.superscript {"super"} else if run.subscript {"sub"} else {"baseline"}));
    if let Some((markers, i, j)) = marker {
        markers.text(i, j, text, out);
    } else {
        let link = run.link.as_deref().filter(|link| {
            link.starts_with("https://")
                || link.starts_with("http://")
                || link.starts_with("mailto:")
        });
        if let Some(link) = link {
            out.push_str(&format!("<a href=\"{}\">", escape(link)));
        }
        out.push_str(&escape(text));
        if link.is_some() {
            out.push_str("</a>");
        }
    }
    out.push_str("</span>");
    Ok(())
}
