//! Measure natural section starts once, after the body and notes have settled.
//! Running text lives in the print margins, so it cannot reflow the body.
use super::*;
use syntra_doc_engine::writer::{DocumentFonts, PageCounters, ProfessionalLayout};

fn align(line: &RunningParagraph, index: usize) -> &'static str {
    match alignment(line.alignment(index)) {
        "justify" => "left",
        other => other,
    }
}

fn margin(out: &mut String, edge: &str, align: &str, content: &str, css: &str) {
    write!(
        out,
        "@{edge}-{align}{{content:{content};white-space:pre-wrap;font:9pt Arial,'Office CJK',sans-serif;color:#475569;{css}}}"
    )
    .unwrap();
}

pub(super) fn simple(out: &mut String, pair: RunningPair, layout: &SectionLayout) {
    for (index, edge) in ["top", "bottom"].into_iter().enumerate() {
        let Some(part) = pair[index] else { continue };
        let Some(first) = part.paragraphs.first() else {
            continue;
        };
        // Standalone HTML has no page measurements. Preserve all text and
        // paragraph breaks here. Production PDF uses the measured layers.
        let mut content = String::new();
        for (i, p) in part.paragraphs.iter().enumerate() {
            if i != 0 {
                content.push_str(" '\\A '");
            }
            for r in &p.runs {
                match &r.value {
                    FieldRun::Text(text) => write!(content, " '{}'", css_string(text)).unwrap(),
                    FieldRun::Field {
                        kind: PageField::Page,
                        ..
                    } => content.push_str(" counter(page)"),
                    FieldRun::Field { .. } => content.push_str(" counter(pages)"),
                    _ => return,
                }
            }
        }
        if !content.is_empty() {
            let mut css = layout.running_position(index);
            if let Some(style) = first.runs.first().and_then(|s| s.style.as_ref()) {
                let font = DocumentFonts::default().latin(&style.typography);
                css.push_str(&style.css(font.as_deref()));
            }
            margin(out, edge, align(first, index), content.trim_start(), &css);
        }
    }
}

fn page_spans(
    doc: &WriterDocument,
    sections: &[&DocumentSection],
    starts: &[PageProbe],
    ends: &[PageProbe],
) -> Result<Vec<SectionPageSpan>, String> {
    if starts.len() != sections.len() + 1 || starts.iter().any(|s| s.pages != starts[0].pages) {
        return Err("Incomplete Writer section measurements".into());
    }
    if !ends.is_empty()
        && (ends.len() != sections.len()
            || ends.iter().enumerate().any(|(i, end)| {
                end.pages != starts[0].pages
                    || end.page < starts[i].page
                    || end.page > starts[i + 1].page
            }))
    {
        return Err("Invalid Writer section end measurements".into());
    }
    let layouts =
        std::iter::once(&doc.professional.first_section).chain(sections.iter().map(|s| &s.layout));
    section_page_spans(
        starts[0].pages,
        starts
            .iter()
            .zip(layouts)
            .enumerate()
            .map(|(i, (start, layout))| {
                let shared = i > 0 && !ends.is_empty() && ends[i - 1].page == start.page;
                (start.page, layout, shared)
            }),
        MAX_OBJECTS,
    )
    .ok_or_else(|| "Invalid Writer section page range".into())
}

// Map fixed physical page counters to the logical numbers of this section.
fn write_bands(
    bands: &RunningParts,
    css: &mut String,
    name: &str,
    span: SectionPageSpan,
    layout: &SectionLayout,
    professional: &ProfessionalLayout,
    counters: PageCounters<'_>,
) -> Result<(), String> {
    let mut boxes = String::new();
    for (index, edge) in ["top", "bottom"].into_iter().enumerate() {
        let choices = [bands.normal[index], bands.first[index], bands.even[index]];
        for align in ["left", "center", "right"] {
            if !choices
                .iter()
                .flatten()
                .filter_map(|b| b.plain())
                .any(|b| self::align(b, index) == align && !b.runs.is_empty())
            {
                continue;
            }
            let style = format!("{name}-{edge}-{align}");
            write!(
                css,
                "@counter-style {style}{{system:fixed {};symbols:",
                span.page
            )
            .unwrap();
            for offset in 0..span.count {
                let number = span.number + offset as u64;
                let lines = bands.page(
                    layout.different_first_page && offset == 0,
                    professional.even_and_odd_headers,
                    number,
                );
                css.push_str(" '");
                if let Some(line) = lines[index]
                    .filter(|b| b.plain().is_some_and(|p| self::align(p, index) == align))
                {
                    css.push_str(&css_string(&line.render(PageCounters {
                        page: number,
                        physical: span.page + offset,
                        ..counters
                    })));
                }
                css.push('\'');
                if css.len() > MAX_HTML_BYTES {
                    return Err("Writer running text exceeds the rendering budget".into());
                }
            }
            css.push('}');
            margin(
                &mut boxes,
                edge,
                align,
                &format!("counter(page,{style})"),
                &layout.running_position(index),
            );
        }
    }
    write!(css, "@page {name}{{{boxes}}}").unwrap();
    Ok(())
}

#[derive(Debug, serde::Serialize)]
pub struct RunningLine {
    pub css: String,
    pub tabs: Option<String>,
    pub spans: Vec<(String, String)>,
}

pub fn running_lines(
    fonts: &DocumentFonts,
    part: &RunningText,
    edge: usize,
    counters: PageCounters<'_>,
) -> Vec<RunningLine> {
    part.paragraphs
        .iter()
        .map(|p| {
            let mut css =
                writer_paragraph_style(&[], Some(&p.format), p.alignment(edge), p.spacing());
            css.push_str(";flex:none;");
            let mut spans = p.spans(fonts, counters);
            if spans.iter().all(|(text, _)| text.is_empty()) {
                css.push_str("min-height:1lh;");
            }
            if p.format.line_height_at_least {
                for (_, style) in &mut spans {
                    style.push_str("line-height:normal;");
                }
            }
            let tabs = (p.format.tabs.iter().any(|t| t.kind == "bar")
                || spans.iter().any(|(t, _)| t.contains('\t')))
            .then(|| serde_json::to_string(&p.format.tabs).unwrap());
            RunningLine { css, spans, tabs }
        })
        .collect()
}

// Chromium margin boxes allow just one style per box. Draw rich bands on
// the same physical sheets as full-bleed artwork, outside the body flow.
fn running_html(edge: usize, lines: &[RunningLine], position: &str) -> String {
    let side = if edge == 0 { "top" } else { "bottom" };
    let y = if edge == 0 {
        "0"
    } else {
        "calc(var(--writer-page-height) - var(--writer-margin-bottom))"
    };
    let mut html = format!(
        r#"<div style="position:absolute;top:{y};height:var(--writer-margin-{side});left:var(--writer-margin-left);right:var(--writer-margin-right);display:flex;flex-direction:column;justify-content:center;font:9pt/1.15 Arial,'Office CJK',sans-serif;color:#475569;white-space:pre-wrap;{position}">"#
    );
    for line in lines {
        write!(html, r#"<div style="{}""#, escape(&line.css)).unwrap();
        if let Some(tabs) = &line.tabs {
            write!(html, r#" data-writer-tabs="{}""#, escape(tabs)).unwrap();
        }
        html.push('>');
        for (value, css) in &line.spans {
            write!(
                html,
                r#"<span style="{}">{}</span>"#,
                escape(css),
                escape(value)
            )
            .unwrap();
        }
        html.push_str("</div>");
    }
    html.push_str("</div>");
    html
}

// A logical section may begin at either a page container or a grid track.
pub(super) const SECTION: &str = "<!--writer-section-->";
pub(super) const COLUMN_END: &str = "<!--writer-column-end-->";

// Keep the marker on the first line of the field, including at a page
// boundary. Only the disposable measurement pass gets a link annotation.
pub(super) const FIELD: &str = "<!--writer-field-->";

pub(super) const WRAP: &str = "<!--writer-wrap-->";

enum Location {
    Field(usize),
    Wrap,
}

#[derive(PartialEq, Eq)]
pub(super) struct BodyPages<'a> {
    pub total: usize,
    pub track_sequences: bool,
    pub locations: Vec<PageCounters<'a>>,
    pub wrap_pages: Vec<bool>,
}

impl BodyPages<'_> {
    pub fn evaluate(
        &self,
        doc: &WriterDocument,
    ) -> Result<(Vec<String>, Option<SequenceIndex>), String> {
        let mut locations = self.locations.iter();
        doc.evaluate_fields(self.track_sequences, |field| {
            if field.needs_location(self.track_sequences)
                && let Some(counters) = locations.next()
            {
                return *counters;
            }
            PageCounters {
                page: 1,
                section: 1,
                total: self.total,
                symbols: doc.professional.field_symbols,
                ..Default::default()
            }
        })
    }

    pub fn seed(track_sequences: bool) -> Self {
        Self {
            track_sequences,
            total: 1,
            locations: Vec::new(),
            wrap_pages: Vec::new(),
        }
    }
}

struct Pagination<'a> {
    layout: PrintDocument,
    placed: Option<(PaperLayers<'a>, placement::Resolved)>,
    spans: Vec<SectionPageSpan>,
    sequences: Option<SequenceIndex>,
    labels: Vec<String>,
}

/// HTML freezes field values from the same physical layout as PDF. It needs
/// neither a final PDF nor the running-text and artwork layers.
pub fn bind_page_fields(
    doc: WriterDocument,
    origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<WriterDocument, String> {
    let needs = pagination::measurements(&doc);
    if !needs.fields {
        return doc.bind_body_fields();
    }
    let labels = paginate(&doc, &mut LayoutPlan::new(&doc), needs, origins, print)?.labels;
    doc.bind_field_values(labels)
}

#[derive(Default, serde::Serialize)]
pub struct NotePreview {
    fields: std::collections::BTreeMap<uuid::Uuid, Vec<String>>,
    pictures: std::collections::BTreeMap<String, placement::NoteBox>,
}

/// Read-only results for note popups. Use paragraph identity and field
/// order, since accepting revisions can coalesce adjacent text runs.
pub fn note_preview(
    doc: &WriterDocument,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<NotePreview, String> {
    let mut drawings = false;
    let mut spans = Vec::new();
    let mut index = 0;
    for (kind, blocks) in doc.field_stories() {
        WriterDocument::visit_paragraphs(blocks, &mut |id, _, runs| {
            let start = index;
            let mut physical = false;
            for field in runs.iter().filter_map(|r| r.field.as_deref()) {
                physical |= field.needs_pagination();
                index += 1;
            }
            if kind.is_some() {
                drawings |= runs
                    .iter()
                    .any(|r| r.picture.as_ref().is_some_and(|p| p.note_on_paper()));
            }
            if kind.is_some() && physical {
                spans.push((id, start..index));
            }
        });
    }
    let mut results = NotePreview::default();
    if spans.is_empty() && !drawings {
        return Ok(results);
    }
    let Pagination {
        layout,
        placed,
        mut labels,
        ..
    } = paginate(
        doc,
        &mut LayoutPlan::new(doc),
        pagination::measurements(doc),
        &mut origins,
        &mut print,
    )?;
    if let Some((_, resolved)) = placed {
        results.pictures = resolved.notes;
    } else if drawings {
        let (_, resolved) =
            locate_drawings(doc, &layout.html, &mut PaperLayers::new(), origins, print)?;
        results.pictures = resolved.notes;
    }
    if labels.len() != index {
        return Err("Writer field count changed during pagination".into());
    }
    for (id, range) in spans {
        let id = id.ok_or("Missing note field paragraph")?;
        let values = labels[range].iter_mut().map(std::mem::take).collect();
        if results.fields.insert(id, values).is_some() {
            return Err("Duplicate note field paragraph".into());
        }
    }
    Ok(results)
}

fn paginate<'a>(
    doc: &'a WriterDocument,
    plan: &mut LayoutPlan<'a>,
    needs: pagination::Measurements,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Pagination<'a>, String> {
    // Moving a drawing changes the lines around it, and can even move
    // the drawing's anchor to a different sheet. Resolve all exclusions
    // together, including those in bottom-aligned notes.
    let mut seen = Vec::new();
    // Keep the last counters within this request. A new drawing pass
    // must still remeasure every location and validate the emitted labels.
    let p = &doc.professional;
    let track_sequences = std::iter::once(&p.first_section)
        .chain(p.sections.iter().map(|s| &s.layout))
        .any(SectionLayout::uses_body_sequences);
    let mut fields = BodyPages::seed(track_sequences);
    let mut hint = None;
    for _ in 0..8 {
        let mut result = paginate_text(
            doc,
            plan,
            needs,
            &mut fields,
            &mut hint,
            &mut origins,
            &mut print,
        )?;
        if !result.layout.html.contains(placement::WRAPPED) {
            return Ok(result);
        }
        let mut layers = PaperLayers::new();
        let (layout, resolved) = locate_drawings(
            doc,
            &result.layout.html,
            &mut layers,
            &mut origins,
            &mut print,
        )?;
        if resolved.wraps.is_empty() {
            return Err("Missing Writer drawing exclusions".into());
        }
        if resolved.wraps == plan.exclusions {
            // Reuse the exact pass that established convergence. Running
            // parts still need the original markers for their final layout.
            if result.spans.is_empty() {
                result.layout.html = layout.into_owned();
            }
            result.placed = Some((layers, resolved));
            return Ok(result);
        }
        if seen.contains(&resolved.wraps) {
            break;
        }
        seen.push(std::mem::replace(&mut plan.exclusions, resolved.wraps));
    }
    Err("Writer drawing layout did not stabilize".into())
}

fn paginate_text<'a>(
    doc: &'a WriterDocument,
    plan: &LayoutPlan<'a>,
    needs: pagination::Measurements,
    fields: &mut BodyPages<'a>,
    hint: &mut Option<pagination::TailBreak>,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Pagination<'a>, String> {
    let measure_body = needs.fields || (needs.wrap && plan.pictures != PictureFlow::Paper);
    let p = &doc.professional;
    let track_sequences = fields.track_sequences;
    let advanced = plan.shared
        || track_sequences
        || measure_body
        || p.even_and_odd_headers
        || std::iter::once(&p.first_section)
            .chain(p.sections.iter().map(|s| &s.layout))
            .any(|s| {
                (plan.note_overhang && (s.header.is_some() || s.footer.is_some()))
                    || s.different_first_page
                    || s.page_number_start.is_some()
                    || s.page_number_format.is_some()
                    || matches!(s.break_kind.as_deref(), Some("oddPage" | "evenPage"))
                    || [&s.header, &s.footer].into_iter().flatten().any(|line| {
                        line.plain().is_none_or(|p| {
                            p.runs.iter().any(|run| {
                                matches!(
                                    &run.value,
                                    FieldRun::If(_)
                                        | FieldRun::Reference { .. }
                                        | FieldRun::Formula { .. }
                                        | FieldRun::Field {
                                            kind: PageField::SectionPages,
                                            ..
                                        }
                                        | FieldRun::Field {
                                            format: Some(_),
                                            ..
                                        }
                                )
                            })
                        })
                    })
            });
    // A wider field can move itself or a later field without changing
    // the total. Recheck every location-dependent counter on every pass.
    let sections = &plan.sections;
    let mut seen = Vec::new();
    let mut packed_notes = pagination::Notes::default();
    let (mut labels, mut sequences) = fields.evaluate(doc)?;
    loop {
        if seen.len() == 8 || seen.contains(fields) {
            return Err("Writer body field pagination did not stabilize".into());
        }
        let (spans, measured, layout) = if (needs.notes || labels.len() >= 128)
            && let Some((locations, total)) = pagination::packed_pages(
                doc,
                plan,
                fields,
                &labels,
                &mut packed_notes,
                &mut origins,
                &mut print,
            )? {
            let start = PageProbe {
                pages: total,
                ..Default::default()
            };
            let spans = page_spans(doc, sections, &[start], &[])?;
            let measured = BodyPages {
                total,
                track_sequences,
                wrap_pages: Vec::new(),
                locations: locations
                    .into_iter()
                    .map(|offset| {
                        spans[0].counters(offset, &p.first_section, total, p.field_symbols)
                    })
                    .collect(),
            };
            (spans, measured, None)
        } else {
            let mut notes = needs
                .notes
                .then(|| {
                    pagination::measure(doc, hint, plan, fields, &labels, &mut origins, &mut print)
                })
                .transpose()?;
            let layout = render_layout(doc, plan, notes.as_mut(), advanced, fields, &labels)?;
            if !advanced {
                return Ok(Pagination {
                    placed: None,
                    layout,
                    spans: vec![],
                    sequences,
                    labels,
                });
            }
            let (spans, measured) = measure_sections(
                doc,
                plan,
                track_sequences,
                &layout,
                &mut origins,
                &mut print,
            )?;
            (spans, measured, Some(layout))
        };
        // A change of side can reflow floats even if the text is identical.
        // Moving a field without changing its output only updates running
        // sequences. The measured layout already has the right text.
        if (measure_body || track_sequences) && *fields != measured {
            let same_side = fields.wrap_pages == measured.wrap_pages;
            seen.push(std::mem::replace(fields, measured));
            let (values, index) = fields.evaluate(doc)?;
            sequences = index;
            if !same_side || values != labels {
                labels = values;
                *hint = None;
                continue;
            }
        }
        let layout = match layout {
            Some(layout) => layout,
            None => render_layout(
                doc,
                plan,
                Some(&mut packed_notes),
                advanced,
                fields,
                &labels,
            )?,
        };
        return Ok(Pagination {
            placed: None,
            layout,
            spans: if advanced { spans } else { Vec::new() },
            sequences,
            labels,
        });
    }
}

fn measure_sections<'a>(
    doc: &'a WriterDocument,
    plan: &LayoutPlan<'a>,
    track_sequences: bool,
    layout: &PrintDocument,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<(Vec<SectionPageSpan>, BodyPages<'a>), String> {
    let p = &doc.professional;
    let sections = &plan.sections;
    let prefix = format!("https://writer.invalid/{}/", uuid::Uuid::new_v4());
    let mut parts = layout.html.split(SECTION);
    let head = parts.next().unwrap();
    let mut probe = head.to_owned();
    let section_count = sections.len() + 1;
    let boundaries = section_count + if plan.shared { sections.len() } else { 0 };
    let mut owners = Vec::new();
    let mark = |html: &mut String, kind: &str, id: usize, origin: &str| {
        write!(
                html,
                r#"<a href="{prefix}{kind}{id}" style="position:absolute;{origin}width:1pt;height:1pt"></a>"#
            )
            .unwrap();
    };
    for (i, part) in parts.enumerate() {
        let (attrs, rest) = part.split_once('>').ok_or("Missing Writer section")?;
        write!(probe, "{SECTION}{attrs}>").unwrap();
        if plan.shared {
            mark(&mut probe, "", i, "top:0;left:0;");
        } else {
            mark(&mut probe, "", i, "");
        }
        let measured;
        let rest = if plan.shared && i < sections.len() {
            let mut end = String::new();
            mark(&mut end, "", section_count + i, "bottom:0;left:0;");
            measured = rest.replacen(COLUMN_END, &end, 1);
            measured.as_str()
        } else {
            rest
        };
        let mut runs = rest.split(FIELD);
        probe.push_str(runs.next().unwrap());
        for run in runs {
            let (location, origin) = if run.starts_with(WRAP) {
                (Location::Wrap, "left:0;top:0;")
            } else {
                let (id, _) = run
                    .strip_prefix("<!--field:")
                    .and_then(|s| s.split_once("-->"))
                    .ok_or("Missing field position")?;
                (
                    Location::Field(id.parse().map_err(|_| "Invalid field position")?),
                    "",
                )
            };
            mark(&mut probe, "source/", boundaries + owners.len(), origin);
            owners.push((i, location));
            probe.push_str(run);
        }
    }
    let bytes = print(&probe)?;
    drop(probe);
    let positions = origins(&bytes, &prefix, boundaries + owners.len())?.positions;
    drop(bytes);
    if positions.len() != boundaries + owners.len() {
        return Err("Incomplete Writer section measurements".into());
    }
    let (markers, locations) = positions.split_at(boundaries);
    let (starts, ends) = markers.split_at(section_count);
    let spans = page_spans(doc, sections, starts, ends)?;
    let total = spans.last().unwrap().last_page();
    let mut measured = BodyPages {
        track_sequences,
        total,
        locations: Vec::with_capacity(locations.len()),
        wrap_pages: Vec::new(),
    };
    let mut counters_by_slot = std::collections::BTreeMap::new();
    for (position, (i, location)) in locations.iter().zip(owners) {
        let span = spans[i];
        let offset = position
            .page
            .checked_sub(starts[i].page)
            .filter(|&n| n < span.count && position.pages == starts[i].pages)
            .ok_or("Writer field outside its section")?;
        let section = if i == 0 {
            &p.first_section
        } else {
            &sections[i - 1].layout
        };
        let counters = span.counters(offset, section, total, p.field_symbols);
        match location {
            Location::Wrap => measured
                .wrap_pages
                .push(counters.physical.is_multiple_of(2)),
            Location::Field(id) => {
                if counters_by_slot.insert(id, counters).is_some() {
                    return Err("Duplicate field probe".into());
                }
            }
        }
    }
    for (i, (id, counters)) in counters_by_slot.into_iter().enumerate() {
        if i != id {
            return Err("Missing field probe".into());
        }
        measured.locations.push(counters);
    }
    Ok((spans, measured))
}

pub(super) fn finish(
    doc: &WriterDocument,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Printed, String> {
    let p = &doc.professional;
    let mut plan = LayoutPlan::new(doc);
    let Pagination {
        layout,
        placed,
        spans,
        sequences,
        ..
    } = paginate(
        doc,
        &mut plan,
        pagination::measurements(doc),
        &mut origins,
        &mut print,
    )?;
    let sections = &plan.sections;
    let Some(last) = spans.last() else {
        if let Some((layers, resolved)) = placed {
            return print_placed(doc, &layout.html, layers, &resolved.shifts, print);
        }
        return print_with_page_anchors(doc, &layout.html, origins, print);
    };
    drop(placed);
    let total = last.last_page();
    let mut parts = layout.html.split(SECTION);
    let head = parts.next().unwrap();
    let fonts = p
        .styles
        .as_deref()
        .map(|s| DocumentFonts::new(s.theme.clone(), s.font_charsets.clone()))
        .unwrap_or_default();
    let mut bands = RunningParts::default();
    let mut layers = PaperLayers::new();
    let mut budget = MAX_HTML_BYTES;
    let mut css = String::new();
    let mut body = String::new();
    for (i, (span, part)) in spans.into_iter().zip(parts).enumerate() {
        let (name, layout) = if i == 0 {
            ("writer_base".to_owned(), &p.first_section)
        } else {
            let s = sections[i - 1];
            if span.blank {
                let blank = format!("writer_blank_{i}");
                css.push_str(&page_css(&blank, &s.page_settings, false, None)?.2);
                write!(
                    body,
                    r#"<div style="page:{blank};break-before:page;height:1pt"></div>"#
                )
                .unwrap();
            }
            (format!("writer_section_{}", i - 1), &s.layout)
        };
        bands.advance(layout);
        let settings = if i == 0 {
            &doc.page_settings
        } else {
            &sections[i - 1].page_settings
        };
        let counters = PageCounters {
            sequences: sequences.as_ref(),
            ..span.counters(0, layout, total, p.field_symbols)
        };
        for offset in span.owned_offsets() {
            let number = span.number + offset as u64;
            let pair = bands.page(
                layout.different_first_page && offset == 0,
                p.even_and_odd_headers,
                number,
            );
            for (edge, part) in pair.into_iter().enumerate() {
                let Some(part) = part.filter(|p| plan.shared || p.plain().is_none()) else {
                    continue;
                };
                let lines = running_lines(
                    &fonts,
                    part,
                    edge,
                    PageCounters {
                        page: number,
                        physical: span.page + offset,
                        ..counters
                    },
                );
                if lines
                    .iter()
                    .all(|l| l.tabs.is_none() && l.spans.iter().all(|(s, _)| s.is_empty()))
                {
                    continue;
                }
                let frame = running_html(edge, &lines, &layout.running_position(edge));
                budget = budget
                    .checked_sub(frame.len())
                    .ok_or("Writer running text exceeds the rendering budget")?;
                layers
                    .entry((span.page - 1 + offset, false))
                    .or_insert((settings, String::new()))
                    .1
                    .push_str(&frame);
            }
        }
        // Continuous sections share one named CSS page. Render their bands
        // in the physical artwork layer so each sheet gets exactly one pair.
        if !plan.shared {
            write_bands(&bands, &mut css, &name, span, layout, p, counters)?;
        }
        body.push_str(SECTION);
        body.push_str(part);
    }
    let mut html = head.replacen("</style>", &format!("{css}</style>"), 1);
    if html.len() + body.len() > MAX_HTML_BYTES {
        return Err("Writer pages exceed the rendering budget".into());
    }
    html.push_str(&body);
    drop(body);
    drop(layout);
    print_with_layers(doc, &html, layers, origins, print)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_snapshot_follows_reflow_without_printing_final_artwork() {
        let mut doc = WriterDocument::default();
        doc.professional.first_section.page_number_start = Some(7);
        doc.add_paragraph("before");
        for kind in [
            PageField::Page,
            PageField::SectionPages,
            PageField::NumPages,
        ] {
            doc.add_paragraph(OBJECT);
            let Some(Block::Paragraph(p)) = doc.body.last_mut() else {
                unreachable!()
            };
            p.runs[0].field = Some(Box::new(FieldRun::Field {
                kind,
                format: (kind == PageField::Page).then(|| PageFormat::Picture("000".into())),
            }));
        }
        let mut passes = 0;
        let bound = bind_page_fields(
            doc.clone(),
            |_, _, count| {
                assert_eq!(count, 3);
                passes += 1;
                // Two pages throughout. Only the first field moves on the second pass.
                Ok([0, usize::from(passes > 1), 1]
                    .map(|page| PageProbe {
                        page,
                        pages: 2,
                        ..Default::default()
                    })
                    .to_vec()
                    .into())
            },
            |html| {
                assert!(!html.contains(OBJECT));
                Ok(vec![])
            },
        )
        .unwrap();
        assert_eq!(passes, 3);
        let mut values = Vec::new();
        WriterDocument::visit_body_runs(&bound.body, &mut |r| {
            assert!(r.field.is_none());
            values.push(r.text.as_str());
        });
        assert_eq!(values, ["before", "008", "2", "2"]);
        let mut page = 0;
        let result = bind_page_fields(
            doc,
            |_, _, _| {
                page ^= 1;
                Ok([0, page, 1]
                    .map(|page| PageProbe {
                        page,
                        pages: 2,
                        ..Default::default()
                    })
                    .to_vec()
                    .into())
            },
            |_| Ok(vec![]),
        );
        assert!(result.unwrap_err().contains("did not stabilize"));
    }

    #[test]
    fn physical_parity_is_independent_of_displayed_number() {
        let mut doc = WriterDocument::default();
        doc.professional.first_section.page_number_start = Some(0);
        for word in ["Part 1", "Part 2", "Part 3"] {
            doc.add_paragraph(word);
        }
        for (start_block, kind) in [(1, "oddPage"), (2, "evenPage")] {
            doc.professional.sections.push(DocumentSection {
                start_block,
                page_settings: Default::default(),
                layout: SectionLayout {
                    break_kind: Some(kind.into()),
                    ..Default::default()
                },
            });
        }
        let sections = doc.ordered_sections();
        let probe = |page| PageProbe {
            page,
            pages: 6,
            ..Default::default()
        };
        let starts = [probe(0), probe(1), probe(3)];
        let spans = page_spans(&doc, &sections, &starts, &[]).unwrap();
        assert_eq!(
            spans
                .iter()
                .map(|s| (s.page, s.number, s.count, s.blank))
                .collect::<Vec<_>>(),
            [(1, 0, 1, false), (3, 2, 2, true), (6, 5, 3, true)]
        );
        assert!(page_spans(&doc, &sections, &starts[..2], &[]).is_err());
        assert!(page_spans(&doc, &sections, &[probe(0), probe(0), probe(2)], &[]).is_err());
        assert!(page_spans(&doc, &sections, &[probe(0), probe(1), probe(6)], &[]).is_err());
    }

    #[test]
    fn continuous_sections_count_shared_pages_once_in_the_document() {
        let first = SectionLayout::default();
        let next = SectionLayout {
            break_kind: Some("continuous".into()),
            ..Default::default()
        };
        let restart = SectionLayout {
            page_number_start: Some(7),
            ..next.clone()
        };
        let even = SectionLayout {
            break_kind: Some("evenPage".into()),
            ..Default::default()
        };
        let starts = [
            (0, &first, false),
            (0, &restart, true),
            (1, &next, true),
            (2, &even, false),
        ];
        let spans = section_page_spans(3, starts.into_iter(), 4).unwrap();
        assert_eq!(
            spans
                .iter()
                .map(|s| (s.page, s.number, s.count, s.owned_offsets().len()))
                .collect::<Vec<_>>(),
            [(1, 1, 1, 1), (1, 7, 2, 1), (2, 8, 1, 0), (4, 10, 1, 1)]
        );
        assert_eq!(spans.last().unwrap().last_page(), 4);
        assert!(section_page_spans(3, starts.into_iter(), 3).is_none());
        assert!(section_page_spans(1, [(0, &first, true)].into_iter(), 3).is_none());
        assert!(
            section_page_spans(1, [(0, &first, false), (0, &even, true)].into_iter(), 3).is_none()
        );
        let overflow =
            section_page_spans(2, [(0, &first, false), (1, &next, false)].into_iter(), 2).unwrap();
        assert_eq!(overflow[0].count, 1);
        assert_eq!(overflow[1].owned_offsets(), 0..1);
    }

    #[test]
    fn body_counts_reflow_until_stable_and_fail_on_a_cycle() {
        let mut doc = WriterDocument::default();
        doc.add_paragraph(OBJECT);
        let Block::Paragraph(p) = &mut doc.body[0] else {
            unreachable!()
        };
        p.runs[0].field = Some(Box::new(FieldRun::Field {
            kind: PageField::NumPages,
            format: Some(PageFormat::Picture("000".into())),
        }));
        for (measurements, succeeds) in [(vec![9, 10, 10], true), (vec![9, 10, 9], false)] {
            let mut counts = measurements.into_iter();
            let mut prints = Vec::new();
            let result = finish(
                &doc,
                |_, _, n| {
                    assert_eq!(n, 1);
                    Ok(vec![PageProbe {
                        pages: counts.next().unwrap(),
                        ..Default::default()
                    }]
                    .into())
                },
                |html| {
                    prints.push(html.to_owned());
                    Ok(vec![1])
                },
            );
            assert!(prints[0].contains(">001<"));
            assert!(prints[1].contains(">009<"));
            assert!(prints[2].contains(">010<"));
            assert_eq!(counts.len(), 0);
            if succeeds {
                result.unwrap();
                assert_eq!(prints.len(), 4);
                assert!(prints[3].contains(">010<") && !prints[3].contains("writer.invalid"));
            } else {
                assert!(result.unwrap_err().contains("did not stabilize"));
                assert_eq!(prints.len(), 3);
            }
        }
    }

    #[test]
    fn drawing_pass_rechecks_page_values_but_ignores_an_unused_total() {
        let mut doc = WriterDocument::default();
        doc.add_paragraph(OBJECT);
        let Block::Paragraph(p) = &mut doc.body[0] else {
            unreachable!()
        };
        p.runs[0].field = Some(Box::new(FieldRun::Field {
            kind: PageField::Page,
            format: None,
        }));
        let mut fields = BodyPages::seed(false);
        for (pages, page, expected) in [
            (2, 1, &["1", "2"][..]),
            (3, 1, &["2"][..]),
            (3, 2, &["2", "3"][..]),
        ] {
            let mut printed = expected.iter();
            let result = paginate_text(
                &doc,
                &LayoutPlan::new(&doc),
                pagination::measurements(&doc),
                &mut fields,
                &mut None,
                |_, _, n| {
                    assert_eq!(n, 2);
                    Ok([0, page]
                        .map(|page| PageProbe {
                            page,
                            pages,
                            ..Default::default()
                        })
                        .to_vec()
                        .into())
                },
                |html| {
                    assert!(html.contains(&format!(">{}<", printed.next().unwrap())));
                    Ok(vec![])
                },
            )
            .unwrap();
            assert_eq!(printed.len(), 0);
            assert_eq!(result.labels, [*expected.last().unwrap()]);
            assert_eq!(fields.total, pages);
        }
    }

    #[test]
    fn body_page_remeasures_at_constant_total_and_rejects_bad_positions() {
        let mut doc = WriterDocument::default();
        doc.add_paragraph(OBJECT);
        doc.professional.first_section.page_number_start = Some(7);
        let Block::Paragraph(p) = &mut doc.body[0] else {
            unreachable!()
        };
        p.runs[0].field = Some(Box::new(FieldRun::Field {
            kind: PageField::Page,
            format: None,
        }));
        for (positions, error) in [
            (vec![0, 1, 1], None),
            (vec![0, 1, 0], Some("did not stabilize")),
            (vec![2], Some("outside its section")),
        ] {
            let mut positions = positions.into_iter();
            let mut prints = Vec::new();
            let result = finish(
                &doc,
                |_, _, n| {
                    assert_eq!(n, 2);
                    let start = PageProbe {
                        pages: 2,
                        ..Default::default()
                    };
                    Ok(vec![
                        start,
                        PageProbe {
                            page: positions.next().unwrap(),
                            ..start
                        },
                    ]
                    .into())
                },
                |html| {
                    prints.push(html.to_owned());
                    Ok(vec![1])
                },
            );
            assert_eq!(positions.len(), 0);
            if let Some(message) = error {
                assert!(result.unwrap_err().contains(message));
                assert!(prints.iter().all(|html| html.contains("writer.invalid")));
            } else {
                result.unwrap();
                assert_eq!(prints.len(), 4);
                for (html, value) in prints.iter().zip([1, 7, 8, 8]) {
                    assert!(html.contains(&format!(">{value}<")));
                }
                assert!(!prints[3].contains("writer.invalid"));
            }
        }
    }

    #[test]
    fn section_probe_is_never_returned_when_measurement_fails() {
        let mut doc = WriterDocument::default();
        doc.add_paragraph("Start");
        doc.professional.first_section.different_first_page = true;
        let mut prints = 0;
        let error = finish(
            &doc,
            |_, _, _| Ok(PageProbes::default()),
            |html| {
                prints += 1;
                assert!(html.contains("writer.invalid"));
                Ok(vec![9])
            },
        )
        .unwrap_err();
        assert!(error.contains("Incomplete Writer section"));
        assert_eq!(prints, 1);
    }
}
