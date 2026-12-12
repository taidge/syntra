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
#[wasm_bindgen(module = "/src/pages/writer-surface.js")]
extern "C" {
    #[wasm_bindgen(js_name = createWriterSurface)]
    fn create_surface(
        selector: &str,
        changed: &js_sys::Function,
        patch: &js_sys::Function,
        measure: &js_sys::Function,
    ) -> JsValue;
    #[wasm_bindgen(js_name = updateWriterSurface)]
    fn update_surface(handle: &JsValue, document: &str, enabled: bool, generation: u32);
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
            let handle = create_surface(
                &format!(".{identity}"),
                callback.as_ref().unchecked_ref(),
                patch.as_ref().unchecked_ref(),
                measure.as_ref().unchecked_ref(),
            );
            controller.revise(|value| {
                *value = Some(WriterController {
                    handle: handle.clone(),
                })
            });
            let updating = handle.clone();
            scope.effect(move || {
                let epoch = generation.get();
                let enabled = loaded.get();
                let serialized = content.with_untracked(Value::to_string);
                update_surface(&updating, &serialized, enabled, epoch)
            });
            let _ = scope.on_cleanup(move || {
                destroy_surface(&handle);
                let _ = controller.try_revise(|value| *value = None);
                drop((callback, patch, measure));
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
