//! Browser-owned Writer surface. The canonical document remains the save model;
//! DOM editing never goes through the deliberately smaller Sapid RichDocument.
use super::document_editor::EditorSession;
use glory::prelude::*;
use serde_json::{Value, json};
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};

// Resolve one render batch with the same twip rounding and baseline offsets
// as PDF. The browser supplies font descriptors, never paragraph text.
#[cfg(any(test, target_arch = "wasm32"))]
fn measure_lines(payload: &str) -> String {
    use syntra_doc_engine::writer::{
        FontMetrics, ParagraphFormat, Spacing, TextRun, office_line_box, office_run_offset,
    };

    #[derive(serde::Deserialize)]
    struct Paragraph {
        runs: Vec<TextRun>,
        spacing: Spacing,
        format: ParagraphFormat,
        marker: Option<TextRun>,
    }
    #[derive(serde::Deserialize)]
    struct Request {
        metrics: std::collections::BTreeMap<String, FontMetrics>,
        paragraphs: Vec<Paragraph>,
    }
    if let Some(data) = payload.strip_prefix("running:") {
        use syntra_doc_engine::writer::{
            Block, DocumentBookmark, DocumentFonts, FieldSymbols, ListLevel, RunningParts,
            SectionLayout, WriterDocument, WriterStyles, section_page_spans,
        };
        type Sections = Vec<(usize, SectionLayout, bool)>;
        let Ok((total, alternate, sections, styles, symbols, positions, (bookmarks, series), body)) =
            serde_json::from_str::<(
                usize,
                bool,
                Sections,
                WriterStyles,
                FieldSymbols,
                Vec<(usize, usize)>,
                (Vec<DocumentBookmark>, Vec<Vec<ListLevel>>),
                Vec<Block>,
            )>(data)
        else {
            return "[]".into();
        };
        let Some(spans) = section_page_spans(
            total,
            sections
                .iter()
                .map(|(start, layout, shared)| (*start, layout, *shared)),
            500,
        ) else {
            return "[]".into();
        };
        let total = spans.last().unwrap().last_page();
        let fonts = DocumentFonts::new(styles.theme, styles.font_charsets);
        let mut parts = RunningParts::default();
        let mut budget = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;
        let mut pages = Vec::with_capacity(total);
        let track = sections.iter().any(|(_, s, _)| s.uses_body_sequences());
        let Some(positions) = positions
            .into_iter()
            .map(|(owner, page)| {
                let (start, layout, _) = sections.get(owner)?;
                let span = spans[owner];
                let offset = page.checked_sub(*start).filter(|&n| n < span.count)?;
                Some(span.counters(offset, layout, total, symbols))
            })
            .collect::<Option<Vec<_>>>()
        else {
            return "[]".into();
        };
        let mut doc = WriterDocument {
            body,
            ..Default::default()
        };
        doc.professional.bookmarks = bookmarks;
        doc.professional.list_series = series;
        let expected = positions.len();
        let mut positions = positions.into_iter();
        let mut physical = Vec::new();
        let Ok((values, index)) = doc.evaluate_fields(track, |field| {
            if field.needs_pagination() {
                physical.push(expected - positions.len());
            }
            positions.next().unwrap_or_default()
        }) else {
            return "[]".into();
        };
        if values.len() != expected {
            return "[]".into();
        }
        for ((_, layout, _), span) in sections.iter().zip(spans) {
            parts.advance(layout);
            if span.blank {
                pages.push(None);
            }
            for offset in span.owned_offsets() {
                let mut counters = span.counters(offset, layout, total, symbols);
                counters.sequences = index.as_ref();
                let lines = parts.page(
                    layout.different_first_page && offset == 0,
                    alternate,
                    counters.page,
                );
                let rendered = [0, 1].map(|edge| {
                    lines[edge].map(|part| {
                        let paragraphs = syntra_print::running_lines(&fonts, part, edge, counters);
                        for p in &paragraphs {
                            budget = budget.saturating_sub(
                                p.css.len() + p.tabs.as_ref().map_or(0, String::len),
                            );
                            for (text, css) in &p.spans {
                                budget = budget.saturating_sub(text.len() + css.len() + 1);
                            }
                        }
                        (layout.running_position(edge), paragraphs)
                    })
                });
                if budget == 0 {
                    return "[]".into();
                }
                pages.push(Some(rendered));
            }
        }
        return serde_json::to_string(&(pages, values, physical)).unwrap_or_default();
    }
    if let Some(notes) = payload.strip_prefix("notes:") {
        use syntra_doc_engine::writer::{NoteKind, NoteLabels, NoteSettings};
        type Marker = (usize, usize, NoteKind, Option<String>);
        let Ok((settings, markers)) =
            serde_json::from_str::<(Vec<NoteSettings>, Vec<Marker>)>(notes)
        else {
            return "[]".into();
        };
        let mut labels = NoteLabels::default();
        let mut values = Vec::with_capacity(markers.len());
        for (section, page, kind, language) in markers {
            let Some(rules) = settings.get(section) else {
                return "[]".into();
            };
            values.push(labels.next(kind, section, page, rules, language.as_deref()));
        }
        return serde_json::to_string(&values).unwrap_or_default();
    }
    if let Some(data) = payload.strip_prefix("tables:") {
        let Ok(tables) = serde_json::from_str::<Vec<syntra_doc_engine::writer::Table>>(data) else {
            return "[]".into();
        };
        return serde_json::to_string(
            &tables
                .iter()
                .map(|table| {
                    (
                        syntra_print::writer_table_geometry(table),
                        syntra_print::writer_table_borders(table),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
    if let Some(data) = payload.strip_prefix("markers:") {
        use syntra_doc_engine::writer::{ListItemLayout, ListLevel};
        type Markers = (Vec<Vec<ListLevel>>, Option<u32>, bool, Vec<ListItemLayout>);
        let Ok((list_series, default_tab_twips, ignore_numbering_indent, items)) =
            serde_json::from_str::<Markers>(data)
        else {
            return "[]".into();
        };
        let layout = syntra_doc_engine::writer::ProfessionalLayout {
            list_series,
            default_tab_twips,
            ignore_numbering_indent,
            ..Default::default()
        };
        let styles: Vec<_> = items.iter().map(|item| item.label_style(&layout)).collect();
        return serde_json::to_string(&styles).unwrap_or_else(|_| "[]".into());
    }
    if let Some(input) = payload.strip_prefix("column-plan:") {
        use syntra_doc_engine::writer::{ColumnPlan, TextColumns};
        type Section = (usize, Option<TextColumns>, bool, Vec<(usize, bool)>);
        let Ok(sections) = serde_json::from_str::<Vec<Section>>(input) else {
            return "null".into();
        };
        let plan = ColumnPlan::build(sections.iter().map(|(start, columns, next, breaks)| {
            (*start, columns.as_ref(), *next, breaks.iter().copied())
        }));
        return serde_json::to_string(&plan).unwrap_or_default();
    }
    if let Some(columns) = payload.strip_prefix("columns:") {
        return serde_json::from_str::<(syntra_doc_engine::writer::TextColumns, usize)>(columns)
            .ok()
            .and_then(|(c, breaks)| c.flow(breaks).ok())
            .and_then(|flow| serde_json::to_string(&flow).ok())
            .unwrap_or_else(|| "null".into());
    }
    let note = payload.strip_prefix("note-pictures:");
    let payload = note.unwrap_or(payload);
    if payload.starts_with('[') {
        let Ok(pictures) = serde_json::from_str::<Vec<syntra_doc_engine::writer::Picture>>(payload)
        else {
            return "[]".into();
        };
        return serde_json::to_string(
            &pictures
                .iter()
                .map(|p| {
                    let css = if note.is_some() {
                        p.note_styles()
                    } else {
                        p.styles()
                    };
                    css.ok().map(|(frame, bitmap)| {
                        (
                            frame,
                            bitmap,
                            p.note_bounds(),
                            p.anchor.as_ref().is_some_and(|a| a.binding_wrap()),
                            note.is_some() && p.note_on_paper(),
                        )
                    })
                })
                .collect::<Vec<_>>(),
        )
        .expect("picture styles");
    }
    let Ok(Request {
        metrics,
        paragraphs,
    }) = serde_json::from_str(payload)
    else {
        return "[]".into();
    };
    let lines: Vec<_> = paragraphs
        .into_iter()
        .map(|mut p| {
            if let Some(marker) = &p.marker {
                p.runs.push(marker.clone());
            }
            let line = office_line_box(&p.runs, p.spacing, Some(&p.format), &metrics)?;
            let marker = p.marker.unwrap_or_else(|| TextRun {
                font_family: Some(line.font_family.clone()),
                font_size: Some(line.font_size),
                ..Default::default()
            });
            let offsets: Vec<_> = p
                .runs
                .iter()
                .map(|run| office_run_offset(run, &line, &metrics))
                .collect();
            Some(
                json!({"family":line.font_family, "size":line.font_size, "line":line.line_height_pt,
                    "offsets":offsets, "marker":office_run_offset(&marker,&line,&metrics)}),
            )
        })
        .collect();
    serde_json::to_string(&lines).expect("line metrics")
}

#[cfg(target_arch = "wasm32")]
fn edit_table(payload: String) -> String {
    use syntra_doc_engine::writer::{Block, Table, table::Edit};
    #[derive(serde::Deserialize)]
    struct Input {
        table: Table,
        row: usize,
        cell: usize,
        command: Edit,
    }
    let Ok(Input {
        table,
        row,
        cell,
        command,
    }) = serde_json::from_str(&payload)
    else {
        return String::new();
    };
    table
        .edited(row, cell, command)
        .ok()
        .and_then(|result| serde_json::to_string(&Block::Table(result)).ok())
        .unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(module = "/src/pages/writer-surface.js")]
extern "C" {
    #[wasm_bindgen(js_name = createWriterSurface)]
    fn create_surface(
        selector: &str,
        changed: &js_sys::Function,
        patch: &js_sys::Function,
        measure: &js_sys::Function,
        layout_tabs: &JsValue,
        layout_columns: &JsValue,
        note_labels: &str,
        edit_table: &js_sys::Function,
        note_preview: &js_sys::Function,
    ) -> JsValue;
    #[wasm_bindgen(js_name = updateWriterSurface)]
    fn update_surface(
        handle: &JsValue,
        document: Option<&str>,
        enabled: bool,
        generation: u32,
        tracking: bool,
        version: i32,
    );
    #[wasm_bindgen(catch, js_name = formatWriterSurface)]
    fn format_surface(handle: &JsValue, format: &str) -> std::result::Result<(), JsValue>;
    #[wasm_bindgen(js_name = destroyWriterSurface)]
    fn destroy_surface(handle: &JsValue);
}

#[derive(Clone)]
pub(super) struct WriterController {
    #[cfg(target_arch = "wasm32")]
    handle: JsValue,
}

impl WriterController {
    pub(super) fn format(&self, format: sapid::RichFormat) -> std::result::Result<(), String> {
        format.validate().map_err(|error| error.to_string())?;
        let command = match format {
            sapid::RichFormat::Bold(value) => json!({"kind":"bold","value":value}),
            sapid::RichFormat::Italic(value) => json!({"kind":"italic","value":value}),
            sapid::RichFormat::Code(value) => json!({"kind":"code","value":value}),
            sapid::RichFormat::Link(value) => json!({"kind":"link","value":value}),
            sapid::RichFormat::Block(kind) => json!({"kind":"block","value":match kind {
                sapid::RichBlockKind::Heading(level) => format!("h{level}"),
                sapid::RichBlockKind::Quote => "blockquote".into(),
                sapid::RichBlockKind::Paragraph => "p".into(),
            }}),
        };
        self.apply(command)
    }

    pub(super) fn insert_page_break(&self) -> std::result::Result<(), String> {
        self.apply(json!({"kind":"page-break"}))
    }

    fn apply(&self, command: Value) -> std::result::Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            format_surface(&self.handle, &command.to_string())
                .map_err(|error| error.as_string().unwrap_or_else(|| format!("{error:?}")))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = command;
            Err("Writer editing requires a browser".into())
        }
    }
}

pub(super) fn writer_surface(
    _scope: &Scope,
    session: EditorSession,
    tracking: Cage<bool>,
    controller: Cage<Option<WriterController>>,
    on_change: Rc<dyn Fn(Value)>,
) -> impl Widget {
    widget(move |scope| {
        let identity = format!("writer-surface-{}", uuid::Uuid::new_v4().simple());
        #[cfg(target_arch = "wasm32")]
        {
            let changed = on_change.clone();
            let session = session.clone();
            let content = session.content;
            let loaded = session.loaded;
            let generation = session.writer_generation;
            let saved = session.clone();
            let preview = session.clone();
            let note_preview =
                Closure::<dyn Fn(i32) -> js_sys::Promise>::new(move |version: i32| {
                    let token = preview.token();
                    let path = format!(
                        "/documents/{}/note-preview?expected_version={version}",
                        preview.id
                    );
                    wasm_bindgen_futures::future_to_promise(async move {
                        let fields = crate::state::api_post::<Value, _>(&path, &(), &token)
                            .await
                            .map_err(|_| JsValue::NULL)?;
                        Ok(JsValue::from_str(&fields.to_string()))
                    })
                });
            let patch = Closure::<dyn Fn(String) -> bool>::new(move |payload: String| {
                !tracking.get_untracked()
                    && serde_json::from_str(&payload)
                        .is_ok_and(|input| session.edit_writer_run(input))
            });
            let measure =
                Closure::<dyn Fn(String) -> String>::new(|payload: String| measure_lines(&payload));
            let callback = Closure::<dyn FnMut(String, u32) -> u32>::new(
                move |payload: String, observed: u32| {
                    if observed != generation.get_untracked() {
                        return observed;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(&payload) else {
                        return observed;
                    };
                    let next = if let Some(text) = value["__writer_plain_text"]
                        .as_str()
                        .filter(|_| value.as_object().is_some_and(|object| object.len() == 1))
                    {
                        // Whole-surface replacement (including accessibility fill)
                        // retains native blocks and untouched run metadata.
                        content.with_untracked(|base| {
                            syntra_doc_engine::writer::writer_content_with_text(base, text)
                        })
                    } else {
                        value
                    };
                    changed(next);
                    // A second input can arrive before the reactive effect
                    // flushes. Acknowledge our own edit in this same JS turn.
                    generation.get_untracked()
                },
            );
            let table = Closure::<dyn Fn(String) -> String>::new(edit_table);
            let handle = create_surface(
                &format!(".{identity}"),
                callback.as_ref().unchecked_ref(),
                patch.as_ref().unchecked_ref(),
                measure.as_ref().unchecked_ref(),
                &syntra_print::writer_tabs(),
                &syntra_print::writer_columns(),
                &json!({
                    "footnote":crate::i18n::t("menu.insert.footnote"),
                    "endnote":crate::i18n::t("editor.writer.endnote"),
                    "edit":crate::i18n::t("editor.writer.edit_note"),
                    "tracking":crate::i18n::t("editor.track_changes"),
                    "tracked":crate::i18n::t("editor.writer.note_tracked"),
                    "stale":crate::i18n::t("editor.writer.note_stale"),
                    "row_before":crate::i18n::t("editor.calc.insert_row_above"),
                    "row_after":crate::i18n::t("editor.calc.insert_row_below"),
                    "delete_row":crate::i18n::t("editor.calc.delete_row"),
                    "column_before":crate::i18n::t("editor.calc.insert_col_left"),
                    "column_after":crate::i18n::t("editor.calc.insert_col_right"),
                    "delete_column":crate::i18n::t("editor.calc.delete_col"),
                    "merge":crate::i18n::t("editor.table.merge"),
                    "split":crate::i18n::t("editor.table.split"),
                    "opposite":crate::i18n::t("editor.table.opposite"),
                    "invalid":crate::i18n::t("editor.table.invalid"),
                    "apply":crate::i18n::t("common.apply"),
                    "cancel":crate::i18n::t("common.cancel"),
                })
                .to_string(),
                table.as_ref().unchecked_ref(),
                note_preview.as_ref().unchecked_ref(),
            );
            controller.revise(|value| {
                *value = Some(WriterController {
                    handle: handle.clone(),
                })
            });
            let updating = handle.clone();
            let rendered = std::cell::Cell::new(None);
            scope.effect(move || {
                let epoch = generation.get();
                let enabled = loaded.get();
                // Save acknowledgements update the preview version without
                // serializing the entire document or remounting the editing DOM.
                let key = (epoch, enabled);
                let serialized = (rendered.replace(Some(key)) != Some(key))
                    .then(|| content.with_untracked(Value::to_string));
                update_surface(
                    &updating,
                    serialized.as_deref(),
                    enabled,
                    epoch,
                    tracking.get(),
                    saved.saved_writer_version(),
                )
            });
            let _ = scope.on_cleanup(move || {
                destroy_surface(&handle);
                let _ = controller.try_revise(|value| *value = None);
                drop((callback, patch, measure, table, note_preview));
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (&session, tracking, controller, &on_change);
        view()
            .class(format!(
                "writer-body writer-content writer-surface {identity}"
            ))
            .name("Document body")
            .show_in(scope)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_labels(pages: &Value) -> Value {
        Value::Array(
            pages
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| {
                    if pair.is_null() {
                        return Value::Null;
                    }
                    Value::Array(
                        pair.as_array()
                            .unwrap()
                            .iter()
                            .map(|lines| {
                                if lines.is_null() {
                                    return Value::Null;
                                }
                                let line = &lines[1][0];
                                let text: String = line["spans"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .map(|r| r[0].as_str().unwrap())
                                    .collect();
                                let align = line["css"]
                                    .as_str()
                                    .unwrap()
                                    .split(';')
                                    .find_map(|rule| rule.strip_prefix("text-align:"))
                                    .unwrap();
                                json!([text, align])
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn parity_sheets_are_physical_pages_without_labels() {
        let sections = json!([3,false,[
            [0,{"header":{"paragraphs":[{"runs":[{"value":{"field":{"kind":"PAGE"}}},{"value":{"text":"/"}},{"value":{"field":{"kind":"NUMPAGES"}}},{"value":{"text":"-"}},{"value":{"field":{"kind":"SECTIONPAGES"}}}]}]}},false],
            [1,{"break_kind":"oddPage","page_number_start":6},false],
            [2,{"break_kind":"oddPage"},false]
        ],{},{},[],[[],[]],[]]);
        let render = |data: &Value| {
            serde_json::from_str::<Value>(&measure_lines(&format!("running:{data}"))).unwrap()
        };
        assert_eq!(
            page_labels(&render(&sections)[0]),
            json!([
                [["1/5-1", "left"], null],
                null,
                [["6/5-1", "left"], null],
                null,
                [["8/5-1", "left"], null]
            ])
        );
        let mut excessive = sections;
        excessive[0] = json!(500);
        assert_eq!(render(&excessive), json!([]));
    }

    #[test]
    fn body_fields_use_content_indices_and_include_parity_in_totals() {
        let data = json!([3,false,[
            [0,{},false],[1,{"break_kind":"oddPage","page_number_start":7,"page_number_format":"upperRoman"},false]
        ],{},{},[[0,0],[1,1],[1,2],[1,2]],[[],[]],[{"type":"Heading","id":"00000000-0000-0000-0000-000000000001","level":1,"runs":[
            {"text":"\u{fffc}","field":{"field":{"kind":"NUMPAGES","format":{"picture":"000"}}}},
            {"text":"\u{fffc}","field":{"field":{"kind":"SECTIONPAGES"}}},
            {"text":"\u{fffc}","field":{"field":{"kind":"PAGE"}}},
            {"text":"\u{fffc}","field":{"field":{"kind":"PAGE","format":{"general":"Arabic"}}}}
        ]}]]);
        let rendered: Value =
            serde_json::from_str(&measure_lines(&format!("running:{data}"))).unwrap();
        assert_eq!(rendered[1], json!(["004", "2", "VIII", "8"]));
    }

    #[test]
    fn running_parts_follow_measured_sections_and_restarts() {
        let sections = json!([4,true,[
            [0,{"page_number_start":7,"header":{"paragraphs":[{"runs":[{"value":{"text":"A"}},{"value":{"field":{"kind":"PAGE","format":{"general":"ROMAN"}}}}]}]},
                "even_footer":{"paragraphs":[{"runs":[{"value":{"field":{"kind":"SECTIONPAGES","format":{"picture":"00"}}}},{"value":{"text":"/"}},{"value":{"field":{"kind":"NUMPAGES"}}}]}]}},false],
            [1,{"page_number_start":11,"different_first_page":true,
                "first_header":{"paragraphs":[{"runs":[{"value":{"text":"B"}}],"format":{"alignment":"Right"}}]}},false]
        ],{},{},[],[[],[]],[]]);
        let pages: Value =
            serde_json::from_str(&measure_lines(&format!("running:{sections}"))).unwrap();
        assert_eq!(
            page_labels(&pages[0]),
            json!([
                [["AVII", "left"], null],
                [["B", "right"], null],
                [null, ["03/4", "center"]],
                [["AXIII", "left"], null]
            ])
        );
    }

    #[test]
    fn browser_line_batch_resolves_mixed_runs_and_keeps_per_paragraph_fallbacks() {
        let latin = json!({"text":"x","font_family":"Latin","font_size":12});
        let cjk = json!({"text":"x","font_family":"CJK","font_size":10});
        let paragraph = |runs: Value, format: Value| {
            json!({
                "runs":runs, "format":format, "spacing":{"before":0,"after":0,"line_height":1}
            })
        };
        let request = json!({
            "metrics":{
                "cjk":{"ascent":0.8,"descent":0.2,"cjk":true},
                "latin":{"ascent":0.75,"descent":0.25}
            },
            "paragraphs":[
                paragraph(json!([cjk,latin]),json!({})),
                paragraph(json!([latin]),json!({"line_height_pt":15})),
                paragraph(json!([{"text":"x","font_family":"absent"}]),json!({})),
                paragraph(json!([cjk]),json!({"line_height_at_least":true})),
            ]
        });
        let lines: Value = serde_json::from_str(&measure_lines(&request.to_string())).unwrap();
        assert_eq!(lines[0]["family"], "CJK");
        assert!((lines[0]["line"].as_f64().unwrap() - 13.15).abs() < 0.001);
        assert_eq!(lines[0]["offsets"].as_array().unwrap().len(), 2);
        assert_eq!(lines[0]["marker"], lines[0]["offsets"][0]);
        assert_eq!(lines[1]["line"], 15.0);
        assert!(lines[2].is_null() && lines[3].is_null());
    }
}
