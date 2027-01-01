//! Edit shared properties without rewriting unrelated slide content.
use super::*;
use syntra_doc_engine::slides::{Presentation, Slide, SlotGeometry};

#[path = "slide_text_controls.rs"]
pub(super) mod fonts;

pub(super) fn sync_geometry(page: &mut Value, slide: &Slide) {
    for (i, element) in slide.elements.iter().enumerate() {
        let SlideElement::TextBox(tb) = element else {
            continue;
        };
        let item = &mut page["elements"][i];
        if item["inherits_geometry"] != true {
            continue;
        }
        if !tb.inherits_geometry {
            if let Some(obj) = item.as_object_mut() {
                obj.remove("inherits_geometry");
            }
            continue;
        }
        let Ok(geometry) =
            serde_json::to_string(&tb.geometry()).and_then(|s| serde_json::from_str::<Value>(&s))
        else {
            return;
        };
        for field in ["x", "y", "width", "height", "rotation"] {
            if item[field].as_f64() != geometry[field].as_f64() {
                item[field] = geometry[field].clone();
            }
        }
        if tb.flip.is_none() {
            if let Some(obj) = item.as_object_mut() {
                obj.remove("flip");
            }
        } else {
            item["flip"] = json!(tb.flip);
        }
    }
}

fn update_slot(doc: &mut Value, id: u32, kind: &str, g: SlotGeometry) -> Result<(), String> {
    let mut deck = Presentation::deserialize(&*doc).map_err(|e| e.to_string())?;
    deck.set_master_geometry(id, kind, g)?;
    let slot = doc["masters"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|m| m["id"] == id)
        .and_then(|m| m["slots"].as_array_mut())
        .and_then(|slots| slots.iter_mut().find(|s| s["placeholder"]["kind"] == kind))
        .ok_or("Master slot no longer exists")?;
    slot["geometry"] = serde_json::from_str(&serde_json::to_string(&g).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    for (page, slide) in doc["slides"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(&deck.slides)
    {
        sync_geometry(page, slide);
    }
    Ok(())
}

fn field(label: String, draft: Cage<String>) -> impl Widget {
    col().fill((
        text().class("property-label").content(label.clone()),
        sapid::text_field()
            .theme(crate::components::ui::theme())
            .name(label)
            .value(draft)
            .on_value_change(move |value| draft.revise(|s| *s = value)),
    ))
}

const FIELDS: [&str; 4] = ["x", "y", "width", "height"];

/// Paths use stable IDs scoped by owner. A stale form must never write to a
/// replacement at the same index, or to a child moved to a different group.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
struct Drawing {
    layout: Option<u64>,
    path: Vec<uuid::Uuid>,
    label: String,
    bounds: [f64; 4],
    can_flip: bool,
}

fn drawing_fields(master: &Value, layout: &Value) -> Vec<Drawing> {
    fn visit(
        items: &Value,
        owner: Option<u64>,
        path: &mut Vec<uuid::Uuid>,
        prefix: &str,
        out: &mut Vec<Drawing>,
    ) {
        for (index, item) in items.as_array().into_iter().flatten().enumerate() {
            let Ok(id) = uuid::Uuid::deserialize(&item["id"]) else {
                continue;
            };
            path.push(id);
            let kind = item["type"].as_str().unwrap_or("Object");
            let label = format!("{prefix}{kind} {}", index + 1);
            let group = kind == "Group";
            let frame = if group {
                &item["transform"]["frame"]
            } else {
                item
            };
            if let [Some(x), Some(y), Some(w), Some(h)] = FIELDS.map(|f| frame[f].as_f64()) {
                out.push(Drawing {
                    layout: owner,
                    path: path.clone(),
                    label: label.clone(),
                    bounds: [x, y, w, h],
                    can_flip: kind != "Table",
                });
            }
            if group {
                visit(&item["elements"], owner, path, &format!("{label} / "), out);
            }
            path.pop();
        }
    }
    let mut out = vec![];
    visit(
        &master["decorations"],
        None,
        &mut vec![],
        "Master ",
        &mut out,
    );
    visit(
        &layout["decorations"],
        layout["id"].as_u64(),
        &mut vec![],
        "Layout ",
        &mut out,
    );
    out
}

#[derive(Clone, Copy)]
enum DrawingEdit {
    Bounds([f64; 4]),
    Rotate,
    FlipHorizontal,
    FlipVertical,
}

impl Drawing {
    fn key(&self) -> String {
        format!(
            "{}-{}",
            self.layout.unwrap_or_default(),
            self.path.last().unwrap()
        )
    }

    fn apply(&self, doc: &mut Value, master: u32, edit: DrawingEdit) -> Result<(), String> {
        let owner = doc["masters"]
            .as_array_mut()
            .and_then(|ms| ms.iter_mut().find(|m| m["id"] == master))
            .ok_or("Missing master")?;
        let layer = if let Some(layout) = self.layout {
            owner["layouts"]
                .as_array_mut()
                .and_then(|ls| ls.iter_mut().find(|l| l["id"] == layout))
                .ok_or("Missing layout")?
        } else {
            owner
        };
        let mut item = layer;
        for (depth, id) in self.path.iter().enumerate() {
            let field = if depth == 0 {
                "decorations"
            } else {
                "elements"
            };
            let key = id.to_string();
            item = item
                .get_mut(field)
                .and_then(Value::as_array_mut)
                .and_then(|items| items.iter_mut().find(|e| e["id"] == key))
                .ok_or("Template drawing moved or removed")?;
        }
        let group = item["type"] == "Group";
        let target = if group {
            item.get_mut("transform")
                .filter(|v| v["frame"].is_object())
                .ok_or("Missing group frame")?
        } else {
            item
        };
        match edit {
            DrawingEdit::Bounds(bounds) => {
                let frame = if group { &mut target["frame"] } else { target };
                for ((key, value), old) in FIELDS.into_iter().zip(bounds).zip(self.bounds) {
                    if value != old {
                        frame[key] = json!(value);
                    }
                }
            }
            DrawingEdit::Rotate => {
                target["rotation"] =
                    json!((target["rotation"].as_f64().unwrap_or_default() + 90.).rem_euclid(360.));
            }
            DrawingEdit::FlipHorizontal | DrawingEdit::FlipVertical => {
                if !self.can_flip {
                    return Err("Tables cannot be flipped".into());
                }
                let mut flip = Flip::from_element(target);
                if matches!(edit, DrawingEdit::FlipHorizontal) {
                    flip.horizontal = !flip.horizontal;
                } else {
                    flip.vertical = !flip.vertical;
                }
                if flip.is_none() {
                    target.as_object_mut().unwrap().remove("flip");
                } else {
                    target["flip"] = json!(flip);
                }
            }
        }
        Ok(())
    }
}

fn drawing_controls(
    session: EditorSession,
    master: u32,
    objects: Vec<Drawing>,
    selection: Cage<String>,
) -> impl Widget {
    widget(move |scope| {
        let options = objects
            .iter()
            .map(|obj| (obj.key(), obj.label.clone()))
            .collect::<Vec<_>>();
        let chosen = selection.get();
        let index = options
            .iter()
            .position(|(key, _)| *key == chosen)
            .unwrap_or(0);
        let current = scope.cage(options.get(index).map(|(k, _)| k.clone()));
        let entries = scope.cage(
            objects
                .iter()
                .cloned()
                .map(|d| (d.key(), d))
                .collect::<std::collections::HashMap<_, _>>(),
        );
        let selected = current.map(move |key| {
            entries.with(|items| {
                key.as_ref()
                    .and_then(|k| items.get(k))
                    .cloned()
                    .into_iter()
                    .collect::<Vec<_>>()
            })
        });
        let change = session.clone();
        col()
            .fill((
                text().class("property-label").content("Template drawing"),
                sapid::native_select("template-drawing")
                    .theme(crate::components::ui::theme())
                    .name("Template drawing")
                    .value(current)
                    .options(
                        options
                            .into_iter()
                            .map(|(key, label)| sapid::select_option(key, label)),
                    )
                    .on_value_change(move |value| {
                        if let Some(key) = value {
                            selection.revise(|v| *v = key.clone());
                            current.revise(|v| *v = Some(key));
                        }
                    }),
                each(selected).key(Drawing::key).children(move |entry| {
                    let drawing = entry.value.get();
                    let frame = drawing.clone();
                    let edit = change.clone();
                    let transform = move |action| {
                        let mut doc = edit.content.get();
                        if frame.apply(&mut doc, master, action).is_ok() {
                            edit.edit(doc);
                        }
                    };
                    let horizontal = transform.clone();
                    let vertical = transform.clone();
                    let flip = drawing.can_flip;
                    let hint = if drawing.path.len() > 1 {
                        "Position and size use the parent group’s coordinates."
                    } else {
                        "Position and size use slide pixels."
                    };
                    col().fill((
                        text().content(hint),
                        position_controls(
                            change.clone(),
                            drawing.label.clone(),
                            drawing.label.clone(),
                            drawing.bounds,
                            move |doc, bounds| {
                                drawing.apply(doc, master, DrawingEdit::Bounds(bounds))
                            },
                        ),
                        sapid::button()
                            .theme(crate::components::ui::theme())
                            .label("Rotate drawing 90°")
                            .on_press(move || transform(DrawingEdit::Rotate)),
                        when(entry.value.map(move |_| flip), move || {
                            let h = horizontal.clone();
                            let v = vertical.clone();
                            row().fill((
                                sapid::button()
                                    .theme(crate::components::ui::theme())
                                    .label("Flip horizontally")
                                    .on_press(move || h(DrawingEdit::FlipHorizontal)),
                                sapid::button()
                                    .theme(crate::components::ui::theme())
                                    .label("Flip vertically")
                                    .on_press(move || v(DrawingEdit::FlipVertical)),
                            ))
                        }),
                    ))
                }),
            ))
            .show_in(scope)
    })
}

fn position_controls(
    session: EditorSession,
    label: String,
    action: String,
    bounds: [f64; 4],
    apply: impl Fn(&mut Value, [f64; 4]) -> Result<(), String> + Clone + 'static,
) -> impl Widget {
    widget(move |scope| {
        let [x, y, w, h] = bounds.map(|v| scope.cage(v.to_string()));
        let edit = session.clone();
        let status = scope.cage(String::new());
        let apply = apply.clone();
        col()
            .fill((
                row().fill((
                    field(format!("{label} X"), x),
                    field(format!("{label} Y"), y),
                )),
                row().fill((
                    field(format!("{label} width"), w),
                    field(format!("{label} height"), h),
                )),
                sapid::button()
                    .theme(crate::components::ui::theme())
                    .label(format!("Apply {action} position"))
                    .on_press(move || {
                        let [Ok(x), Ok(y), Ok(width), Ok(height)] =
                            [x, y, w, h].map(|v| v.get().trim().parse::<f64>())
                        else {
                            status.revise(|s| *s = "Use numeric coordinates in pixels.".into());
                            return;
                        };
                        let bounds = [x, y, width, height];
                        if width < 0.
                            || height < 0.
                            || bounds
                                .iter()
                                .any(|v| !v.is_finite() || v.abs() > 10_000_000.)
                        {
                            status.revise(|s| *s = "Invalid position or size.".into());
                            return;
                        }
                        let mut doc = edit.content.get();
                        match apply(&mut doc, bounds) {
                            Ok(()) => {
                                status.revise(String::clear);
                                edit.edit(doc)
                            }
                            Err(error) => status.revise(|s| *s = error),
                        }
                    }),
                text().content(status),
            ))
            .show_in(scope)
    })
}

fn panel(
    session: EditorSession,
    master: Value,
    objects: Vec<Drawing>,
    selection: Cage<String>,
    text_style: Cage<String>,
) -> impl Widget {
    widget(move |scope| {
        let id = master["id"].as_u64().unwrap_or_default() as u32;
        let color = scope.cage(
            master["background"]["Solid"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
        let status = scope.cage(String::new());
        let edit = session.clone();
        let slots = master["slots"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some((
                    s["placeholder"]["kind"].as_str()?.to_owned(),
                    SlotGeometry::deserialize(&s["geometry"]).ok()?,
                ))
            })
            .collect::<Vec<_>>();
        let positions = session.clone();
        let drawings = session.clone();
        let objects = objects.clone();
        col()
            .class("slide-content-fields")
            .fill((
                text().content("Changes affect all slides that inherit these master settings."),
                field("Master background color".into(), color),
                sapid::button()
                    .theme(crate::components::ui::theme())
                    .label("Apply master color")
                    .on_press(move || {
                        let value = color.get();
                        let value = value.trim().trim_start_matches('#');
                        if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                            status.revise(|s| {
                                *s = "Enter six hex digits, for example #DDEEFF.".into()
                            });
                            return;
                        }
                        let mut doc = edit.content.get();
                        if let Some(master) = doc["masters"]
                            .as_array_mut()
                            .and_then(|v| v.iter_mut().find(|m| m["id"] == id))
                        {
                            master["background"] =
                                json!({"Solid":format!("#{}",value.to_ascii_uppercase())});
                            status.revise(String::clear);
                            edit.edit(doc);
                        }
                    }),
                text().content(status),
                fonts::controls(
                    session.clone(),
                    id,
                    master["text_styles"].clone(),
                    text_style,
                ),
                each(scope.cage(slots))
                    .key(|v| v.0.clone())
                    .children(move |row| {
                        let (kind, g) = row.value.get();
                        position_controls(
                            positions.clone(),
                            format!("Master {kind}"),
                            kind.clone(),
                            [g.x, g.y, g.width, g.height].map(f64::from),
                            move |doc, bounds| {
                                let [x, y, width, height] = bounds.map(|v| v as f32);
                                update_slot(
                                    doc,
                                    id,
                                    &kind,
                                    SlotGeometry {
                                        x,
                                        y,
                                        width,
                                        height,
                                        ..g
                                    },
                                )
                            },
                        )
                    }),
                when(scope.cage(!objects.is_empty()), move || {
                    drawing_controls(drawings.clone(), id, objects.clone(), selection)
                }),
            ))
            .show_in(scope)
    })
}

pub(super) fn controls(session: EditorSession, current: Cage<usize>) -> impl Widget {
    widget(move |scope| {
        let content = session.content;
        let selection = scope.cage(String::new());
        let text_style = scope.cage("title-1".to_owned());
        let selected=scope.bond(move||content.with(|doc|{
            let slide=&doc["slides"][current.get()];
            let Some((master,layout))=layout_nodes(doc,slide) else{return vec![]};
            let source=if !slide["background"].is_null(){"Slide"}else if !layout["background"].is_null(){"Layout"}else{"Master"};
            let master_fields=json!({"id":master["id"],"slots":master["slots"],"text_styles":master["text_styles"],"background":{"Solid":master["background"]["Solid"]}});
            vec![(master_fields,source,drawing_fields(master,layout))]
        }));
        let change = session.clone();
        let expanded = scope.cage(false);
        let visibility_label = scope.bond(move || {
            content.with(|doc| {
                if doc["slides"][current.get()]["hide_master_shapes"] == true {
                    "Show template drawings".to_owned()
                } else {
                    "Hide template drawings".to_owned()
                }
            })
        });
        col()
            .fill(
                each(selected)
                    .key(|v| json!([v.0, v.2]).to_string())
                    .children(move |row| {
                        let item = row.value;
                        let reset = change.clone();
                        let visibility = change.clone();
                        let edit = change.clone();
                        col().fill((
                            text().content(
                                item.map(|(_, source, _)| format!("Background source: {source}")),
                            ),
                            when(item.map(|(_, source, _)| *source == "Slide"), move || {
                                let reset = reset.clone();
                                sapid::button()
                                    .theme(crate::components::ui::theme())
                                    .label("Use inherited background")
                                    .on_press(move || {
                                        edit_slide(&reset, current.get(), |slide| {
                                            if let Some(obj) = slide.as_object_mut() {
                                                obj.remove("background");
                                            }
                                        })
                                    })
                            }),
                            sapid::button()
                                .theme(crate::components::ui::theme())
                                .label(expanded.map(|v| {
                                    if *v {
                                        "Close master".to_owned()
                                    } else {
                                        "Edit master".to_owned()
                                    }
                                }))
                                .on_press(move || expanded.revise(|v| *v = !*v)),
                            when(item.map(|(_, _, objects)| !objects.is_empty()), move || {
                                let session = visibility.clone();
                                sapid::button()
                                    .theme(crate::components::ui::theme())
                                    .label(visibility_label)
                                    .on_press(move || {
                                        edit_slide(&session, current.get(), |s| {
                                            if s["hide_master_shapes"] == true {
                                                if let Some(page) = s.as_object_mut() {
                                                    page.remove("hide_master_shapes");
                                                }
                                            } else {
                                                s["hide_master_shapes"] = json!(true);
                                            }
                                        })
                                    })
                            }),
                            when(expanded, move || {
                                let (master, _, objects) = item.get();
                                panel(edit.clone(), master, objects, selection, text_style)
                            }),
                        ))
                    }),
            )
            .show_in(scope)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_edit_tracks_owner_and_ancestor_ids_without_overwriting_other_edits() {
        let image = json!({"type":"Image","id":uuid::Uuid::new_v4(),"x":7.,"y":11.,"width":42.,"height":20.,"url":"embedded-image","crop":{"top":0.25}});
        let other = json!({"type":"Shape","id":uuid::Uuid::new_v4(),"x":7.,"y":11.,"width":42.,"height":20.});
        let group = json!({"type":"Group","id":uuid::Uuid::new_v4(),"transform":null,"elements":[image,other]});
        let mut doc = json!({"masters":[{"id":1,"decorations":[group],"layouts":[{"id":2,"decorations":[group]}]}]});
        let m = &doc["masters"][0];
        let items = drawing_fields(m, &m["layouts"][0]);
        assert_eq!(items.len(), 4);
        assert!(
            !serde_json::to_string(&items)
                .unwrap()
                .contains("embedded-image")
        );
        let selected = &items[2];
        assert_ne!(items[0].key(), selected.key());
        assert!(
            selected
                .key()
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        );
        let children = &mut doc["masters"][0]["layouts"][0]["decorations"][0]["elements"];
        children.as_array_mut().unwrap().reverse();
        children[1]["height"] = json!(72.);
        let mut expected = doc.clone();
        expected["masters"][0]["layouts"][0]["decorations"][0]["elements"][1]["x"] = json!(19.);
        selected
            .apply(&mut doc, 1, DrawingEdit::Bounds([19., 11., 42., 20.]))
            .unwrap();
        assert_eq!(doc, expected);
        selected
            .apply(&mut doc, 1, DrawingEdit::FlipHorizontal)
            .unwrap();
        selected
            .apply(&mut doc, 1, DrawingEdit::FlipHorizontal)
            .unwrap();
        assert_eq!(doc, expected);
        doc["masters"][0]["layouts"][0]["decorations"][0]["id"] = json!(uuid::Uuid::new_v4());
        let before = doc.clone();
        assert!(selected.apply(&mut doc, 1, DrawingEdit::Rotate).is_err());
        assert_eq!(doc, before);
    }
}
