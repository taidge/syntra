//! Physical footnote placement for the isolated PDF renderer. A disposable
//! print reports the real line fragments and wrapped note heights. Only the
//! final pass is returned to the caller.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[path = "writer_body_lines.rs"]
mod body;
pub(super) use body::{Part, packed_pages};
#[path = "writer_parallel.rs"]
mod parallel;
#[path = "writer_note_columns.rs"]
mod tracks;

#[derive(Clone, Copy, Debug, Default)]
pub struct PageProbe {
    pub page: usize,
    pub pages: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Physical boxes and optional run/UTF-8 offsets for oversized paragraphs.
/// A line list is keyed by the paragraph's top probe in this print only.
#[derive(Debug, Default)]
pub struct PageProbes {
    pub positions: Vec<PageProbe>,
    pub line_starts: BTreeMap<usize, Vec<(usize, usize)>>,
    pub line_heights: BTreeMap<usize, Vec<f32>>,
}

impl From<Vec<PageProbe>> for PageProbes {
    fn from(positions: Vec<PageProbe>) -> Self {
        Self {
            positions,
            ..Default::default()
        }
    }
}

pub fn render_pdf_layers(
    content: &Value,
    kind: &str,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Printed, String> {
    if kind != "writer" {
        return print(&document_to_print_html(content, kind)?.html).map(Printed::body);
    }
    let doc = printable_document(content)?;
    pages::finish(&doc, &mut origins, &mut print)
}

#[derive(Default, Clone, Copy)]
pub(super) struct Measurements {
    pub notes: bool,
    pub fields: bool,
    pub wrap: bool,
}

pub(super) fn measurements(doc: &WriterDocument) -> Measurements {
    let has_page_restart = std::iter::once(&doc.professional.first_section)
        .chain(doc.professional.sections.iter().map(|s| &s.layout))
        .any(|layout| {
            layout
                .note_numbering
                .values()
                .any(|r| r.restart == Some(NoteRestart::EachPage))
        });
    let mut needs = Measurements::default();
    WriterDocument::visit_body_runs(&doc.body, &mut |run| {
        needs.fields |= run.field.as_deref().is_some_and(FieldRun::needs_pagination);
        needs.wrap |= run
            .picture
            .as_ref()
            .and_then(|p| p.anchor.as_ref())
            .is_some_and(PictureAnchor::binding_wrap);
        if let Some(note) = &run.note {
            needs.notes |= has_page_restart || note.kind == NoteKind::Footnote;
            WriterDocument::visit_body_runs(&note.blocks, &mut |r| {
                needs.fields |= r.field.as_deref().is_some_and(FieldRun::needs_pagination);
            });
        }
    });
    needs
}

// A break immediately after the last continued footnote can be tried
// again on the next drawing pass. Never cache a height or a split.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct TailBreak {
    block: usize,
    cut: Cut,
}

pub(super) fn measure(
    doc: &WriterDocument,
    hint: &mut Option<TailBreak>,
    plan: &LayoutPlan,
    fields: &pages::BodyPages,
    labels: &[String],
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Notes, String> {
    let flow = PageFlow::new(doc);
    let variable = flow.is_some() && plan.measured_columns;
    let mut notes = Notes {
        variable,
        flow: if variable { None } else { flow },
        language: doc.professional.numbering_language().map(str::to_owned),
        ..Default::default()
    };
    let mut candidate = hint.take();
    // Updating the available height and the width of a restarted number
    // can move the reference. Always check the resulting fragments again.
    // Each additional shared footer can move the following note's last
    // fragment. Bound remeasurement as well as the renderer's time budget.
    for _ in 0..12 {
        notes.reset(true);
        let layout = render_layout(doc, plan, Some(&mut notes), false, fields, labels)?;
        let bytes = print(&layout.html)?;
        drop(layout);
        let positions = origins(&bytes, &notes.prefix, notes.count)?;
        drop(bytes);
        let stable = notes.resolve(positions)?;
        if stable || candidate.is_some() {
            *hint = notes.tail_break(stable, &mut candidate);
        }
        if stable {
            notes.reset(false);
            return Ok(notes);
        }
    }
    Err("Writer note pagination did not stabilize".into())
}

#[derive(Default)]
struct Placement {
    marker: PageProbe,
    height: f32,
    bottom: f32,
    first: bool,
}

struct Entry {
    block: usize,
    section: usize,
    kind: NoteKind,
    restart_page: bool,
    probe: usize,
}

#[derive(Default)]
pub(super) struct Notes {
    variable: bool,
    flow: Option<PageFlow>,
    grid: Option<tracks::Grid>,
    force_column: bool,
    group: usize,
    previous: Vec<Placement>,
    reserved: Vec<f32>,
    available: Vec<f32>,
    prefix: String,
    count: usize,
    section: usize,
    entries: Vec<Entry>,
    continuation_probes: usize,
    block: usize,
    continued: BTreeSet<usize>,
    split_groups: BTreeMap<usize, BTreeSet<(usize, usize)>>,
    // Source group ordinals are stable when a previous group fragments.
    split_candidates: Vec<usize>,
    source_group: usize,
    parallel: Vec<std::ops::Range<usize>>,
    continuation: String,
    tail: String,
    settings: NoteSettings,
    labels: NoteLabels,
    language: Option<String>,
    measurements: String,
    header_anchors: Option<String>,
    header_probes: Vec<usize>,
    endnotes: String,
    endnote_probes: Vec<usize>,
    endnote_break: Option<usize>,
    page_bottom: f32,
}

// Four CSS pixels survive PDF rounding. Even a borderless wrapper with
// zero padding and no repeating rows needs a measurable link rectangle.
const HEADER_PROBE_PAD: f32 = 3.;

impl Notes {
    fn tail_break(&mut self, stable: bool, candidate: &mut Option<TailBreak>) -> Option<TailBreak> {
        let block = *self.continued.last()?;
        let flow = self.flow.as_mut()?;
        if flow.lines.active()
            || !flow.expanded_groups.is_empty()
            || flow
                .rows
                .iter()
                .any(|row| row.columns > 1 || !row.cells.is_empty())
        {
            return None;
        }
        let tail = TailBreak {
            block,
            cut: (*flow.cuts.get(&block)?)?,
        };
        if stable {
            return flow.breaks.contains(&(block + 1)).then_some(tail);
        }
        // Try it once, after remeasuring the cut. plan() rebuilds breaks
        // from scratch and requests another pass if the new tail fits.
        if candidate.take() == Some(tail) {
            flow.breaks.insert(block + 1);
        }
        None
    }

    pub(super) fn measure_sheet(&self) -> bool {
        self.variable && self.flow.is_none()
    }

    pub(super) fn measuring(&self) -> bool {
        !self.prefix.is_empty()
    }

    fn reset(&mut self, measure: bool) {
        if let Some(flow) = &mut self.flow {
            flow.rows.clear();
            flow.lines.reset();
        }
        *self = Self {
            variable: self.variable,
            endnote_break: self.endnote_break,
            flow: self.flow.take(),
            language: self.language.take(),
            continued: std::mem::take(&mut self.continued),
            split_groups: std::mem::take(&mut self.split_groups),
            previous: std::mem::take(&mut self.previous),
            reserved: std::mem::take(&mut self.reserved),
            prefix: if measure {
                format!("https://writer.invalid/{}/", uuid::Uuid::new_v4())
            } else {
                String::new()
            },
            ..Default::default()
        };
    }

    pub(super) fn begin(
        &mut self,
        section: &SectionLayout,
        page: &PageSettings,
        css: &mut String,
        group: usize,
    ) -> Result<(), String> {
        if self.section == 0 {
            // Chromium applies a row's keep rule to its whole vertical merge.
            // Once the intact group has already fragmented, keep only the
            // individual unmerged cells together.
            css.push_str(r#".writer-tall>tr{position:relative;break-inside:auto!important}.writer-tall>tr[style]>td[rowspan="1"]{break-inside:avoid}"#);
            // Continued cells in adjacent bodies share a border only
            // with other columns. A new table starts a new page edge.
            css.push_str(
                r#":is(tbody+tbody,tbody.writer-covered)>tr:first-child>td[aria-hidden][rowspan]{border-top-style:hidden}"#,
            );
            // Moving the marker relative to its baseline keeps the inherited
            // exact line height intact. vertical-align:super enlarges the line.
            // Raise only the ink. Moving the link can leave a second, clipped
            // annotation on the preceding page. Moving the reference box can
            // put its absolute probe and footnote on the preceding page
            // when the reference is on the first line after a page break.
            css.push_str(r#"[data-note-break]{break-before:page;margin-top:0!important}.writer-ref>a:first-child{display:inline-block}.writer-ref>a:first-child>span{position:relative;inset-block-start:-.25em}.writer-ref{position:relative;line-height:1;vertical-align:baseline;display:inline-block;white-space:nowrap;text-indent:0}.writer-foot{display:flow-root;writing-mode:horizontal-tb;text-orientation:mixed;width:calc(var(--writer-page-width) - var(--writer-margin-left) - var(--writer-margin-right) - 2pt);position:relative;box-sizing:border-box;font:11pt Arial,'Office CJK','Microsoft YaHei','Noto Sans CJK SC',sans-serif;color:#111827;text-align:left;white-space:pre-wrap;overflow-wrap:anywhere;text-indent:0;padding:2pt 0}.writer-foot>sup{float:left;margin-right:.3em}"#);
            self.start_page();
        }
        if self.flow.is_some() {
            // nextColumn changes numbering without ending the grid. It
            // may consume the next track or the first track of a new page.
            self.force_column = self.group == group;
            if !self.force_column {
                self.grid = tracks::Grid::new(section, self.variable)?;
                self.group = group;
            }
        }
        self.settings = section.note_numbering.clone();
        if self.reserved.len() == self.section {
            self.reserved.push(0.);
        }
        self.available.push(printable_height(page));
        self.page_bottom = printable_height(page) + page.body_margins_mm()[0] * 72. / 25.4;
        let height = self.reserved[self.section];
        self.section += 1;
        if height > 0. {
            if height + 12. > printable_height(page) {
                return Err("Footnotes leave too little room for the referencing line".into());
            }
            write!(css,"main>.writer-section:nth-of-type({}){{box-decoration-break:clone;padding-bottom:{height}pt}}",group).unwrap();
        }
        Ok(())
    }

    fn probe(&mut self, out: &mut String, style: &str) {
        write!(
            out,
            r#"<a href="{}{}" style="position:absolute;left:0;top:0;{style}"></a>"#,
            self.prefix, self.count
        )
        .unwrap();
        self.count += 1;
    }

    // Track the source group even after splitting it. Earlier groups may
    // change the number of measured blocks on subsequent passes.
    fn split_group(&mut self) -> bool {
        let Some(flow) = &self.flow else {
            return false;
        };
        let ordinal = self.split_candidates.len();
        self.split_candidates.push(self.block);
        flow.expanded_groups.contains(&ordinal)
    }

    // Keep the original rowspan on each page. Only start a new tbody
    // at a planned page break or where a long note interrupts the table.
    pub(super) fn group_fragments<'a>(
        &mut self,
        index: usize,
        group: &'a [TableRow],
        parts: &mut Vec<(usize, &'a [TableRow], bool)>,
    ) {
        self.source_group += 1;
        // Use the actual block reached after the previous group. Its bands
        // can change count when measured or interrupted by a long note.
        let split = group[1..].iter().any(|r| !r.cells.is_empty()) && self.split_group();
        let mut first = 0;
        if split {
            let flow = self.flow.as_ref().unwrap();
            let mut block = self.block;
            for (i, row) in group.iter().enumerate().skip(1) {
                if row.cells.is_empty() {
                    continue;
                }
                block += 1;
                if self.continued.contains(&(block - 1))
                    || flow.breaks.contains(&block)
                    || flow.turns.contains(&block)
                {
                    parts.push((index + first, &group[first..i], true));
                    first = i;
                }
            }
        }
        parts.push((index + first, &group[first..], split));
    }

    pub(super) fn start_page(&mut self) {
        if let Some(flow) = &mut self.flow {
            flow.start_page = true;
        }
    }

    pub(super) fn break_here(&self) -> bool {
        self.flow.as_ref().is_some_and(|flow| {
            flow.rows.len() == self.block
                && (flow.breaks.contains(&self.block) || flow.turns.contains(&self.block))
        })
    }

    pub(super) fn continues(&self) -> bool {
        self.continued.contains(&self.block)
    }

    // Chrome repeats the entire thead. Only the visible reference and its
    // link may repeat. Keep probes and destinations in the first body group.
    pub(super) fn begin_header(&mut self) -> bool {
        if self.header_anchors.is_some() {
            return false; // already inside another repeating header
        }
        self.header_anchors = Some(String::new());
        true
    }

    pub(super) fn release_header(&mut self, anchors: &mut String, position: &str) {
        if let Some(deferred) = self.header_anchors.take().filter(|s| !s.is_empty()) {
            write!(anchors, r#"<span style="position:{position};display:block;left:0;top:0;width:1pt;height:0">{deferred}</span>"#).unwrap();
        }
    }

    pub(super) fn end_header(
        &mut self,
        opening: &str,
        closing: &str,
        anchors: &mut String,
    ) -> Option<usize> {
        self.release_header(anchors, "absolute");
        let probe = self.measure_header(opening, closing)?;
        self.flow.as_mut()?.rows[self.block].header = Some(probe);
        Some(probe)
    }

    fn measure_header(&mut self, opening: &str, closing: &str) -> Option<usize> {
        if self.flow.is_none() || self.prefix.is_empty() {
            return None;
        }
        let probe = self.count;
        self.header_probes.push(probe);
        let mut html = format!(
            r#"<div style="position:relative;break-inside:avoid;overflow:hidden;padding-bottom:{HEADER_PROBE_PAD}pt;max-height:{}pt">"#,
            self.available[self.section - 1]
        );
        self.probe(&mut html, "width:1pt;height:100%");
        self.measurements.push_str(&html);
        self.measurements.push_str("<table");
        self.measurements.push_str(opening);
        self.measurements.push_str(closing);
        self.measurements.push_str("</div>");
        Some(probe)
    }

    pub(super) fn row(&mut self, header: Option<usize>, out: &mut String, spacing: Spacing) {
        let Some(flow) = &mut self.flow else {
            return;
        };

        // Kept paragraphs and the first following paragraph or row
        // group have one break position and one set of note destinations.
        if let Some(row) = flow.rows.get_mut(self.block) {
            row.leading.push((row.probe, row.spacing));
            row.header = header;
            row.probe = self.count;
            row.spacing = spacing;
        } else {
            flow.rows.push(Row {
                start_page: std::mem::take(&mut flow.start_page),
                columns: self.grid.as_ref().map_or(1, |g| g.count),
                measured: self.variable && self.grid.is_some(),
                group: self.group,
                force_column: std::mem::take(&mut self.force_column),
                height: self.available[self.section - 1],
                header,
                probe: self.count,
                first_note: self.entries.len(),
                spacing,
                ..Default::default()
            });
        }
        if let Some(probe) = flow.lines.shared_probe(self.block) {
            flow.rows[self.block].probe = probe;
        } else {
            self.probe_pair(out);
        }
    }

    fn probe_pair(&mut self, out: &mut String) -> usize {
        let start = self.count;
        if !self.prefix.is_empty() {
            self.probe(out, "width:1pt;height:1pt");
            // A one-point rectangle may straddle two sheets. Its last
            // fragment determines the actual bottom of the group.
            write!(out, r#"<a href="{}end/{}" style="position:absolute;left:0;bottom:0;width:1pt;height:1pt"></a>"#, self.prefix, self.count).unwrap();
            self.count += 1;
        }
        start
    }

    pub(super) fn covered_rows(
        &mut self,
        body: BodyRows<'_>,
        grid: Option<&table::Grid<'_>>,
        paint: &TablePaint,
        out: &mut String,
    ) -> Result<(), String> {
        if let Some(probe) = body.prefix(self, grid, paint, out)? {
            self.flow.as_mut().unwrap().rows[self.block]
                .extra_heights
                .push(probe);
        }
        Ok(())
    }

    pub(super) fn cell_end(&mut self, out: &mut String) {
        if !self.prefix.is_empty()
            && let Some(flow) = &mut self.flow
        {
            flow.rows[self.block].extra_heights.push(self.count);
            self.probe(out, "width:1pt;height:100%");
        }
    }

    pub(super) fn reference(
        &mut self,
        note: &DocumentNote,
        metrics: &BTreeMap<String, FontMetrics>,
        fields: &FieldLabels,
        out: &mut String,
    ) -> Result<(), String> {
        let i = self.entries.len();
        self.entries.push(Entry {
            block: self.block,
            section: self.section - 1,
            kind: note.kind,
            restart_page: self.settings.get(&note.kind).and_then(|s| s.restart)
                == Some(NoteRestart::EachPage),
            probe: self.count,
        });
        let page = self.previous.get(i).map_or(0, |p| p.marker.page);
        let label = escape(&self.labels.next(
            note.kind,
            self.section - 1,
            page,
            &self.settings,
            note.language.as_deref().or(self.language.as_deref()),
        ));
        let id = format!("{}-{}", note_class(note.kind), note.id);
        out.push_str(r#"<sup class="writer-ref""#);
        if self.variable && note.kind == NoteKind::Footnote {
            let height = if self.continues() {
                out.push_str(" data-writer-note-head");
                NOTE_START - 6.
            } else {
                self.previous.get(i).map_or(0., |p| p.height)
            };
            if height > 0. {
                write!(out, r#" data-writer-note-height="{height}""#).unwrap();
            }
        }
        write!(out, r##"><a href="#{id}"><span>{label}</span></a>"##).unwrap();
        let mut header = self.header_anchors.take();
        let anchor = header.as_mut().unwrap_or(&mut *out);
        if !self.prefix.is_empty() {
            self.probe(anchor, "width:1pt;height:1pt");
        }
        let layout = NoteLayout::new(note, metrics, fields);
        if note.kind == NoteKind::Endnote {
            let mut probes = String::new();
            let marker = self.probe_pair(&mut probes);
            let index = self.endnote_probes.len();
            self.endnote_probes.push(marker);
            let new_page =
                if self.prefix.is_empty() && index > 0 && self.endnote_break == Some(index) {
                    " data-note-break"
                } else {
                    ""
                };
            write!(self.endnotes, r#"<li id="{id}"{new_page}>{probes}"#).unwrap();
            layout.blocks(
                &note.blocks,
                &mut self.endnotes,
                NotePart::Whole,
                None,
                Some(&label),
            )?;
            self.endnotes.push_str("</li>");
        } else {
            let mut body = String::new();
            let continued = self.continued.contains(&self.block);
            let cut = self
                .flow
                .as_ref()
                .and_then(|f| f.cuts.get(&self.block))
                .copied()
                .flatten();
            if continued {
                // The measured head originally crossed a page edge. Adding
                // bottom padding at the artificial cut can spill its final
                // line onto a page of its own.
                let style = if cut.is_some_and(|c| c.entry == i) {
                    r#" style="padding-bottom:0""#
                } else {
                    ""
                };
                write!(body, r#"<span class="writer-foot" id="{id}"{style}>"#).unwrap();
            } else if self.prefix.is_empty() {
                let placement = &self.previous[i];
                let marker = placement.marker;
                // The probe rectangle is rounded to device pixels. Keep a point
                // inside each edge so Chrome also retains named destinations
                // in the leftmost column, including links from table cells.
                let top = marker.y + placement.bottom + 1.;
                let line = if placement.first {
                    "box-shadow:0 -1px #9ca3af;"
                } else {
                    ""
                };
                write!(body,r#"<span class="writer-foot" id="{id}" style="{line}position:absolute;left:0;top:0;transform:translate(calc(var(--writer-margin-left) + 1pt - {}pt),calc(var(--writer-page-height) - var(--writer-margin-bottom) - {top}pt - 100%))">"#,marker.x).unwrap();
            } else {
                // An unrestricted 100% link fragments into multiple PDF
                // annotations. Only the height up to one printable page is
                // needed to choose between absolute placement and flow.
                // Measure an atomic box. A block containing an anchored
                // picture can fragment before the cap and underreport its height.
                let cap = self.available[self.section - 1] - 6.;
                write!(body,r#"<span class="writer-foot" style="display:inline-block;vertical-align:top;max-height:{cap}pt;overflow:hidden">"#).unwrap();
                self.probe(&mut body, "width:1pt;height:100%");
            }
            let flow = self.flow.as_mut().filter(|_| continued);
            // The first glyph is the marker for the whole paragraph,
            // including any preceding drawings without a glyph of their own.
            let cut = cut.map(|mut c| {
                if c.entry == i
                    && let Offset::Text { run, byte: 0 } = c.at
                    && run > 0
                    && let Block::Paragraph(p) = &note.blocks[c.block]
                    && p.runs[..run].iter().all(|r| r.picture.is_some())
                {
                    c.at = Offset::Text { run: 0, byte: 0 };
                }
                c
            });
            let in_tail = cut
                .is_some_and(|c| i > c.entry || (i == c.entry && c.block == 0 && c.at.is_start()));
            let splits = self.split_groups.get(&i);
            if let Some(cut) = cut.filter(|c| c.entry == i && !in_tail) {
                layout.blocks(
                    &note.blocks,
                    &mut body,
                    NotePart::Head(cut),
                    splits,
                    Some(&label),
                )?;
                layout.blocks(
                    &note.blocks,
                    &mut self.tail,
                    NotePart::Tail(cut),
                    splits,
                    None,
                )?;
            } else {
                let markers = flow
                    .filter(|flow| !self.prefix.is_empty() && !flow.cuts.contains_key(&self.block))
                    .map(|flow| {
                        Markers::new(
                            i,
                            note,
                            &self.prefix,
                            &mut self.count,
                            &mut self.continuation_probes,
                            flow.rows.last_mut().unwrap(),
                            splits,
                        )
                    });
                layout.blocks(
                    &note.blocks,
                    &mut body,
                    markers.map_or(NotePart::Whole, NotePart::Measure),
                    splits,
                    Some(&label),
                )?;
            }
            body.push_str("</span>");
            if in_tail {
                self.tail.push_str(&body);
            } else if continued {
                self.continuation.push_str(&body);
            } else if self.prefix.is_empty() {
                anchor.push_str(&body)
            } else {
                self.measurements.push_str(&body)
            }
        }
        self.header_anchors = header;
        out.push_str("</sup>");
        Ok(())
    }

    // An oversized note cannot fit in the page footer. Let the browser
    // fragment the original runs and reserve the measured tail at the bottom.
    pub(super) fn end_block(&mut self, body: &mut String, keep_next: bool) {
        if keep_next && self.flow.is_some() {
            return;
        }
        // A shared tail waits for the next long note, including across
        // intervening body paragraphs. Both then fragment in reading order.
        if self.continued.contains(&self.block) {
            self.close_grid(body);
            body.push_str(r#"<div style="break-before:avoid;break-after:page;border-top:1px solid #9ca3af;margin-top:5pt;orphans:1;widows:1">"#);
            body.push_str(&self.continuation);
            body.push_str("</div>");
            self.continuation.clear();
        }
        if !self.tail.is_empty() {
            let flow = self.flow.as_mut().unwrap();
            let joined = flow.joined.contains(&self.block);
            let height = self.available[self.section - 1];
            if !self.prefix.is_empty() {
                flow.rows.last_mut().unwrap().tail_probe = Some(self.count);
            }
            // Always anchor the new page, even when no paragraph fits.
            body.push_str(r#"<div style="height:1pt;position:relative">"#);
            let mut footer = String::new();
            if joined {
                footer.push_str(r#"<div class="writer-foot">"#);
            } else if self.prefix.is_empty() {
                let offset = flow.bottom.get(&self.block).copied().unwrap_or_default() + 2.;
                write!(footer,r#"<div class="writer-foot" style="position:absolute;left:1pt;bottom:calc({offset}pt - {height}pt);box-shadow:0 -1px #9ca3af">"#).unwrap();
            } else {
                write!(footer,r#"<div class="writer-foot" style="position:absolute;top:0;max-height:{}pt;overflow:hidden">"#,height - 2.).unwrap();
            }
            if !self.prefix.is_empty() {
                self.probe(&mut footer, "width:1pt;height:100%");
            }
            footer.push_str(&self.tail);
            footer.push_str("</div>");
            if joined {
                self.continuation = footer;
            } else {
                body.push_str(&footer);
            }
            body.push_str("</div>");
            self.tail.clear();
        }
        self.block += 1;
    }

    // Collect height probes until the paper changes or a section forces
    // a new page. Inserting the measuring pages at a continuous boundary
    // would separate references that still share one physical footer.
    pub(super) fn end_sheet(&mut self, body: &mut String) {
        self.start_page();
        if !self.measurements.is_empty() {
            body.push_str(r#"<div style="break-before:page">"#);
            body.push_str(&self.measurements);
            body.push_str("</div>");
            self.measurements.clear();
        }
    }
    pub(super) fn finish(&mut self, body: &mut String) {
        if !self.endnotes.is_empty() {
            body.push_str(if self.prefix.is_empty() && self.endnote_break == Some(0) {
                r#"<ol class="writer-notes" data-note-break>"#
            } else {
                r#"<ol class="writer-notes">"#
            });
            body.push_str(&self.endnotes);
            body.push_str("</ol>");
        }
        self.end_sheet(body);
    }

    fn resolve(
        &mut self,
        PageProbes {
            mut positions,
            mut line_starts,
            line_heights,
        }: PageProbes,
    ) -> Result<bool, String> {
        if positions.len() != self.count {
            return Err("Incomplete PDF note measurements".into());
        }
        for &id in &self.header_probes {
            let height = &mut positions[id].height;
            *height = (*height - HEADER_PROBE_PAD).max(0.);
        }
        let mut heights = vec![0.; self.entries.len()];
        let mut next: Vec<Placement> = Vec::with_capacity(self.entries.len());
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut overflow = BTreeSet::new();
        let mut block_height = 0.;
        let mut last = None;
        for (i, entry) in self.entries.iter().enumerate() {
            let marker = positions[entry.probe];
            next.push(Placement {
                marker,
                ..Default::default()
            });
            if entry.kind != NoteKind::Footnote || self.continued.contains(&entry.block) {
                continue;
            }
            let height = positions[entry.probe + 1].height;
            // The measurement box is capped below the printable height.
            // Anything larger cannot be a valid browser probe.
            if !height.is_finite() || height <= 0. || height > self.available[entry.section] {
                return Err("Invalid footnote height".into());
            }
            heights[i] = height.ceil() + 1.;
            next[i].height = heights[i];
            let key = (entry.block, marker.page);
            if last.replace(key) != Some(key) {
                block_height = 0.;
            }
            block_height += heights[i];
            // Notes sharing a source block cannot be moved independently.
            // Leave space for the separator and at least one line of text.
            if block_height + 18. > self.available[entry.section] {
                overflow.insert(entry.block);
            }
            groups.entry(marker.page).or_default().push(i);
        }
        // Splitting a kept row or merge changes block numbers throughout the
        // document. Discard all block-based decisions before placing notes.
        if let Some(flow) = &mut self.flow {
            flow.lines.measure_heights(&mut flow.rows, line_heights)?;
            let mut expanded =
                flow.expand_cells(&positions, &heights, &overflow, &mut line_starts)?;
            if !expanded {
                let Some(changed) = flow.measure_cells(&self.parallel, &positions) else {
                    // An inner group taller than one sheet needs native fragmentation.
                    self.variable = false;
                    self.flow = None;
                    self.continued.clear();
                    self.previous.clear();
                    return Ok(false);
                };
                expanded = changed;
            }
            expanded |= flow
                .lines
                .expand(&flow.rows, &positions, &mut line_starts)?;
            for (ordinal, &block) in self.split_candidates.iter().enumerate() {
                if flow.expanded_groups.contains(&ordinal) {
                    continue;
                }
                let row = &flow.rows[block];
                let start = positions[row.probe];
                let end = positions[row.probe + 1];
                let header = row.header.map_or(0., |p| positions[p].height);
                let footer = if self.continued.contains(&block) || overflow.contains(&block) {
                    NOTE_START
                } else {
                    footer_space(flow.note_heights(block, &heights))
                };
                if start.page != end.page
                    || end.y + end.height - start.y + header + footer > row.height
                {
                    flow.expanded_groups.insert(ordinal);
                    // A newly split kept row adds a schedule between the
                    // existing parallel rows. Rebuild them in source order.
                    flow.bands.clear();
                    expanded = true;
                }
            }
            if expanded {
                *flow = PageFlow {
                    lines: std::mem::take(&mut flow.lines),
                    expanded_groups: std::mem::take(&mut flow.expanded_groups),
                    cell_cuts: std::mem::take(&mut flow.cell_cuts),
                    bands: std::mem::take(&mut flow.bands),
                    ..Default::default()
                };
                self.continued.clear();
                self.previous.clear();
                return Ok(false);
            }
        }
        // Do not commit the tail cut from a pass that moved an overheight
        // group to a fresh page. Its new starting position can change the cut.
        let mut reflow = false;
        if let Some(flow) = &self.flow {
            for &(probe, cut) in flow.rows.iter().flat_map(|row| &row.marks) {
                if let Offset::Row {
                    index,
                    merged: true,
                } = cut.at
                    && positions[probe].page != positions[probe + 1].page
                {
                    reflow |= self
                        .split_groups
                        .entry(cut.entry)
                        .or_default()
                        .insert((cut.block, index));
                }
            }
        }
        if reflow {
            return Ok(false);
        }
        if self.measure_sheet() && !overflow.is_empty() {
            // Split the note into a head and a tail outside the column grid.
            // The body still needs its paragraph boundaries at every width.
            self.flow = Some(PageFlow::default());
            self.previous.clear();
            return Ok(false);
        }
        if !overflow.is_empty() {
            self.continued.extend(overflow);
            self.previous = next;
            return Ok(false);
        }
        let check_heights = self.variable || self.flow.as_ref().is_some_and(|f| f.lines.packed);
        let mut stable = if check_heights {
            self.previous.len() == next.len()
                && self
                    .previous
                    .iter()
                    .zip(&next)
                    .all(|(a, b)| a.marker.page == b.marker.page && a.height == b.height)
        } else {
            // Absolute footers use the new markers directly. In NoteLabels
            // only a change in page sharing with the prior note of the
            // same kind can change the emitted numbers.
            let mut last = BTreeMap::new();
            self.entries
                .iter()
                .zip(&next)
                .enumerate()
                .all(|(i, (entry, placement))| {
                    let before = self.previous.get(i).map_or(0, |p| p.marker.page);
                    let after = placement.marker.page;
                    last.insert(entry.kind, (before, after))
                        .is_none_or(|(a, b)| !entry.restart_page || (before == a) == (after == b))
                })
        };
        if let Some(flow) = &mut self.flow {
            if flow.lines.packed {
                // Each row is now a whole sheet. Both edges and every
                // reference must still land on the predicted physical page.
                stable &= self.continued.is_empty()
                    && flow.rows.iter().enumerate().all(|(i, row)| {
                        let top = positions[row.probe];
                        let end = positions[row.probe + 1];
                        let available = row.height - footer_space(flow.note_heights(i, &heights));
                        top.page == i
                            && end.page == i
                            && end.y + end.height - top.y <= available + 1.
                    });
            } else if !flow.plan(&positions, &heights, &self.continued, &self.entries) {
                self.variable = false;
                self.flow = None;
                // Without keep-next groups the source block numbers change.
                self.continued.clear();
                return Ok(false);
            } else if flow.changed {
                stable = false;
            }
        }
        let mut tails = BTreeMap::new();
        if let Some(flow) = &mut self.flow {
            flow.bottom.clear();
            for (i, row) in flow.rows.iter().enumerate() {
                if let Some(probe) = row.tail_probe {
                    tails.insert(positions[probe].page, i);
                }
            }
        }
        for (page, group) in &groups {
            let mut stacked = 0.;
            let section = self.entries[group[0]].section;
            for &i in group.iter().rev() {
                next[i].bottom = stacked;
                next[i].first = i == group[0] && !tails.contains_key(page);
                stacked += heights[i];
            }
            if let (Some(flow), Some(&block)) = (&mut self.flow, tails.get(page)) {
                flow.bottom.insert(block, stacked);
            }
            if self.flow.is_none() && !self.variable && self.reserved[section] < stacked + 6. {
                // A dense first page can have more notes than will fit.
                // Let Chrome reflow its references before rejecting it.
                let room = self.available[section];
                let limit = if self.reserved[section] < room / 2. {
                    room / 2.
                } else {
                    room
                };
                self.reserved[section] = (stacked + 6.).min(limit);
                stable = false;
            }
        }
        // Endnotes follow the last body row. Keep them out of that
        // sheet's actual footer without reserving it on later sheets.
        self.endnote_break = self.flow.as_ref().and_then(|flow| {
            self.endnote_probes.iter().position(|&probe| {
                let page = positions[probe].page;
                let short = groups
                    .get(&page)
                    .into_iter()
                    .flatten()
                    .map(|&i| heights[i])
                    .sum::<f32>();
                let tail = tails
                    .get(&page)
                    .and_then(|&i| flow.rows[i].tail_probe)
                    .map_or(0., |p| positions[p].height + 2.);
                let end = positions[probe + 1];
                short + tail > 0.
                    && (end.page != page
                        || end.y + end.height + short + tail + 6. > self.page_bottom)
            })
        });
        self.previous = next;
        Ok(stable)
    }
}

// Leave room for the footnote separator and the first line of a long note.
const NOTE_START: f32 = 24.;

fn footer_space(heights: &[f32]) -> f32 {
    let height = heights.iter().sum::<f32>();
    if height > 0. { height + 6. } else { 0. }
}

// Fit paragraphs or complete row groups and their own notes together.
// Chrome still handles shaping, wrapping and physical page assignment.
#[derive(Default)]
struct PageFlow {
    lines: body::Lines,
    expanded_groups: BTreeSet<usize>,
    cell_cuts: BTreeMap<parallel::CellKey, Vec<body::Point>>,
    bands: Vec<parallel::Bands>,
    start_page: bool,
    rows: Vec<Row>,
    breaks: BTreeSet<usize>,
    turns: BTreeSet<usize>,
    insets: BTreeMap<usize, (f32, f32)>,
    changed: bool,
    cuts: BTreeMap<usize, Option<Cut>>,
    // Source blocks whose final fragment precedes the next long note.
    joined: BTreeSet<usize>,
    bottom: BTreeMap<usize, f32>,
}

#[derive(Default)]
struct Row {
    line_height: Option<f32>,
    start_page: bool,
    columns: usize,
    measured: bool,
    grid_end: Option<(usize, f32)>,
    group: usize,
    force_column: bool,
    height: f32,
    leading: Vec<(usize, Spacing)>,
    extra_heights: Vec<usize>,
    cells: Vec<parallel::Cell>,
    inner_header: Option<(usize, usize)>,
    minimum: f32,
    header: Option<usize>,
    probe: usize,
    first_note: usize,
    spacing: Spacing,
    marks: Vec<(usize, Cut)>,
    paragraph_count: usize,
    tail_probe: Option<usize>,
}

impl Row {
    fn frame_height(&self, probes: &[PageProbe]) -> f32 {
        let outer = self.header.map_or(0., |p| probes[p].height);
        let Some((shell, first_head)) = self.inner_header else {
            return outer;
        };
        // Subtract the tallest embedded header from the frame. Each
        // active column pays for its own header exactly once per page.
        let tallest = probes[first_head..shell]
            .iter()
            .map(|p| p.height)
            .fold(0f32, f32::max);
        (probes[shell].height - tallest).max(outer)
    }

    // Uniform lines can be packed in reading order in one pass. Otherwise
    // let the browser find the break after moving the previous tail.
    fn regular_tail(
        &self,
        probes: &[PageProbe],
        height: f32,
        occupied: Option<f32>,
    ) -> Option<(Cut, f32)> {
        // Marks for one note are collected in reverse model order. Keep
        // the first source position on each painted line. A capped probe
        // set, unmarked paragraph or complex run needs native fragmentation.
        let mut lines = Vec::new();
        let mut paragraphs = 0;
        let mut last = None;
        for &(id, cut) in self.marks.iter().rev() {
            let point = probes[id];
            let Offset::Text { run: 0, byte } = cut.at else {
                return None;
            };
            if byte == 0 {
                paragraphs += 1;
            }
            if last.replace((point.page, point.y)) != Some((point.page, point.y)) {
                lines.push((point, cut));
            }
        }
        if paragraphs != self.paragraph_count || lines.len() < 4 {
            return None;
        }
        let mut steps = lines.windows(2).filter_map(|pair| {
            let (a, b) = (pair[0].0, pair[1].0);
            (a.page == b.page).then_some(b.y - a.y)
        });
        let (sum, count) = steps
            .clone()
            .fold((0., 0), |(sum, n), step| (sum + step, n + 1));
        if count < 2 {
            return None;
        }
        let pitch = sum / count as f32;
        // Each glyph origin is rounded to a device pixel.
        if pitch <= 1. || steps.any(|s| (s - pitch).abs() > 0.8) {
            return None;
        }
        // The separator takes six points and the note has two points of
        // padding on each side. Full intermediate pages have no separator.
        let tail = if let Some(occupied) = occupied {
            let head = ((height - occupied - 8.) / pitch).floor() as usize;
            let full = (height / pitch).floor() as usize;
            if head == 0 || head >= lines.len() || full == 0 {
                return None;
            }
            (lines.len() - head - 1) % full + 1
        } else {
            let page = lines.last()?.0.page;
            lines
                .iter()
                .rev()
                .take_while(|(p, _)| p.page == page)
                .count()
        };
        (tail < lines.len()).then(|| (lines[lines.len() - tail].1, tail as f32 * pitch + 4.))
    }
}

// Wrapping pictures are measured in the containing row. Absolute
// drawings are positioned after pagination and need no extra row height.
fn measurable(block: &Block, without_notes: bool, depth: usize) -> bool {
    let runs = match block {
        Block::Paragraph(p) => &p.runs,
        Block::Heading(h) => &h.runs,
        Block::Table(t) if depth > 0 && depth < 32 => {
            return t
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .flat_map(|c| &c.blocks)
                .all(|b| measurable(b, without_notes, depth + 1));
        }
        _ => return false,
    };
    !without_notes || runs.iter().all(|run| run.note.is_none())
}

// A cell enclosing another table is a frame around its rows, not one
// indivisible row. Keep the original grids and cell formatting at every
// depth, and account for the terminal paragraph only in the last fragment.
pub(super) struct TableFlow<'a> {
    pub frames: Vec<&'a Table>,
    pub grid: &'a Table,
    pub body: BodyRows<'a>,
}

// A header may own every slot in the first few non-repeating rows.
// They have height, but no cell to hold a destination or a pair of probes.
// Keep them with the first data group, outside the repeated header.
#[derive(Clone, Copy)]
pub(super) struct BodyRows<'a> {
    pub header: usize,
    pub covered: &'a [TableRow],
    pub rows: &'a [TableRow],
    pub overhang: usize,
}

impl<'a> BodyRows<'a> {
    fn new(table: &'a Table) -> Option<Self> {
        let (header, cross) = table.header_span();
        let body = &table.rows[header..];
        let first = body.iter().position(|row| !row.cells.is_empty())?;
        let (covered, rows) = body.split_at(first);
        let overhang = cross.checked_sub(first)?;
        if row_groups(rows, overhang).any(|(_, group)| group[0].cells.is_empty()) {
            return None;
        }
        Some(Self {
            header,
            covered,
            rows,
            overhang,
        })
    }

    pub fn needs_grid(self) -> bool {
        !self.covered.is_empty() || self.overhang > 0
    }

    pub fn first(self) -> usize {
        self.header + self.covered.len()
    }

    pub fn prefix(
        self,
        notes: &mut Notes,
        grid: Option<&table::Grid<'_>>,
        paint: &TablePaint,
        out: &mut String,
    ) -> Result<Option<usize>, String> {
        if self.covered.is_empty() {
            return Ok(None);
        }
        let slots = &grid.unwrap().rows[self.header];
        let mut mark = String::new();
        let probe = if notes.flow.is_some() && !notes.prefix.is_empty() {
            let probe = notes.count;
            notes.probe(&mut mark, "width:1pt;height:100%;min-height:1pt");
            Some(probe)
        } else {
            None
        };
        out.push_str(r#"<tbody class="writer-covered" style="position:relative;break-inside:avoid;break-after:avoid">"#);
        render_rows(
            paint,
            self.covered,
            out,
            Some(slots),
            RowFragment::Covered(&mark),
            |_, _, _| -> Result<(), String> { unreachable!() },
        )?;
        out.push_str("</tbody>");
        Ok(probe)
    }
}

fn single_row(table: &Table) -> Option<&TableRow> {
    let (headers, overhang) = table.header_span();
    let [row] = &table.rows[headers..] else {
        return None;
    };
    (overhang == 0
        && row.height.is_none()
        && row
            .cells
            .iter()
            .all(|cell| cell.layout.as_ref().is_none_or(|l| l.text_flow.is_none())))
    .then_some(row)
}

fn enclosed_table(table: &Table) -> Option<&Table> {
    let [cell] = &single_row(table)?.cells[..] else {
        return None;
    };
    let [Block::Table(grid), tail @ ..] = &cell.blocks[..] else {
        return None;
    };
    if !tail
        .iter()
        .all(|b| matches!(b, Block::Paragraph(_)) && measurable(b, true, 0))
    {
        return None;
    }
    Some(grid)
}

// Covered rows carry no text or anchor for a measurement. Keep them with
// the preceding owner even when the merge must cross a page.
fn owner_groups(rows: &[TableRow], split: bool) -> impl Iterator<Item = (usize, &[TableRow])> {
    let mut i = 0;
    std::iter::from_fn(move || {
        if i == rows.len() {
            return None;
        }
        let first = i;
        if split {
            i += 1;
            while i < rows.len() && rows[i].cells.is_empty() {
                i += 1;
            }
        } else {
            i = rows.len();
        }
        Some((first, &rows[first..i]))
    })
}

// A merge joining separate stories must not turn a whole table into one
// break unit. Keep fully covered rows with their preceding owner. The
// physical grid supplies the continuation slots at the next owner row.
impl Notes {
    pub(super) fn body_groups<'a>(
        &self,
        body: BodyRows<'a>,
    ) -> impl Iterator<Item = (usize, &'a [TableRow], bool)> + use<'a> {
        let active = self.flow.is_some();
        row_groups(body.rows, body.overhang).flat_map(move |(start, group)| {
            let separate = active && group.len() > 1 && group.iter().any(parallel::can_flow);
            owner_groups(group, separate).map(move |(first, rows)| (start + first, rows, separate))
        })
    }
}

pub(super) fn table_flow(mut table: &Table) -> Option<TableFlow<'_>> {
    if !table
        .rows
        .iter()
        .flat_map(|row| &row.cells)
        .flat_map(|cell| &cell.blocks)
        .all(|b| measurable(b, false, 1))
    {
        return None;
    }
    let mut frames = Vec::new();
    while let Some(grid) = enclosed_table(table) {
        frames.push(table);
        table = grid;
    }
    Some(TableFlow {
        body: BodyRows::new(table)?,
        frames,
        grid: table,
    })
}

impl PageFlow {
    fn new(doc: &WriterDocument) -> Option<Self> {
        let layout = &doc.professional;
        if !layout.bibliography.is_empty()
            || layout.sections.iter().any(|s| {
                !matches!(
                    s.layout.break_kind.as_deref(),
                    None | Some("nextPage" | "evenPage" | "oddPage" | "continuous" | "nextColumn")
                )
            })
        {
            return None;
        }
        // The normal render and PDF budgets apply to actual objects.
        // An estimate based on row and cell counts double-counts tables
        // and used to change every page's footer at a size boundary.
        for block in &doc.body {
            match block {
                Block::PageBreak | Block::ColumnBreak { .. } => {}
                Block::Table(t) => {
                    table_flow(t)?;
                }
                b if measurable(b, false, 0) => {}
                _ => return None,
            }
        }
        Some(Self::default())
    }

    fn note_heights<'a>(&self, index: usize, heights: &'a [f32]) -> &'a [f32] {
        let last = self
            .rows
            .get(index + 1)
            .map_or(heights.len(), |r| r.first_note);
        &heights[self.rows[index].first_note..last]
    }

    fn plan(
        &mut self,
        probes: &[PageProbe],
        heights: &[f32],
        continued: &BTreeSet<usize>,
        entries: &[Entry],
    ) -> bool {
        let mut insets = BTreeMap::new();
        let mut grid_start = None;
        let mut breaks = BTreeSet::new();
        let mut turns = BTreeSet::new();
        let mut tracks = tracks::Tracks::default();
        let mut previous = None;
        let mut can_join = false;
        self.changed = false;
        let (mut text, mut foot, mut after) = (0f32, 0f32, 0f32);
        let mut columns = parallel::ColumnHeights::default();
        for (i, row) in self.rows.iter().enumerate() {
            // A forced page break starts a new printable area. Never
            // attach the last fragment of a note to the next area's text.
            if row.start_page {
                tracks.finish(&mut turns);
                previous = None;
                can_join = false;
                (text, foot, after) = (0., 0., 0.);
            }
            // Continuous sections close the current grid, but share both
            // the already occupied height and the same physical footer.
            if i > 0 && self.rows[i - 1].group != row.group {
                text += tracks.finish(&mut turns);
            }
            let has_next = self.rows.get(i + 1).is_some_and(|next| !next.start_page);
            let start = probes[row.probe];
            let long = continued.contains(&i);
            let notes = self.note_heights(i, heights);
            let multi = row.columns > 1 && !row.measured;
            let (occupied, fresh, fits) = if row.measured {
                let first = *grid_start.get_or_insert(i);
                let Some((probe, top)) = row.grid_end else {
                    continue;
                };
                grid_start = None;
                // A column measured before its inherited footer was known
                // cannot decide whether two continued notes share a page.
                if !self.carries_grid(first, self.rows[first].start_page, continued) {
                    if text > 0. || foot > 0. {
                        insets.insert(first, (text, foot));
                    }
                    if self.insets.get(&first) != insets.get(&first) {
                        self.changed = true;
                        break;
                    }
                }
                let bottom = probes[probe];
                if bottom.page != probes[self.rows[first].probe].page {
                    foot = 0.;
                    can_join = false;
                }
                text = bottom.y + bottom.height - top;
                after = 0.;
                let end_note = self.rows.get(i + 1).map_or(entries.len(), |r| r.first_note);
                for n in self.rows[first].first_note..end_note {
                    if probes[entries[n].probe].page == bottom.page {
                        foot += heights[n];
                        can_join &= heights[n] == 0.;
                    }
                }
                if !long {
                    continue;
                }
                (text + foot, text, true)
            } else {
                let end = probes[row.probe + 1];
                let mut size = row.line_height.unwrap_or(end.y + end.height - start.y);
                let repeated =
                    i > 0 && self.rows[i - 1].header == row.header && !continued.contains(&(i - 1));
                let outer = row.header.map_or(0., |p| probes[p].height);
                let mut header = outer;
                let mut overlap = if repeated { outer } else { 0. };
                let mut minimum = 0.;
                if row.inner_header.is_some() {
                    header = row.frame_height(probes);
                    let append = repeated && self.rows[i - 1].inner_header == row.inner_header;
                    // The minimum includes the row padding but not the outer table header.
                    minimum = (row.minimum - (header - outer)).max(0.);
                    let Some((height, shared)) = columns.push(&row.cells, probes, append, minimum)
                    else {
                        return false;
                    };
                    size = height;
                    if append {
                        overlap = header + shared;
                    }
                }
                size += row
                    .extra_heights
                    .iter()
                    .map(|&p| probes[p].height)
                    .sum::<f32>();
                let mut before = row.spacing.before;
                for &(probe, spacing) in row.leading.iter().rev() {
                    let top = probes[probe];
                    let bottom = probes[probe + 1];
                    let height = bottom.y + bottom.height - top.y;
                    if top.page != bottom.page || height <= 0. {
                        return false;
                    }
                    size += height + spacing.after.max(before);
                    before = spacing.before;
                }
                let fresh = size + header;
                let para = fresh - overlap;
                if start.page != end.page || size <= 0. || fresh > row.height {
                    return false;
                }
                if long && fresh + NOTE_START > row.height {
                    return false;
                }
                let body = notes.iter().sum::<f32>();
                let pad = if long {
                    NOTE_START
                } else if foot + body > 0. {
                    6.
                } else {
                    0.
                };
                let mut occupied = text + after.max(before) + para + foot;
                let mut fits = occupied + NOTE_START <= row.height;
                if multi {
                    let band = tracks::Band {
                        index: i,
                        height: para,
                        header: overlap,
                        before,
                        after: row.spacing.after,
                        forced: row.force_column,
                    };
                    fits = (!long || foot == 0. || can_join)
                        && tracks.push(band, row.columns, row.height - text - foot - body - pad);
                    if !fits {
                        tracks.finish(&mut turns);
                        breaks.insert(i);
                        (text, foot, after) = (0., 0., 0.);
                        can_join = false;
                        if !tracks.push(band, row.columns, row.height - body - pad) {
                            return false;
                        }
                    }
                    if !long {
                        foot += body;
                        can_join &= body == 0.;
                        continue;
                    }
                    occupied = text + tracks.finish(&mut turns) + foot;
                }
                if !long {
                    let gap = after.max(before);
                    if fresh + body + pad > row.height {
                        return false;
                    }
                    if !row.start_page && text + gap + para + foot + body + pad > row.height {
                        breaks.insert(i);
                        if !row.cells.is_empty() {
                            columns.push(&row.cells, probes, false, minimum);
                        }
                        text = fresh;
                        foot = body;
                    } else {
                        text += gap + para;
                        foot += body;
                    }
                    // A separate short footer must stay below the earlier tail.
                    can_join &= body == 0. && !breaks.contains(&i);
                    after = row.spacing.after;
                    continue;
                }
                (occupied, fresh, fits)
            };
            // Only blocks with a continued note reach this point. Place its
            // head below the final body row and measure the remaining tail.
            let join = fits && can_join;
            if !fits || (foot > 0. && !join) {
                breaks.insert(i);
            }
            (text, foot, after) = (0., 0., 0.);
            can_join = false;
            let mut moved = false;
            if let Some(source) = previous.replace(i) {
                moved = if join {
                    self.joined.insert(source)
                } else {
                    self.joined.remove(&source)
                };
            }
            // A changed table break can move a later ordinary paragraph
            // on the same page. Measure its new position before keeping
            // a continuation cut from the previous print.
            if (!self.bands.is_empty() || multi || self.lines.active())
                && breaks.last() != self.breaks.range(..=i).next_back()
                || multi && turns.last() != self.turns.range(..=i).next_back()
            {
                self.cuts.remove(&i);
                self.changed = true;
                continue;
            }
            let height = if has_next
                && notes.len() == 1
                && let Some((cut, height)) = row.regular_tail(
                    probes,
                    row.height,
                    moved.then_some(if join { occupied } else { fresh }),
                ) {
                self.changed = true;
                self.cuts.insert(i, Some(cut));
                Some(height)
            } else if moved {
                self.cuts.remove(&i);
                self.changed = true;
                continue;
            } else {
                row.tail_probe.map(|p| probes[p].height)
            };
            if let Some(height) = height {
                if !height.is_finite() || height <= 0. || height + 8. >= row.height {
                    self.cuts.insert(i, None);
                    self.changed = true;
                } else {
                    text = 1.;
                    foot = height.ceil() + 1.;
                    can_join = true;
                }
            } else if has_next
                && !self.cuts.contains_key(&i)
                && let Some(page) = row.marks.iter().map(|(p, _)| probes[*p].page).max()
                && page > start.page
                && row.marks.iter().any(|(p, _)| probes[*p].page < page)
            {
                // Compare model coordinates. Probe numbers run backwards
                // within each note and forwards between notes.
                let cut = row
                    .marks
                    .iter()
                    .filter_map(|&(p, cut)| (probes[p].page == page).then_some(cut))
                    .min();
                self.cuts.insert(i, cut);
                self.changed = true;
            }
        }
        tracks.finish(&mut turns);
        self.changed |= self.breaks != breaks || self.turns != turns || self.insets != insets;
        self.insets = insets;
        self.turns = turns;
        self.breaks = breaks;
        true
    }
}

fn east_asian(ch: char) -> bool {
    matches!(ch, '一'..='鿿' | 'ぁ'..='ヿ' | '가'..='힣')
}

// Chrome can duplicate a normal text link and clip its bounds at a
// page boundary. Measure one point inside the first glyph instead.
pub(super) struct Markers<'a> {
    prefix: &'a str,
    marks: &'a [(usize, Cut)],
}

impl<'a> Markers<'a> {
    fn new(
        entry: usize,
        note: &DocumentNote,
        prefix: &'a str,
        count: &mut usize,
        used: &mut usize,
        row: &'a mut Row,
        splits: Option<&BTreeSet<(usize, usize)>>,
    ) -> Self {
        // Only the last fragment matters. Limit both per-note and total probes.
        // Multi-row groups also get a bottom probe to detect forced splits.
        // Store marks backwards so rendering consumes them in source order.
        row.paragraph_count += note.blocks.len();
        let start = row.marks.len();
        // The absolute link id also counts body and table measurements.
        // Neither may consume the budget for finding continuation cuts.
        let first = *count;
        let limit = first + 2048.min(12_000usize.saturating_sub(*used));
        'paragraphs: for (paragraph, block) in note.blocks.iter().enumerate().rev() {
            if let Block::Table(table) = block {
                let groups = row.marks.len();
                let remaining = limit.saturating_sub(*count);
                let (headers, overhang) = table.header_span();
                let body = &table.rows[headers..];
                for (index, rows) in row_groups(body, overhang) {
                    let split = splits.is_some_and(|s| s.contains(&(paragraph, index)));
                    // A forced split may cut before any row with an owner.
                    // Reserve at most one probe per physical row.
                    let step = if split { 1 } else { rows.len() };
                    for (offset, group) in rows.chunks(step).enumerate() {
                        let index = index + offset * step;
                        let merged = group.len() > 1;
                        let probes = 1 + usize::from(merged);
                        if body.len() - index - group.len() + probes > remaining
                            || group[0].cells.is_empty()
                        {
                            continue;
                        }
                        row.marks.push((
                            *count,
                            Cut {
                                entry,
                                block: paragraph,
                                at: Offset::Row { index, merged },
                            },
                        ));
                        *count += probes;
                    }
                }
                row.marks[groups..].reverse();
                continue;
            }
            let Block::Paragraph(p) = block else { continue };
            for (run, part) in p.runs.iter().enumerate().rev() {
                if part.picture.is_some() || part.field.is_some() {
                    continue;
                }
                for (byte, ch) in part.text.char_indices().rev() {
                    if *count >= limit {
                        break 'paragraphs;
                    }
                    if ch.is_alphanumeric()
                        && (byte == 0
                            || east_asian(ch)
                            || part.text[..byte].ends_with(char::is_whitespace))
                    {
                        row.marks.push((
                            *count,
                            Cut {
                                entry,
                                block: paragraph,
                                at: Offset::Text { run, byte },
                            },
                        ));
                        *count += 1;
                    }
                }
            }
        }
        *used += *count - first;
        Self {
            prefix,
            marks: &row.marks[start..],
        }
    }

    pub(super) fn row(&mut self, block: usize, index: usize, out: &mut String) {
        if let Some((&(id, cut), rest)) = self.marks.split_last()
            && cut.block == block
            && let Offset::Row {
                index: start,
                merged,
            } = cut.at
            && start == index
        {
            write!(out,r#"<a href="{}{id}" style="position:absolute;left:1pt;top:1pt;width:1pt;height:1pt"></a>"#,self.prefix).unwrap();
            if merged {
                write!(out,r#"<a href="{}{}" style="position:absolute;left:1pt;bottom:1pt;width:1pt;height:1pt"></a>"#,self.prefix,id+1).unwrap();
            }
            self.marks = rest;
        }
    }

    pub(super) fn text(&mut self, paragraph: usize, run: usize, text: &str, out: &mut String) {
        let mut from = 0;
        while let Some((&(id, cut), rest)) = self.marks.split_last() {
            let Offset::Text { run: source, byte } = cut.at else {
                break;
            };
            if (cut.block, source) != (paragraph, run) {
                break;
            }
            self.marks = rest;
            out.push_str(&escape(&text[from..byte]));
            let ch = text[byte..].chars().next().unwrap();
            write!(out,r#"<span style="position:relative"><a href="{}{id}" style="position:absolute;left:0;top:.5em;width:1pt;height:1pt"></a>{}</span>"#, self.prefix, escape(&text[byte..byte+ch.len_utf8()])).unwrap();
            from = byte + ch.len_utf8();
        }
        out.push_str(&escape(&text[from..]));
    }
}

fn printable_height(page: &PageSettings) -> f32 {
    let sheet = if page.orientation == Orientation::Landscape {
        page.width_mm.min(page.height_mm)
    } else {
        page.height_mm
    };
    let [top, _, bottom, _] = page.body_margins_mm();
    (sheet - top - bottom) * 72. / 25.4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_columns_charge_each_measured_footnote_to_its_sheet() {
        let mut doc = WriterDocument::new("Vertical notes".into());
        doc.professional.first_section.columns = Some(TextColumns::Equal {
            count: 2,
            gap: 320,
            separator: true,
        });
        doc.body = (1..=2)
            .map(|id| {
                let mut mark = TextRun::plain(OBJECT);
                mark.note = Some(Box::new(DocumentNote::plain(
                    NoteKind::Footnote,
                    id,
                    "Text",
                )));
                Block::Paragraph(Paragraph {
                    id: uuid::Uuid::new_v4(),
                    runs: vec![TextRun::plain("Body"), mark],
                    alignment: Default::default(),
                    spacing: Default::default(),
                })
            })
            .collect();
        let fields = pages::BodyPages {
            total: 2,
            track_sequences: false,
            locations: vec![],
            wrap_pages: vec![],
        };
        for mode in [
            TextFlow::VerticalRl,
            TextFlow::VerticalLrRotated,
            TextFlow::VerticalRlRotated,
            TextFlow::BottomUp,
        ] {
            doc.professional.first_section.text_flow = Some(mode);
            let plan = LayoutPlan::new(&doc);
            let mut passes = 0;
            let mut notes = measure(
                &doc,
                &mut None,
                &plan,
                &fields,
                &[],
                |_, _, count| {
                    assert_eq!(count, 4);
                    Ok(vec![
                        PageProbe::default(),
                        PageProbe {
                            height: 15.,
                            ..Default::default()
                        },
                        PageProbe {
                            page: 1,
                            ..Default::default()
                        },
                        PageProbe {
                            height: 48.,
                            ..Default::default()
                        },
                    ]
                    .into())
                },
                |html| {
                    assert!(
                        html.contains(r#"data-writer-balance="2""#) && html.contains(mode.css())
                    );
                    assert!(!html.contains("box-decoration-break:clone;padding-bottom"));
                    if passes > 0 {
                        assert!(html.contains(r#"data-writer-note-height="16""#));
                        assert!(html.contains(r#"data-writer-note-height="49""#));
                    }
                    passes += 1;
                    Ok(vec![])
                },
            )
            .unwrap();
            assert_eq!(passes, 2);
            let result = render_layout(&doc, &plan, Some(&mut notes), false, &fields, &[]).unwrap();
            assert!(
                result
                    .html
                    .contains(".writer-foot{display:flow-root;writing-mode:horizontal-tb")
            );
            assert_eq!(result.html.matches(r#"class="writer-foot" id="#).count(), 2);
        }
    }

    #[test]
    fn only_changed_page_groups_require_a_new_numbering_pass() {
        for restart in [
            NoteRestart::Continuous,
            NoteRestart::EachSect,
            NoteRestart::EachPage,
        ] {
            let mut section = SectionLayout::default();
            section
                .note_numbering
                .entry(NoteKind::Footnote)
                .or_default()
                .restart = Some(restart);
            let mut notes = Notes {
                flow: Some(PageFlow::default()),
                ..Default::default()
            };
            let mut body = String::new();
            for (pages, changed) in [
                ([0, 1], true),
                ([1, 2], false),
                ([1, 1], true),
                ([0, 0], false),
            ] {
                notes.reset(true);
                notes
                    .begin(&section, &PageSettings::default(), &mut body, 1)
                    .unwrap();
                let mut probes = Vec::new();
                for page in pages {
                    notes.start_page();
                    notes.row(None, &mut body, Spacing::default());
                    notes
                        .reference(
                            &DocumentNote::plain(NoteKind::Footnote, 1, "Text"),
                            &BTreeMap::new(),
                            &FieldLabels::new(),
                            &mut body,
                        )
                        .unwrap();
                    notes.end_block(&mut body, false);
                    probes.resize(
                        notes.count,
                        PageProbe {
                            page,
                            height: 10.,
                            ..Default::default()
                        },
                    );
                }
                assert_eq!(
                    notes.resolve(probes.into()).unwrap(),
                    !changed || restart != NoteRestart::EachPage
                );
                assert_eq!(notes.previous[1].marker.page, pages[1]);
            }
        }
    }

    #[test]
    fn a_predicted_break_requires_the_same_cut_and_a_fresh_tail_measurement() {
        let cut = Cut {
            entry: 0,
            block: 1,
            at: Offset::Text { run: 0, byte: 5 },
        };
        let prior = TailBreak { block: 0, cut };
        for (byte, height, predicted, needed) in [
            (5, 68., true, true),
            (5, 10., true, false),
            (4, 68., false, true),
            (4, 10., false, false),
        ] {
            let measured = Cut {
                at: Offset::Text { run: 0, byte },
                ..cut
            };
            let mut notes = Notes {
                continued: BTreeSet::from([0]),
                flow: Some(PageFlow {
                    cuts: BTreeMap::from([(0, Some(measured))]),
                    rows: vec![
                        Row {
                            height: 100.,
                            tail_probe: Some(2),
                            ..Default::default()
                        },
                        Row {
                            height: 100.,
                            probe: 3,
                            first_note: 1,
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            };
            let mut candidate = Some(prior);
            notes.tail_break(false, &mut candidate);
            assert!(candidate.is_none());
            let flow = notes.flow.as_mut().unwrap();
            assert_eq!(flow.breaks.contains(&1), predicted);
            let mut positions = [PageProbe {
                height: 10.,
                ..Default::default()
            }; 5];
            positions[2].height = height;
            assert!(flow.plan(&positions, &[0., 20.], &notes.continued, &notes.entries));
            assert_eq!(flow.changed, predicted != needed);
            assert_eq!(flow.breaks.contains(&1), needed);
        }
    }

    #[test]
    fn note_cut_renders_each_table_only_in_its_own_fragment() {
        let mut note = DocumentNote::plain(NoteKind::Footnote, 1, "Before\nAfter");
        note.blocks.insert(
            1,
            Block::Table(Table {
                id: Default::default(),
                borders: Default::default(),
                sizing: Default::default(),
                column_widths: vec![80.],
                rows: vec![TableRow {
                    cells: vec![TableCell {
                        blocks: DocumentNote::plain(NoteKind::Footnote, 2, "Inside").blocks,
                        col_span: 1,
                        row_span: 1,
                        background_color: None,
                        layout: None,
                    }],
                    ..Default::default()
                }],
            }),
        );
        for (paragraph, byte) in [(0, 2), (2, 0), (2, 2)] {
            let cut = Cut {
                entry: 0,
                block: paragraph,
                at: Offset::Text { run: 0, byte },
            };
            let mut head = String::new();
            let mut tail = String::new();
            note_body(
                &note,
                &BTreeMap::new(),
                &FieldLabels::new(),
                &mut head,
                NotePart::Head(cut),
            )
            .unwrap();
            note_body(
                &note,
                &BTreeMap::new(),
                &FieldLabels::new(),
                &mut tail,
                NotePart::Tail(cut),
            )
            .unwrap();
            assert_eq!(head.matches("Inside").count(), usize::from(paragraph == 2));
            assert_eq!(tail.matches("Inside").count(), usize::from(paragraph == 0));
        }
    }

    #[test]
    fn note_table_cut_keeps_merges_whole_and_repeats_only_the_header() {
        let row = |text: &str, header, span| TableRow {
            repeat_header: header,
            cells: vec![TableCell {
                blocks: DocumentNote::plain(NoteKind::Footnote, 1, text).blocks,
                col_span: 1,
                row_span: span,
                background_color: None,
                layout: None,
            }],
            ..Default::default()
        };
        let mut note = DocumentNote::plain(NoteKind::Footnote, 1, "Intro");
        let table = Table {
            id: Default::default(),
            borders: Default::default(),
            sizing: Default::default(),
            column_widths: vec![80.],
            rows: vec![
                row("Header", true, 1),
                row("A1", false, 2),
                TableRow::default(),
                row("A3", false, 1),
            ],
        };
        assert_eq!(
            row_groups(&table.rows[1..], 0)
                .map(|(i, g)| (i, g.len()))
                .collect::<Vec<_>>(),
            [(0, 2), (2, 1)]
        );
        note.blocks.push(Block::Table(table));
        let render = |part| {
            let mut html = String::new();
            note_body(
                &note,
                &BTreeMap::new(),
                &FieldLabels::new(),
                &mut html,
                part,
            )
            .unwrap();
            html
        };
        for index in [0, 2] {
            let cut = Cut {
                entry: 0,
                block: 1,
                at: Offset::Row {
                    index,
                    merged: index == 0,
                },
            };
            let head = render(NotePart::Head(cut));
            let tail = render(NotePart::Tail(cut));
            assert_eq!(head.contains("Header"), index == 2);
            assert_eq!(tail.matches("Header").count(), 1);
            assert_eq!(head.contains("A1"), index == 2);
            assert_eq!(tail.contains("A1"), index == 0);
            assert!(head.contains("Intro") && !tail.contains("Intro"));
            assert!(!head.contains("A3") && tail.contains("A3"));
            assert_eq!(format!("{head}{tail}").matches("rowspan=\"2\"").count(), 1);
        }
    }

    #[test]
    fn merged_note_header_resumes_only_in_the_first_group() {
        let cell = |text, row_span| TableCell {
            blocks: DocumentNote::plain(NoteKind::Footnote, 1, text).blocks,
            col_span: 1,
            row_span,
            background_color: None,
            layout: None,
        };
        let row = |repeat_header, cells| TableRow {
            repeat_header,
            cells,
            ..Default::default()
        };
        let table = Table {
            id: Default::default(),
            borders: Default::default(),
            sizing: Default::default(),
            column_widths: vec![80., 80.],
            rows: vec![
                row(true, vec![cell("Label", 4), cell("First", 1)]),
                row(true, vec![cell("Second", 1)]),
                row(false, vec![cell("A", 1)]),
                row(false, vec![cell("Overlap", 2)]),
                row(false, vec![cell("End", 1)]),
                row(false, vec![cell("Next", 1), cell("Row", 1)]),
            ],
        };
        let (count, overhang) = table.header_span();
        assert_eq!(
            row_groups(&table.rows[count..], overhang)
                .map(|(i, _)| i)
                .collect::<Vec<_>>(),
            [0, 3]
        );
        let cut = Cut {
            entry: 0,
            block: 0,
            at: Offset::Row {
                index: 3,
                merged: false,
            },
        };
        let render = |mut part| {
            let mut html = String::new();
            note_grid(&table, &mut html, 0, &mut part, None, |cell, out| {
                let Block::Paragraph(p) = &cell.blocks[0] else {
                    unreachable!()
                };
                out.push_str(&p.runs[0].text);
                Ok(())
            })
            .unwrap();
            assert_eq!(html.matches("Label").count(), 1);
            assert!(html.contains(r#"rowspan="2" style="background:transparent;">Label"#));
            html
        };
        let head = render(NotePart::Head(cut));
        let tail = render(NotePart::Tail(cut));
        assert!(
            head.contains(
                r#"rowspan="2" style="background:transparent;" aria-hidden="true"></td>"#
            )
        );
        assert!(head.contains("End") && !head.contains("Next"));
        assert!(!tail.contains("aria-hidden") && tail.contains("Next"));
    }

    #[test]
    fn row_split_uses_only_its_own_footnotes_and_one_separator() {
        // Two measured notes take 2 * (16 + 1) + 6 = 40 pt. A note in
        // the next row must not affect this row, even on the same page.
        for (height, count, split) in [(260., 0, false), (244., 2, false), (245., 2, true)] {
            let mut notes = Notes {
                flow: Some(PageFlow::default()),
                available: vec![284.],
                section: 1,
                prefix: "measure".into(),
                ..Default::default()
            };
            let mut body = String::new();
            let mut probes = Vec::new();
            for (i, (size, refs)) in [(height, count), (12., 1)].into_iter().enumerate() {
                assert!(!notes.split_group());
                notes.row(None, &mut body, Spacing::default());
                probes.push(PageProbe::default());
                probes.push(PageProbe {
                    height: size,
                    ..Default::default()
                });
                for _ in 0..refs {
                    notes.entries.push(Entry {
                        block: i,
                        section: 0,
                        kind: NoteKind::Footnote,
                        restart_page: false,
                        probe: notes.count,
                    });
                    notes.count += 2;
                    probes.push(PageProbe::default());
                    probes.push(PageProbe {
                        height: 16.,
                        ..Default::default()
                    });
                }
                notes.end_block(&mut body, false);
            }
            assert!(!notes.resolve(probes.into()).unwrap());
            let flow = notes.flow.unwrap();
            assert_eq!(flow.expanded_groups.contains(&0), split);
            assert!(!flow.expanded_groups.contains(&1));
            assert_eq!(flow.breaks.contains(&1), !split);
        }
    }

    #[test]
    fn oversized_body_merge_keeps_rowspans_between_actual_page_breaks() {
        let mut rows = vec![TableRow::default(); 9];
        for (index, row) in rows.iter_mut().enumerate() {
            if index == 3 {
                continue;
            } // Covered by a previous owner.
            row.cells.push(TableCell {
                blocks: Vec::new(),
                col_span: 1,
                row_span: match index {
                    0 => 2,
                    2 => 5,
                    7 => 2,
                    _ => 1,
                },
                background_color: None,
                layout: None,
            });
        }
        let spans = |split| {
            owner_groups(&rows[2..7], split)
                .map(|(i, rows)| (i, rows.len()))
                .collect::<Vec<_>>()
        };
        assert_eq!(spans(false), [(0, 5)]);
        assert_eq!(spans(true), [(0, 2), (2, 1), (3, 1), (4, 1)]);
        let mut notes = Notes {
            flow: Some(PageFlow::default()),
            ..Default::default()
        };
        notes.reset(true);
        let mut parts = Vec::new();
        notes
            .begin(
                &SectionLayout::default(),
                &PageSettings::default(),
                &mut String::new(),
                1,
            )
            .unwrap();
        for (index, group) in row_groups(&rows, 0) {
            notes.group_fragments(index, group, &mut parts);
            notes.row(None, &mut String::new(), Spacing::default());
            notes.end_block(&mut String::new(), false);
        }
        assert_eq!(parts.len(), 3);
        // Only the middle group overflows. Earlier block decisions are stale.
        notes.continued.insert(2);
        notes.flow.as_mut().unwrap().breaks.insert(1);
        let mut probes = vec![PageProbe::default(); notes.count];
        probes[3..].iter_mut().for_each(|p| p.page = 1);
        assert!(!notes.resolve(probes.into()).unwrap());
        notes.reset(true);
        let flow = notes.flow.as_mut().unwrap();
        assert!(flow.breaks.is_empty() && notes.continued.is_empty());
        assert_eq!(flow.expanded_groups, BTreeSet::from([1]));
        notes.continued.insert(1);
        flow.breaks.insert(4);
        parts.clear();
        for (index, group) in row_groups(&rows, 0) {
            notes.group_fragments(index, group, &mut parts);
            notes.block += if parts.last().unwrap().2 {
                group.iter().filter(|r| !r.cells.is_empty()).count()
            } else {
                1
            };
        }
        assert_eq!(
            parts
                .iter()
                .map(|(i, g, s)| (*i, g.len(), *s))
                .collect::<Vec<_>>(),
            [
                (0, 2, false),
                (2, 2, true),
                (4, 2, true),
                (6, 1, true),
                (7, 2, false)
            ]
        );
        assert_eq!(notes.split_candidates, [0, 1, 5]);
    }

    #[test]
    fn late_continuations_have_the_same_bounded_marker_budget() {
        let note = DocumentNote::plain(NoteKind::Footnote, 1, &"word ".repeat(2500));
        let mut row = Row::default();
        let mut count = 17_000;
        let mut used = 0;
        for expected in [2048, 2048, 2048, 2048, 2048, 1760, 0] {
            let before = count;
            let markers = Markers::new(0, &note, "", &mut count, &mut used, &mut row, None);
            assert_eq!(markers.marks.len(), expected);
            assert_eq!(count, before + expected);
            assert_eq!(used, count - 17_000);
        }
    }

    #[test]
    fn only_fragmented_merges_gain_interior_row_probes() {
        let mut note = DocumentNote::plain(NoteKind::Footnote, 1, "Intro");
        let cell = |span| TableCell {
            blocks: vec![],
            col_span: 1,
            row_span: span,
            background_color: None,
            layout: None,
        };
        let table = Table {
            id: Default::default(),
            borders: Default::default(),
            sizing: Default::default(),
            column_widths: vec![60., 80.],
            rows: (0..6)
                .map(|i| TableRow {
                    cells: if i % 3 == 0 {
                        vec![cell(3), cell(1)]
                    } else {
                        vec![cell(1)]
                    },
                    ..Default::default()
                })
                .collect(),
        };
        note.blocks.clear();
        note.blocks.push(Block::Table(table));
        let mut notes = Notes {
            flow: Some(PageFlow::default()),
            ..Default::default()
        };
        notes.reset(true);
        notes
            .begin(
                &SectionLayout::default(),
                &PageSettings::default(),
                &mut String::new(),
                1,
            )
            .unwrap();
        notes.row(None, &mut String::new(), Spacing::default());
        let row = &mut notes.flow.as_mut().unwrap().rows[0];
        let start = notes.count;
        Markers::new(
            4,
            &note,
            "",
            &mut notes.count,
            &mut notes.continuation_probes,
            row,
            None,
        );
        assert_eq!(notes.count - start, 4);
        let mut positions = vec![PageProbe::default(); notes.count];
        for point in &mut positions[start + 1..] {
            point.page = 1;
        }
        assert!(!notes.resolve(positions.into()).unwrap());
        let splits = notes.split_groups.get(&4);
        assert_eq!(splits, Some(&BTreeSet::from([(0, 0)])));
        let row = &mut notes.flow.as_mut().unwrap().rows[0];
        row.marks.clear();
        let mut count = 0;
        Markers::new(4, &note, "", &mut count, &mut 0, row, splits);
        assert_eq!(count, 5);
        assert_eq!(
            row.marks
                .iter()
                .rev()
                .map(|(_, cut)| match cut.at {
                    Offset::Row { index, .. } => index,
                    _ => unreachable!(),
                })
                .collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        let mut html = String::new();
        let cut = Cut {
            entry: 4,
            block: 0,
            at: Offset::Row {
                index: 1,
                merged: false,
            },
        };
        NoteLayout::new(&note, &BTreeMap::new(), &FieldLabels::new())
            .blocks(&note.blocks, &mut html, NotePart::Tail(cut), splits, None)
            .unwrap();
        assert_eq!(html.matches("aria-hidden").count(), 1);
        assert!(
            html.contains(
                r#"rowspan="2" style="background:transparent;" aria-hidden="true"></td>"#
            )
        );
        assert_eq!(html.matches("rowspan=\"3\"").count(), 1);
    }

    #[test]
    fn header_overhang_resumes_only_the_unfinished_columns_after_covered_rows() {
        let cell = |row_span| TableCell {
            row_span,
            col_span: 1,
            blocks: Vec::new(),
            background_color: None,
            layout: None,
        };
        let mut table = Table {
            id: uuid::Uuid::new_v4(),
            rows: vec![
                TableRow {
                    cells: vec![cell(3), cell(5)],
                    repeat_header: true,
                    ..Default::default()
                },
                TableRow::default(),
                TableRow::default(),
                TableRow {
                    cells: vec![cell(1)],
                    ..Default::default()
                },
                TableRow {
                    cells: vec![cell(1)],
                    ..Default::default()
                },
                TableRow {
                    cells: vec![cell(1), cell(1)],
                    ..Default::default()
                },
            ],
            borders: Default::default(),
            sizing: Default::default(),
            column_widths: vec![],
        };
        let body = table_flow(&table).unwrap().body;
        assert_eq!((body.first(), body.covered.len(), body.overhang), (3, 2, 2));
        assert_eq!(
            row_groups(body.rows, body.overhang)
                .map(|(i, _)| i)
                .collect::<Vec<_>>(),
            [0, 2]
        );
        let grid = table.grid().unwrap();
        assert!(matches!(
            &grid.rows[body.first()][..],
            [table::Slot::Owner(0), table::Slot::Continuation(_, 2)]
        ));
        // With no body owner left there is nowhere to put a destination.
        table.rows.truncate(3);
        assert!(table_flow(&table).is_none());
    }

    #[test]
    fn nested_header_with_sibling_cells_defers_probes_to_the_first_body_cell() {
        let text = |s| DocumentNote::plain(NoteKind::Footnote, 1, s).blocks;
        let cell = |blocks| TableCell {
            blocks,
            col_span: 1,
            row_span: 1,
            background_color: None,
            layout: None,
        };
        let grid = |rows| {
            Block::Table(Table {
                id: uuid::Uuid::new_v4(),
                rows,
                borders: Default::default(),
                sizing: Default::default(),
                column_widths: vec![],
            })
        };
        let mut head = text("Head");
        let Block::Paragraph(p) = &mut head[0] else {
            unreachable!()
        };
        p.runs.push(TextRun {
            note: Some(Box::new(DocumentNote::plain(
                NoteKind::Footnote,
                21,
                "Nested",
            ))),
            ..Default::default()
        });
        let inner = grid(vec![
            TableRow {
                cells: vec![cell(head)],
                repeat_header: true,
                ..Default::default()
            },
            TableRow {
                cells: vec![cell(text("Data"))],
                ..Default::default()
            },
        ]);
        let doc = WriterDocument {
            body: vec![grid(vec![TableRow {
                cells: vec![cell(text("West")), cell(vec![inner])],
                ..Default::default()
            }])],
            ..Default::default()
        };
        let mut notes = Notes {
            flow: PageFlow::new(&doc),
            ..Default::default()
        };
        assert!(notes.flow.is_some());
        notes.reset(true);
        let fields = pages::BodyPages::seed(false);
        let html = render_layout(
            &doc,
            &LayoutPlan::new(&doc),
            Some(&mut notes),
            false,
            &fields,
            &[],
        )
        .unwrap()
        .html;
        assert_eq!(notes.entries.len(), 1);
        let probe = format!("{}{}\"", notes.prefix, notes.entries[0].probe);
        assert_eq!(notes.parallel.len(), 1);
        assert_eq!(notes.parallel[0], 0..1);
        let (head, body) = html.split_once("</thead>").unwrap();
        assert!(head.contains(r##"href="#writer-footnote-21""##));
        assert!(!head.contains(&probe));
        assert_eq!(body.matches(&probe).count(), 1);
        assert!(body.find(&probe).unwrap() < body.find("Data").unwrap());
        assert!(notes.header_anchors.is_none());
    }

    #[test]
    fn repeated_header_has_one_logical_footnote_probe() {
        let mut notes = Notes {
            flow: Some(PageFlow::default()),
            ..Default::default()
        };
        notes.reset(true);
        notes
            .begin(
                &SectionLayout::default(),
                &PageSettings::default(),
                &mut String::new(),
                1,
            )
            .unwrap();
        let mut anchors = String::new();
        notes.row(None, &mut anchors, Spacing::default());
        notes.begin_header();
        let mut head = String::new();
        notes
            .reference(
                &DocumentNote::plain(NoteKind::Footnote, 21, "Header text"),
                &BTreeMap::new(),
                &FieldLabels::new(),
                &mut head,
            )
            .unwrap();
        let probe = notes.end_header(&head, "</table>", &mut anchors).unwrap();
        assert_eq!(notes.flow.as_ref().unwrap().rows[0].header, Some(probe));
        assert!(head.contains(r##"href="#writer-footnote-21""##));
        assert!(!head.contains(&notes.prefix));
        let marker = format!("{}{}", notes.prefix, notes.entries[0].probe);
        assert_eq!(anchors.matches(&marker).count(), 1);
        assert!(!notes.measurements.contains(&marker));
    }

    #[test]
    fn table_pagination_keeps_overlapping_merges_in_one_group() {
        let mut rows = vec![TableRow::default(); 5];
        for i in [0, 1, 4] {
            rows[i].cells.push(TableCell {
                blocks: vec![],
                col_span: 1,
                row_span: [2, 3, 0, 0, 1][i],
                background_color: None,
                layout: None,
            });
        }
        assert_eq!(
            row_groups(&rows, 0)
                .map(|(_, g)| g.len())
                .collect::<Vec<_>>(),
            [4, 1]
        );
    }

    #[test]
    fn continued_run_retains_text_spacing_and_links_across_a_unicode_boundary() {
        let mut head = DocumentNote::plain(NoteKind::Footnote, 9, "First\nLead\nLast");
        let Block::Paragraph(p) = &mut head.blocks[1] else {
            unreachable!()
        };
        p.spacing.before = 5.;
        p.spacing.after = 7.;
        let url = "https://example.org/notes";
        p.runs.push(TextRun {
            text: "中文脚注".into(),
            link: Some(url.into()),
            italic: true,
            ..Default::default()
        });
        p.runs.push(TextRun::plain("!"));
        let cut = Cut {
            entry: 0,
            block: 1,
            at: Offset::Text {
                run: 1,
                byte: "中文".len(),
            },
        };
        let (mut before, mut after) = (String::new(), String::new());
        let metrics = BTreeMap::new();
        note_body(
            &head,
            &metrics,
            &FieldLabels::new(),
            &mut before,
            NotePart::Head(cut),
        )
        .unwrap();
        note_body(
            &head,
            &metrics,
            &FieldLabels::new(),
            &mut after,
            NotePart::Tail(cut),
        )
        .unwrap();
        assert!(before.contains("First") && before.contains("Lead") && !before.contains("Last"));
        assert!(after.contains("Last") && after.contains(">!</span>") && !after.contains("Lead"));
        for (part, word, gap) in [
            (&before, "中文", "5pt 0 0pt"),
            (&after, "脚注", "0pt 0 7pt"),
        ] {
            assert!(part.contains(&format!(r#"<a href="{url}">{word}</a>"#)));
            assert!(part.contains("font-style:italic"));
            assert!(part.contains(&format!("margin:{gap}")));
        }
        assert_eq!(head.text(), "First\nLead中文脚注!\nLast");
    }
}
