use super::document_editor::{EditorSession, editor_header};
use crate::state::AuthState;
use glory::prelude::*;
use glory::style::AspectRatio;
use serde::Deserialize;
use serde_json::{Value, json};
use syntra_doc_engine::slides::{Flip, layout_nodes, slide_background};
use syntra_doc_engine::slides::{LayerColors, SlideColors};
use syntra_doc_engine::slides::{SlideElement, TextBoxRole, Transition};

fn text_box_index(elements: &[Value], role: TextBoxRole) -> Option<usize> {
    let requested = json!(role);
    let boxes = elements
        .iter()
        .enumerate()
        .filter(|(_, element)| element["type"] == "TextBox");
    if let Some((index, _)) = boxes
        .clone()
        .find(|(_, element)| element["role"] == requested)
    {
        return Some(index);
    }
    // Only unmarked native boxes used the original title/body ordering.
    boxes
        .filter(|(_, element)| element["role"].is_null())
        .nth(usize::from(role == TextBoxRole::Body))
        .map(|(index, _)| index)
}

fn slide_text(slide: &Value, role: TextBoxRole) -> String {
    let elements = slide["elements"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some(index) = text_box_index(elements, role) else {
        return String::new();
    };
    elements[index]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| run["text"].as_str())
        .collect()
}

fn slide_layout(slide: &Value) -> String {
    if let Some(id) = slide["layout_id"].as_u64() {
        return id.to_string();
    }
    match slide["layout"].as_str().unwrap_or("TitleAndContent") {
        "Blank" => "blank",
        "TitleOnly" => "title-only",
        "TwoColumn" => "two-column",
        "SectionHeader" => "section-header",
        "TitleSlide" => "title-slide",
        "TitleAndContent" => "title-body",
        other => other,
    }
    .into()
}

// NativeSelect takes its options at construction. Rebuild only when the
// layout catalog changes, including the first asynchronous document load.
fn layout_choices(doc: &Value) -> Vec<Vec<(String, String)>> {
    let mut choices = [
        "title-body",
        "title-slide",
        "title-only",
        "two-column",
        "section-header",
        "blank",
    ]
    .into_iter()
    .map(|s| (s.to_owned(), s.to_owned()))
    .collect::<Vec<_>>();
    for (i, master) in doc["masters"].as_array().into_iter().flatten().enumerate() {
        let name = master["name"].as_str().unwrap_or_default();
        for (j, layout) in master["layouts"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let label = layout["name"].as_str().unwrap_or_default();
            choices.push((
                layout["id"].to_string(),
                format!("{}.{} {name} · {label}", i + 1, j + 1),
            ));
        }
    }
    vec![choices]
}

#[path = "slide_master_controls.rs"]
mod master_controls;

fn choose_layout(session: &EditorSession, index: usize, value: &str) {
    use syntra_doc_engine::slides::{Slide, SlideMaster};
    let mut doc = session.content.get();
    if let Ok(id) = value.parse::<u32>() {
        let Ok(masters) = Vec::<SlideMaster>::deserialize(&doc["masters"]) else {
            return;
        };
        let Ok(mut slide) = Slide::deserialize(&doc["slides"][index]) else {
            return;
        };
        let Ok(theme) = syntra_doc_engine::slides::PresentationTheme::deserialize(&doc["theme"])
        else {
            return;
        };
        if slide.switch_layout(&masters, &theme, id).is_err() {
            return;
        }
        // Keep unrelated JSON intact. Re-serializing the entire slide would
        // also widen untouched f32 text insets and drop unrecognized fields.
        let page = &mut doc["slides"][index];
        page["layout_id"] = id.into();
        page["layout"] = json!(slide.layout);
        master_controls::sync_geometry(page, &slide);
        master_controls::fonts::sync_runs(page, &slide);
    } else {
        let Some(slide) = doc["slides"][index].as_object_mut() else {
            return;
        };
        slide.remove("layout_id");
        slide.insert("layout".into(), json!(canonical_layout(value)));
    }
    session.edit(doc);
}

fn slide_count(content: &Value) -> usize {
    content["slides"].as_array().map_or(0, Vec::len)
}

fn canonical_layout(layout: &str) -> &'static str {
    match layout {
        "blank" => "Blank",
        "title-only" => "TitleOnly",
        "two-column" => "TwoColumn",
        "section-header" => "SectionHeader",
        "title-slide" => "TitleSlide",
        _ => "TitleAndContent",
    }
}

fn set_slide_text(slide: &mut Value, role: TextBoxRole, text: &str) {
    if slide_text(slide, role) == text {
        return;
    }
    let Some(elements) = slide["elements"].as_array_mut() else {
        return;
    };
    if let Some(index) = text_box_index(elements, role) {
        let runs = elements[index]["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        elements[index]["content"] = json!(super::writer::replace_writer_runs(runs, text));
    } else if !text.is_empty() {
        elements.push(json!(SlideElement::text_field(role, text)));
    }
}

fn update_slide(content: &mut Value, id: &str, edit: impl FnOnce(&mut Value)) {
    let Some(slide) = content["slides"].as_array_mut().and_then(|slides| {
        slides
            .iter_mut()
            .find(|slide| slide["id"].as_str() == Some(id))
    }) else {
        return;
    };
    edit(slide);
    if let Some(metadata) = content["metadata"].as_object_mut() {
        metadata.insert("modified_at".into(), json!(chrono::Utc::now()));
    }
}

fn edit_slide(session: &EditorSession, index: usize, edit: impl FnOnce(&mut Value)) {
    let mut content = session.content.get();
    let Some(id) = content["slides"][index]["id"].as_str().map(str::to_owned) else {
        return;
    };
    update_slide(&mut content, &id, edit);
    session.edit(content);
}

#[cfg(test)]
fn presentation_replace_from_operation(
    payload: &serde_json::Value,
) -> Option<(String, serde_json::Value)> {
    let user = payload.get("user_id")?.as_str()?.to_string();
    let operation = payload.get("op_type")?;
    if operation.get("type")?.as_str()? != "Replace" {
        return None;
    }
    let path = operation.get("path")?.as_array()?;
    if path.len() != 1 || path[0].as_str()? != "presentation" {
        return None;
    }
    Some((user, operation.get("new_value")?.clone()))
}

fn append_slide_element(
    content: &mut serde_json::Value,
    slide: usize,
    element: serde_json::Value,
) -> bool {
    let Some(elements) = content
        .get_mut("slides")
        .and_then(|value| value.as_array_mut())
        .and_then(|slides| slides.get_mut(slide))
        .and_then(|slide| slide.get_mut("elements"))
        .and_then(|elements| elements.as_array_mut())
    else {
        return false;
    };
    elements.push(element);
    true
}

enum ObjectEdit {
    Fade(uuid::Uuid),
    Delete(uuid::Uuid),
    Group(Vec<uuid::Uuid>),
    Duplicate(Vec<uuid::Uuid>),
}

fn edit_object(raw: &mut Value, edit: ObjectEdit, size: (f64, f64)) -> Result<(), String> {
    let mut slide = syntra_doc_engine::Slide::deserialize(&*raw).map_err(|err| err.to_string())?;
    let elements = raw["elements"]
        .as_array_mut()
        .ok_or("Invalid slide objects")?;
    match edit {
        ObjectEdit::Group(ids) => {
            let id = slide.group_elements(&ids, size)?;
            let index = slide.elements.iter().position(|e| e.id() == id).unwrap();
            // Keep untouched coordinates and style values verbatim, including
            // those of the children. Only the group frame is new.
            let selected: std::collections::HashSet<_> = ids.into_iter().collect();
            let (children, other): (Vec<_>, Vec<_>) =
                std::mem::take(elements).into_iter().partition(|v| {
                    v["id"]
                        .as_str()
                        .and_then(|s| s.parse::<uuid::Uuid>().ok())
                        .is_some_and(|id| selected.contains(&id))
                });
            let SlideElement::Group(group) = &slide.elements[index] else {
                unreachable!()
            };
            *elements = other;
            elements.insert(
                index,
                json!({"type":"Group","id":id,"transform":group.transform,"elements":children}),
            );
        }
        ObjectEdit::Duplicate(ids) => {
            let start = elements.len();
            slide.duplicate_elements(&ids, 24., 24.)?;
            elements.extend(slide.elements[start..].iter().map(|e| json!(e)));
        }
        ObjectEdit::Fade(id) | ObjectEdit::Delete(id) => {
            let Some(index) = slide.elements.iter().position(|item| item.id() == id) else {
                return Err("Object no longer exists on this slide".into());
            };
            if matches!(edit, ObjectEdit::Delete(_)) {
                slide.remove_element(id);
                elements.remove(index);
            } else {
                let order = slide
                    .animations
                    .iter()
                    .map(|a| a.order)
                    .max()
                    .unwrap_or_default()
                    .saturating_add(1);
                slide
                    .animations
                    .push(syntra_doc_engine::slides::Animation::fade(id, order));
            }
        }
    }
    raw["animations"] = json!(slide.animations);
    Ok(())
}

fn transition_controls(session: EditorSession, current: Cage<usize>) -> impl Widget {
    widget(move |scope| {
        let content = session.content;
        fn setting<T: 'static>(
            content: Cage<Value>,
            current: Cage<usize>,
            read: impl Fn(&Value) -> T + 'static,
        ) -> Bond<T> {
            content.map(move |doc| {
                let t = &doc["slides"][current.get()]["transition"];
                if t.is_null() {
                    read(&json!({"effect":{"kind":"none"},"advance_on_click":true}))
                } else {
                    read(t)
                }
            })
        }
        let open = scope.cage(false);
        let change = session.clone();
        let session = session.clone();
        col()
            .class("slide-content-fields")
            .fill((
                text().class("property-label").content("Transition"),
                sapid::native_select("slide-transition")
                    .theme(crate::components::ui::theme())
                    .name("Transition")
                    .value(setting(content, current, |t| {
                        t["effect"]["kind"].as_str().map(str::to_owned)
                    }))
                    .options(
                        std::iter::once("none")
                            .chain(Transition::EFFECTS)
                            .map(|key| sapid::select_option(key, key)),
                    )
                    .on_value_change(move |value| {
                        if let Some(key) = value {
                            edit_slide(&change, current.get(), |slide| {
                                let current = Transition::deserialize(&slide["transition"]).ok();
                                slide["transition"] =
                                    json!(Transition::change_effect(current, &key));
                            })
                        }
                    }),
                sapid::button()
                    .theme(crate::components::ui::theme())
                    .label("Transition settings")
                    .on_press(move || open.revise(|v| *v = !*v)),
                when(open, move || {
                    let session = session.clone();
                    let set = move |key: &'static str| {
                        let session = session.clone();
                        move |value: Value| {
                            edit_slide(&session, current.get(), |slide| {
                                let mut updated = slide["transition"].clone();
                                if updated.is_null() {
                                    updated = json!(Transition::default());
                                }
                                if matches!(key, "dir" | "orient" | "spokes" | "through_black") {
                                    updated["effect"][key] = value;
                                } else if key == "looped" {
                                    updated["sound"]["looped"] = value;
                                } else {
                                    updated[key] = value;
                                }
                                if let Ok(t) = Transition::deserialize(&updated) {
                                    slide["transition"] =
                                        json!((t != Transition::default()).then_some(t));
                                }
                            })
                        }
                    };
                    let number = |key: &'static str, label: &'static str| {
                        let update = set(key);
                        col().fill((
                            text().class("property-label").content(label),
                            sapid::text_field()
                                .theme(crate::components::ui::theme())
                                .name(label)
                                .value(setting(content, current, move |t| {
                                    let v = &t[key];
                                    v.as_u64().map(|n| n.to_string()).unwrap_or_default()
                                }))
                                .on_value_change(move |value| {
                                    if value.is_empty() {
                                        update(Value::Null);
                                    } else if let Ok(n) = value.parse::<u32>() {
                                        update(json!(n));
                                    }
                                }),
                        ))
                    };
                    let direction = set("dir");
                    let orientation = set("orient");
                    let black = set("through_black");
                    let click = set("advance_on_click");
                    let speed = set("speed");
                    let wheel = set("spokes");
                    let looped = set("looped");
                    let remove = set("sound");
                    let stop = set("sound");
                    let choices = setting(content, current, |t| {
                        let kind = t["effect"]["kind"].as_str().unwrap_or_default();
                        let items: &[(&str, &str)] = match kind {
                            "flip" => &[("l", "Left"), ("r", "Right")],
                            "push" | "wipe" => {
                                &[("l", "Left"), ("r", "Right"), ("u", "Up"), ("d", "Down")]
                            }
                            "strips" => &[
                                ("lu", "Top left"),
                                ("ru", "Top right"),
                                ("ld", "Bottom left"),
                                ("rd", "Bottom right"),
                            ],
                            "pull" | "cover" => &[
                                ("l", "Left"),
                                ("r", "Right"),
                                ("u", "Up"),
                                ("d", "Down"),
                                ("lu", "Top left"),
                                ("ru", "Top right"),
                                ("ld", "Bottom left"),
                                ("rd", "Bottom right"),
                            ],
                            "zoom" | "split" => &[("in", "In"), ("out", "Out")],
                            "blinds" | "comb" | "checker" | "randomBar" => {
                                &[("horz", "Horizontal"), ("vert", "Vertical")]
                            }
                            _ => &[],
                        };
                        if items.is_empty() {
                            vec![]
                        } else {
                            vec![(kind.to_owned(), items.to_vec())]
                        }
                    });
                    col().class("slide-content-fields").fill((
                        each(choices).key(|x| x.0.clone()).children(move |row| {
                            let update = direction.clone();
                            sapid::native_select("transition-direction")
                                .theme(crate::components::ui::theme())
                                .name("Transition direction")
                                .value(setting(content, current, |t| {
                                    t["effect"]["dir"].as_str().map(str::to_owned)
                                }))
                                .options(
                                    row.value
                                        .get()
                                        .1
                                        .into_iter()
                                        .map(|(key, label)| sapid::select_option(key, label)),
                                )
                                .on_value_change(move |v| update(json!(v)))
                        }),
                        when(
                            setting(content, current, |t| t["effect"]["orient"].is_string()),
                            move || {
                                let update = orientation.clone();
                                sapid::native_select("transition-orientation")
                                    .theme(crate::components::ui::theme())
                                    .name("Split orientation")
                                    .value(setting(content, current, |t| {
                                        t["effect"]["orient"].as_str().map(str::to_owned)
                                    }))
                                    .options([
                                        sapid::select_option("horz", "Horizontal"),
                                        sapid::select_option("vert", "Vertical"),
                                    ])
                                    .on_value_change(move |v| update(json!(v)))
                            },
                        ),
                        when(
                            setting(content, current, |t| {
                                t["effect"]["through_black"].is_boolean()
                            }),
                            move || {
                                let update = black.clone();
                                sapid::checkbox()
                                    .theme(crate::components::ui::theme())
                                    .label("Through black")
                                    .checked(setting(content, current, |t| {
                                        t["effect"]["through_black"] == true
                                    }))
                                    .on_checked_change(move |v| update(json!(v)))
                            },
                        ),
                        when(
                            setting(content, current, |t| t["effect"]["spokes"].is_number()),
                            move || {
                                let update = wheel.clone();
                                sapid::native_select("transition-spokes")
                                    .theme(crate::components::ui::theme())
                                    .name("Wheel spokes")
                                    .value(setting(content, current, |t| {
                                        Some(t["effect"]["spokes"].to_string())
                                    }))
                                    .options(
                                        ["1", "2", "3", "4", "8"]
                                            .map(|key| sapid::select_option(key, key)),
                                    )
                                    .on_value_change(move |v| {
                                        if let Some(n) = v.and_then(|n| n.parse::<u32>().ok()) {
                                            update(json!(n))
                                        }
                                    })
                            },
                        ),
                        sapid::native_select("transition-speed")
                            .theme(crate::components::ui::theme())
                            .name("Transition speed")
                            .value(setting(content, current, |t| {
                                Some(t["speed"].as_str().unwrap_or("default").to_owned())
                            }))
                            .options(
                                ["default", "fast", "med", "slow"]
                                    .map(|key| sapid::select_option(key, key)),
                            )
                            .on_value_change(move |v| speed(json!(v.filter(|s| s != "default")))),
                        number("duration_ms", "Duration (ms)"),
                        sapid::checkbox()
                            .theme(crate::components::ui::theme())
                            .label("Advance on click")
                            .checked(setting(content, current, |t| t["advance_on_click"] == true))
                            .on_checked_change(move |v| click(json!(v))),
                        number("advance_after_ms", "Auto-advance after (ms)"),
                        when(
                            setting(content, current, |t| t["sound"]["kind"] == "start"),
                            move || {
                                let update = looped.clone();
                                let clear = remove.clone();
                                col().fill((
                                    text().class("property-label").content(setting(
                                        content,
                                        current,
                                        |t| {
                                            t["sound"]["name"]
                                                .as_str()
                                                .unwrap_or("Embedded WAV")
                                                .to_owned()
                                        },
                                    )),
                                    sapid::checkbox()
                                        .theme(crate::components::ui::theme())
                                        .label("Loop transition sound")
                                        .checked(setting(content, current, |t| {
                                            t["sound"]["looped"] == true
                                        }))
                                        .on_checked_change(move |v| update(json!(v))),
                                    sapid::button()
                                        .theme(crate::components::ui::theme())
                                        .label("Remove transition sound")
                                        .on_press(move || clear(Value::Null)),
                                ))
                            },
                        ),
                        when(
                            setting(content, current, |t| t["sound"]["kind"] != "start"),
                            move || {
                                let update = stop.clone();
                                sapid::checkbox()
                                    .theme(crate::components::ui::theme())
                                    .label("Stop previous sound")
                                    .checked(setting(content, current, |t| {
                                        t["sound"]["kind"] == "stop"
                                    }))
                                    .on_checked_change(move |v| {
                                        update(if v {
                                            json!({"kind":"stop"})
                                        } else {
                                            Value::Null
                                        })
                                    })
                            },
                        ),
                    ))
                }),
            ))
            .show_in(scope)
    })
}

fn slide_object_actions(
    session: EditorSession,
    current: Cage<usize>,
    status: Cage<String>,
) -> impl Widget {
    widget(move |scope| {
        let selected = scope.cage(Vec::<(String, uuid::Uuid)>::new());
        let content = session.content;
        let items = scope.bond(move || {
            content.with(|value| {
                let slide = &value["slides"][current.get()];
                let picks = selected.get();
                slide["elements"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(index, item)| {
                        let id = item["id"].as_str()?.parse::<uuid::Uuid>().ok()?;
                        let page = slide["id"].as_str()?.to_owned();
                        let checked = picks.iter().any(|(s, uuid)| *s == page && *uuid == id);
                        Some((
                            page,
                            id,
                            format!("{} {}", item["type"].as_str()?, index + 1),
                            checked,
                        ))
                    })
                    .collect::<Vec<_>>()
            })
        });
        let session = session.clone();
        let apply = move |page: &str, edit| {
            let mut content = session.content.get();
            let mut outcome = Err("Slide is no longer available".to_owned());
            let size = slide_size(&content);
            update_slide(&mut content, page, |raw| {
                outcome = edit_object(raw, edit, size)
            });
            if outcome.is_ok() {
                selected.revise(|v| v.clear());
                session.edit(content);
            }
            status.revise(|value| *value = outcome.err().unwrap_or_default());
        };
        let batch = |command: fn(Vec<uuid::Uuid>) -> ObjectEdit| {
            let apply = apply.clone();
            move || {
                let Some(page) = content.with(|value| {
                    value["slides"][current.get()]["id"]
                        .as_str()
                        .map(str::to_owned)
                }) else {
                    return;
                };
                let ids = selected.with(|picks| {
                    picks
                        .iter()
                        .filter_map(|(s, id)| (s == &page).then_some(*id))
                        .collect()
                });
                apply(&page, command(ids));
            }
        };
        col()
            .class("slide-object-actions")
            .fill((
                row().fill((
                    sapid::button()
                        .theme(crate::components::ui::theme())
                        .label("Duplicate selected")
                        .on_press(batch(ObjectEdit::Duplicate)),
                    sapid::button()
                        .theme(crate::components::ui::theme())
                        .label("Group selected")
                        .on_press(batch(ObjectEdit::Group)),
                )),
                each(items)
                    .key(|item| (item.0.clone(), item.1))
                    .children(move |item_row| {
                        let item = item_row.value;
                        let action = |command: fn(uuid::Uuid) -> ObjectEdit| {
                            let apply = apply.clone();
                            move || {
                                let (page, id, _, _) = item.get();
                                apply(&page, command(id));
                            }
                        };
                        row().fill((
                            sapid::checkbox()
                                .theme(crate::components::ui::theme())
                                .label(item.map(|item| item.2.clone()))
                                .checked(item.map(|item| item.3))
                                .on_checked_change(move |checked| {
                                    let (page, id, _, _) = item.get();
                                    selected.revise(|picks| {
                                        picks.retain(|(s, uuid)| *s == page && *uuid != id);
                                        if checked {
                                            picks.push((page, id));
                                        }
                                    });
                                }),
                            sapid::button()
                                .theme(crate::components::ui::theme())
                                .label("Fade")
                                .name(item.map(|item| format!("Fade {}", item.2)))
                                .on_press(action(ObjectEdit::Fade)),
                            sapid::button()
                                .theme(crate::components::ui::theme())
                                .label("Delete")
                                .name(item.map(|item| format!("Delete {}", item.2)))
                                .on_press(action(ObjectEdit::Delete)),
                        ))
                    }),
            ))
            .show_in(scope)
    })
}

fn set_presentation_theme(content: &mut serde_json::Value, name: &str) {
    let theme = match name {
        "midnight" => {
            serde_json::json!({"name":"Midnight","primary_color":"#38BDF8","secondary_color":"#020617","accent_colors":["#38BDF8","#A78BFA","#34D399","#FBBF24","#FB7185","#22D3EE"],"heading_font":"Aptos Display","body_font":"Aptos"})
        }
        "editorial" => {
            serde_json::json!({"name":"Editorial","primary_color":"#B91C1C","secondary_color":"#292524","accent_colors":["#B91C1C","#C2410C","#A16207","#4D7C0F","#0F766E","#1D4ED8"],"heading_font":"Georgia","body_font":"Aptos"})
        }
        _ => {
            serde_json::json!({"name":"syntra Light","primary_color":"#2563EB","secondary_color":"#0F172A","accent_colors":["#2563EB","#7C3AED","#059669","#D97706","#DC2626","#0891B2"],"heading_font":"Aptos Display","body_font":"Aptos"})
        }
    };
    master_controls::fonts::set_theme(content, theme);
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use syntra_doc_engine::{Presentation, Slide, SlideLayout};

    #[test]
    fn grouping_projects_motion_using_the_actual_page_size_and_keeps_child_json() {
        use syntra_doc_engine::slides::*;
        let mut slide = Slide::new(SlideLayout::Blank);
        let a = slide.add_text_box(150., 200., 100., 100., "first");
        let b = slide.add_text_box(400., 100., 100., 50., "second");
        let mut animation = Animation::fade(a, 0);
        animation.behaviors[0].effect = AnimationEffect::Motion(MotionPath {
            origin: MotionOrigin::Parent,
            vectors: AnimationVectors {
                to: Some(AnimationPoint { x: 52500, y: 30000 }),
                ..Default::default()
            },
            ..Default::default()
        });
        slide.animations.push(animation);
        let mut raw = json!(slide);
        raw["elements"][1]["padding"] = json!(9.6);
        let children = raw["elements"].clone();
        edit_object(&mut raw, ObjectEdit::Group(vec![a, b]), (1000., 500.)).unwrap();
        assert_eq!(raw["elements"][0]["elements"], children);
        let grouped = Slide::deserialize(&raw).unwrap();
        let behavior = &grouped.animations[0].behaviors[0];
        assert_eq!(behavior.target_id, a);
        let AnimationEffect::Motion(m) = &behavior.effect else {
            panic!()
        };
        assert_eq!(m.origin, MotionOrigin::Layout);
        assert_eq!(
            m.vectors.to,
            Some(AnimationPoint {
                x: 32500,
                y: -20000
            })
        );
    }

    #[test]
    fn animation_edits_preserve_untouched_object_json_and_use_the_last_order() {
        let mut slide = Slide::new(SlideLayout::Blank);
        let a = slide.add_text_box(1., 2., 3., 4., "first");
        let b = slide.add_text_box(5., 6., 7., 8., "second");
        slide
            .animations
            .push(syntra_doc_engine::slides::Animation::fade(a, 80));
        let mut raw = json!(slide);
        raw["elements"][1]["padding"] = json!(9.6);
        let saved = raw["elements"][1].clone();
        edit_object(&mut raw, ObjectEdit::Fade(b), (1920., 1080.)).unwrap();
        edit_object(&mut raw, ObjectEdit::Delete(a), (1920., 1080.)).unwrap();
        assert_eq!(raw["elements"], json!([saved]));
        assert_eq!(raw["animations"].as_array().unwrap().len(), 1);
        assert_eq!(raw["animations"][0]["order"], 81);
        assert_eq!(raw["animations"][0]["behaviors"][0]["target_id"], json!(b));
        let before = raw.clone();
        assert!(edit_object(&mut raw, ObjectEdit::Delete(a), (1920., 1080.)).is_err());
        assert_eq!(raw, before);
    }

    #[test]
    fn notes_leave_target_elements_and_all_other_slides_untouched() {
        let mut deck = Presentation::new("Deck".into());
        deck.slides = vec![
            Slide::new(SlideLayout::Blank),
            Slide::new(SlideLayout::Blank),
        ];
        let id = deck.slides[0].id.to_string();
        let mut content = json!(deck);
        let mut expected = content["slides"].clone();
        expected[0]["notes"] = json!("Note");
        update_slide(&mut content, &id, |slide| slide["notes"] = json!("Note"));
        assert_eq!(content["slides"], expected);
        serde_json::from_value::<Presentation>(content).unwrap();
    }

    #[test]
    fn reordering_keeps_native_objects_and_updates_by_id() {
        let mut deck = Presentation::new("Deck".into());
        let id = deck.slides[0].id.to_string();
        deck.slides[0].add_image(10., 20., 40., 50., "image.png");
        deck.add_slide(SlideLayout::Blank);
        let mut content = json!(deck);
        content["slides"].as_array_mut().unwrap().swap(0, 1);
        let mut expected = content["slides"].clone();
        expected[1]["notes"] = json!("Moved");
        update_slide(&mut content, &id, |slide| slide["notes"] = json!("Moved"));
        assert_eq!(content["slides"], expected);
    }

    #[test]
    fn explicit_body_and_title_are_independent_of_object_order() {
        let mut slide = Slide::new(SlideLayout::Blank);
        slide.add_text_box(10., 30., 120., 24., "Footer");
        let mut value = json!(slide);
        let original = value["elements"][0].clone();
        set_slide_text(&mut value, TextBoxRole::Body, "Revenue grew");
        assert_eq!(value["elements"].as_array().unwrap().len(), 2);
        assert_eq!(slide_text(&value, TextBoxRole::Title), "");
        set_slide_text(&mut value, TextBoxRole::Title, "Quarterly review");
        assert_eq!(slide_text(&value, TextBoxRole::Title), "Quarterly review");
        assert_eq!(slide_text(&value, TextBoxRole::Body), "Revenue grew");
        assert_eq!(value["elements"][0], original);
        serde_json::from_value::<Slide>(value).unwrap();
    }

    #[test]
    fn collaboration_replacement_is_scoped_to_presentations() {
        let payload = serde_json::json!({"user_id":"peer","op_type":{"type":"Replace","path":["presentation"],"new_value":{"slides":[]}}});
        assert_eq!(
            presentation_replace_from_operation(&payload).map(|v| v.0),
            Some("peer".into())
        );
    }
}

fn svg_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn slide_size(content: &Value) -> (f64, f64) {
    let size = |name: &str, default: f64| {
        content["metadata"][name]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.0 && *n < 100_000.0)
            .unwrap_or(default)
    };
    (size("slide_width", 1920.), size("slide_height", 1080.))
}
fn slide_text_svg(
    runs: &[Value],
    x: f64,
    y: f64,
    transform: &str,
    width: f64,
    height: f64,
    layout: &Value,
) -> String {
    let text = syntra_print::slide_text_html(runs, layout, 0., height);
    format!(
        r#"<foreignObject x="{x}" y="{y}" width="{width}" height="{height}" transform="{transform}" overflow="visible">{text}</foreignObject>"#
    )
}
fn render_slide_element(
    element: &Value,
    svg: &mut String,
    sequence: &mut usize,
    inherited: Flip,
    colors: LayerColors<'_>,
) {
    if element["type"] == "Group" {
        let transform = syntra_doc_engine::slides::GroupTransform::render(element);
        match transform {
            Ok(Some(t)) => svg.push_str(&format!(r#"<g transform="{t}">"#)),
            Ok(None) => svg.push_str("<g>"),
            Err(message) => {
                svg.push_str(&format!(r#"<text y="24">{}</text>"#, svg_escape(&message)));
                return;
            }
        }
        let inherited = inherited.compose(Flip::from_element(&element["transform"]));
        for child in element["elements"].as_array().into_iter().flatten() {
            render_slide_element(child, svg, sequence, inherited, colors);
        }
        svg.push_str("</g>");
        return;
    }
    if element["type"] == "Table" {
        if let Err(error) = syntra_doc_engine::slides::render_table(element, colors, |cell| {
            render_slide_element(&cell, svg, sequence, inherited, colors);
            Ok(())
        }) {
            render_slide_element(
                &json!(SlideElement::text_field(TextBoxRole::Other, &error)),
                svg,
                sequence,
                inherited,
                colors,
            );
        }
        return;
    }
    let projected = colors.element(element);
    let element = projected.as_ref();
    let num = |name: &str, default: f64| {
        element[name]
            .as_f64()
            .filter(|n| n.is_finite())
            .unwrap_or(default)
    };
    let (x, y, width, height) = (
        num("x", 120.),
        num("y", 100.),
        num("width", 500.),
        num("height", 300.),
    );
    let rotation = num("rotation", 0.);
    let (cx, cy) = (x + width / 2., y + height / 2.);
    let flip = Flip::from_element(element);
    let transform = flip.svg_transform(rotation, cx, cy);
    let reflection = inherited.compose(flip);
    let poster = element["type"] == "Video" && element["poster"].is_string();
    match element["type"].as_str().unwrap_or_default() {
        "Shape" | "TextBox" => {
            let text_box = element["type"] == "TextBox";
            let fill = svg_escape(
                element[if text_box {
                    "background_color"
                } else {
                    "fill_color"
                }]
                .as_str()
                .unwrap_or("none"),
            );
            let stroke = svg_escape(element["border"]["color"].as_str().unwrap_or("none"));
            let stroke_width = element["border"]["width"].as_f64().unwrap_or(1.);
            let attrs = format!(
                "fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{stroke_width}\" transform=\"{transform}\""
            );
            let kind = element["shape_type"].as_str().unwrap_or("Rectangle");
            if matches!(kind, "Ellipse" | "Circle") {
                svg.push_str(&format!(
                    "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" {attrs}/>",
                    x + width / 2.,
                    y + height / 2.,
                    width / 2.,
                    height / 2.
                ));
            } else if matches!(
                kind,
                "Triangle" | "Diamond" | "Pentagon" | "Hexagon" | "Star" | "Arrow"
            ) {
                let points = match kind {
                    "Triangle" => vec![(0.5, 0.), (1., 1.), (0., 1.)],
                    "Diamond" => vec![(0.5, 0.), (1., 0.5), (0.5, 1.), (0., 0.5)],
                    "Arrow" => syntra_doc_engine::slides::default_right_arrow_points(width, height),
                    _ => {
                        let count = if kind == "Pentagon" {
                            5
                        } else if kind == "Hexagon" {
                            6
                        } else {
                            10
                        };
                        (0..count)
                            .map(|i| {
                                let a = std::f64::consts::TAU * i as f64 / count as f64
                                    - std::f64::consts::FRAC_PI_2;
                                let r = if kind == "Star" && i % 2 == 1 {
                                    0.22
                                } else {
                                    0.5
                                };
                                (0.5 + r * a.cos(), 0.5 + r * a.sin())
                            })
                            .collect()
                    }
                };
                let points = points
                    .into_iter()
                    .map(|(px, py)| format!("{},{}", x + px * width, y + py * height))
                    .collect::<Vec<_>>()
                    .join(" ");
                svg.push_str(&format!("<polygon points=\"{points}\" {attrs}/>"));
            } else if matches!(kind, "Line" | "CurvedLine") {
                svg.push_str(&format!(
                    "<path d=\"M{x},{y} L{},{}\" {attrs}/>",
                    x + width,
                    y + height
                ));
            } else {
                let radius = if kind == "RoundedRectangle" {
                    width.min(height) * 0.12
                } else {
                    0.
                };
                svg.push_str(&format!("<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" rx=\"{radius}\" {attrs}/>"));
            }
            if !element["cell_borders"].is_null() {
                svg.push_str(&format!(
                    "<g transform=\"{transform}\">{}</g>",
                    syntra_doc_engine::slides::table_borders_svg(element, x, y, width, height)
                ));
            }
            if let Some(runs) = element[if text_box { "content" } else { "text" }].as_array() {
                svg.push_str(&slide_text_svg(
                        runs,
                        x,
                        y,
                        &inherited.svg_transform(rotation,cx,cy),
                        width,
                        height,
                        &element["text_layout"].as_object().map(|_| element["text_layout"].clone()).unwrap_or_else(|| json!({"inset_left":num("padding",0.),"inset_right":num("padding",0.),"inset_top":num("padding",0.),"inset_bottom":num("padding",0.)})),
                    ));
            }
        }
        "Image" | "Video" if poster || element["type"] == "Image" => {
            let element_index = *sequence;
            let (defs, style) =
                syntra_doc_engine::slides::image_alpha_style(element, element_index);
            *sequence += 1;
            let url = svg_escape(
                element[if poster { "poster" } else { "url" }]
                    .as_str()
                    .unwrap_or_default(),
            );
            let crop = |key: &str| element["crop"][key].as_f64().unwrap_or(0.).clamp(0., 0.99);
            let (left, right, top, bottom) =
                (crop("left"), crop("right"), crop("top"), crop("bottom"));
            let iw = width / (1. - left - right).max(0.01);
            let ih = height / (1. - top - bottom).max(0.01);
            svg.push_str(&format!("<defs>{defs}<clipPath id=\"crop{element_index}\"><rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\"/></clipPath></defs><g transform=\"{transform}\"><g clip-path=\"url(#crop{element_index})\"><image style=\"{style}\" href=\"{url}\" x=\"{}\" y=\"{}\" width=\"{iw}\" height=\"{ih}\" preserveAspectRatio=\"none\"/></g></g>",x-iw*left,y-ih*top));
        }
        "Chart" => {
            let content = syntra_doc_engine::chart_render::oriented_chart_svg(
                element,
                x,
                y,
                width,
                height,
                reflection,
                Some(colors),
            );
            svg.push_str(&format!(r#"<g transform="{transform}">{content}</g>"#));
        }
        "Video" => {
            let upright = reflection.text_style();
            svg.push_str(&format!(r##"<g transform="{transform}"><rect x="{x}" y="{y}" width="{width}" height="{height}" fill="#111827"/><text{upright} x="{cx}" y="{cy}" text-anchor="middle" dominant-baseline="middle" fill="white" font-size="24">Video</text></g>"##));
        }
        _ => {}
    }
}

fn slide_svg(content: &Value, index: usize) -> String {
    slide_svg_layers(content, index, true)
}

fn slide_svg_layers(content: &Value, index: usize, page: bool) -> String {
    use base64::Engine;
    let (canvas_width, canvas_height) = slide_size(content);
    let Some(slide_value) = content.pointer(&format!("/slides/{index}")) else {
        return String::new();
    };
    let colors = SlideColors::new(content, slide_value);
    let background = colors.background(slide_background(content, slide_value));
    let color = background["Solid"].as_str().unwrap_or("#FFFFFF");
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{canvas_width}\" height=\"{canvas_height}\" viewBox=\"0 0 {canvas_width} {canvas_height}\"><rect width=\"100%\" height=\"100%\" fill=\"{}\"/>",
        svg_escape(color)
    );
    if let Ok(fill) = syntra_doc_engine::slides::slide_fill_svg(
        &background,
        canvas_width,
        canvas_height,
        index,
        |url| Ok(svg_escape(url)),
    ) {
        svg.push_str(&fill);
    }
    let elements = slide_value["elements"].as_array();
    let mut sequence = 0;
    for (element, layer) in colors.elements(content, slide_value, page) {
        render_slide_element(element, &mut svg, &mut sequence, Flip::default(), layer);
    }
    if page && elements.is_none_or(Vec::is_empty) {
        let title = slide_text(slide_value, TextBoxRole::Title);
        let body = slide_text(slide_value, TextBoxRole::Body);
        svg.push_str(&format!(r#"<text x="120" y="160" font-size="48">{}</text><text x="120" y="320" font-size="28">{}</text>"#,svg_escape(&title),svg_escape(&body)));
    }
    svg.push_str("</svg>");
    format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg)
    )
}

fn section_fields(session: EditorSession) -> impl Widget {
    let sections = session.content.map(|value| {
        value["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, s)| {
                (
                    s["id"].as_str().unwrap_or_default().to_owned(),
                    i + 1,
                    s["name"].as_str().unwrap_or_default().to_owned(),
                    s["slide_count"].as_u64().unwrap_or(0),
                )
            })
            .collect::<Vec<_>>()
    });
    col()
        .class("slide-section-fields")
        .fill(
            each(sections)
                .key(|row| row.0.clone())
                .children(move |row| {
                    let item = row.value;
                    let edit = session.clone();
                    col().fill((
                        text().class("property-label").content(item.map(|s| {
                            format!(
                                "Section {} · {} {}",
                                s.1,
                                s.3,
                                if s.3 == 1 { "slide" } else { "slides" }
                            )
                        })),
                        sapid::text_field()
                            .theme(crate::components::ui::theme())
                            .name(item.map(|s| format!("Section {} name", s.1)))
                            .value(item.map(|s| s.2.clone()))
                            .on_value_change(move |value| {
                                let mut content = edit.content.get();
                                let id = item.get().0;
                                if let Some(section) = content["sections"]
                                    .as_array_mut()
                                    .and_then(|arr| arr.iter_mut().find(|s| s["id"] == id))
                                {
                                    section["name"] = value.into();
                                    edit.edit(content);
                                }
                            }),
                    ))
                }),
        )
}

fn slides_command(session: &EditorSession, current: Cage<usize>, command: &str) {
    use syntra_doc_engine::slides::{SlideEdit, SlideLayout};
    let mut content = session.content.get();
    let len = content["slides"].as_array().map_or(0, Vec::len);
    let pos = current.get().min(len.saturating_sub(1));
    let edit = match command {
        "new-slide" => SlideEdit::Append(SlideLayout::TitleAndContent),
        "duplicate-slide" => SlideEdit::Duplicate(pos),
        "delete-slide" if len > 1 => SlideEdit::Remove(pos),
        "move-up" if pos > 0 => SlideEdit::Move {
            from: pos,
            to: pos - 1,
        },
        "move-down" => SlideEdit::Move {
            from: pos,
            to: pos + 1,
        },
        _ => return,
    };
    let Some(index) = edit.apply_json(&mut content) else {
        return;
    };
    current.revise(|value| *value = index);
    session.edit(content);
}

#[allow(non_snake_case)]
pub fn Slides(_scope: Scope, auth: Cage<AuthState>, id: String) -> impl Widget {
    widget(move |scope| {
        let session = EditorSession::new(scope, auth, id.clone(), "presentation");
        let content = session.content;
        let current = scope.cage(0usize);
        let presenting = scope.cage(false);
        let comments = scope.cage(false);
        let versions = scope.cage(false);
        let objects = scope.cage(false);
        let titles = content.map(|value| {
            let mut next = 0;
            let mut spans = value["sections"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    let count = s["slide_count"].as_u64()? as usize;
                    (count > 0).then_some((count, s["name"].as_str()?))
                });
            value["slides"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(index, slide)| {
                    let mut heading = String::new();
                    if index == next
                        && let Some((count, name)) = spans.next()
                    {
                        next = next.saturating_add(count);
                        heading = name.to_owned();
                    }
                    (index, slide_text(slide, TextBoxRole::Title), heading)
                })
                .collect::<Vec<_>>()
        });
        let title = scope.bond(move || {
            content.with(|value| slide_text(&value["slides"][current.get()], TextBoxRole::Title))
        });
        let body = scope.bond(move || {
            content.with(|value| slide_text(&value["slides"][current.get()], TextBoxRole::Body))
        });
        let notes = scope.bond(move || {
            content.with(|value| {
                value["slides"][current.get()]["notes"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
        });
        let bg = scope.bond(move || {
            content.with(|value| {
                let slide = &value["slides"][current.get()];
                SlideColors::new(value, slide).background(slide_background(value, slide))["Solid"]
                    .as_str()
                    .unwrap_or("#ffffff")
                    .to_owned()
            })
        });
        let layout = scope.bond(move || {
            content.with(|value| Some(slide_layout(&value["slides"][current.get()])))
        });
        let preview = scope.bond(move || slide_background_source(&content.get(), current.get()));
        let render_objects = scope.bond(move || {
            let value = content.get();
            let (width, height) = slide_size(&value);
            value["slides"][current.get()]["elements"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(index, item)| {
                    let key = item["id"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| index.to_string());
                    let mut item = item.clone();
                    item["_canvas_width"] = json!(width);
                    item["_canvas_height"] = json!(height);
                    (key, item)
                })
                .collect::<Vec<_>>()
        });
        let edit_title = session.clone();
        let edit_body = session.clone();
        let edit_notes = session.clone();
        let theme = session.clone();
        let edit_bg = session.clone();
        let edit_transition = session.clone();
        let edit_layout = session.clone();
        let add = session.clone();
        let content_open = scope.cage(false);
        let properties_open = scope.cage(false);
        let previous = session.clone();
        let next = session.clone();
        let object_session = session.clone();
        let new_slide = sapid::button()
            .theme(crate::components::ui::theme())
            .class("slide-add-button")
            .label("+ Add Slide")
            .name("New slide")
            .on_press(move || slides_command(&add, current, "new-slide"));
        let menu_session = session.clone();
        let menu_commands: std::rc::Rc<dyn Fn(&str)> =
            std::rc::Rc::new(move |command| match command {
                "present" => presenting.revise(|value| *value = !*value),
                "comments" => comments.revise(|value| *value = !*value),
                "versions" => versions.revise(|value| *value = !*value),
                "objects" => objects.revise(|value| *value = !*value),
                "properties" => properties_open.revise(|value| *value = !*value),
                "new-slide" | "duplicate-slide" | "delete-slide" | "move-up" | "move-down" => {
                    slides_command(&menu_session, current, command)
                }
                _ => {}
            });
        col()
            .class("slides-app editor-shell")
            .fill((
                editor_header(
                    &session,
                    syntra_core::types::DocumentType::Slides,
                    menu_commands,
                ),
                row().class("slides-editor slides-workspace").fill((
                    col()
                        .class("slide-panel slide-list")
                        .fill(each(titles).key(|item| item.0).children(move |item_row| {
                            let item = item_row.value;
                            widget(move |scope| {
                                sapid::button()
                                    .theme(crate::components::ui::theme())
                                    .class(scope.bond(move || {
                                        if current.get() == item.get().0 {
                                            "slide-thumbnail slide-thumb active".into()
                                        } else {
                                            "slide-thumbnail slide-thumb".into()
                                        }
                                    }))
                                    .name(
                                        item.map(|item| {
                                            format!("Slide {}: {}", item.0 + 1, item.1)
                                        }),
                                    )
                                    .fill((
                                        text()
                                            .kind(TextKind::Inline)
                                            .class("slide-thumb-number")
                                            .content(item.map(|item| (item.0 + 1).to_string())),
                                        image()
                                            .source(scope.bond(move || {
                                                slide_svg(&content.get(), item.get().0)
                                            }))
                                            .alt("Slide thumbnail"),
                                        text()
                                            .kind(TextKind::Inline)
                                            .class("slide-section-name")
                                            .content(item.map(|item| item.2.clone())),
                                        text()
                                            .kind(TextKind::Inline)
                                            .class("slide-thumb-title")
                                            .content(item.map(|item| {
                                                if item.1.is_empty() {
                                                    "Untitled slide".into()
                                                } else {
                                                    item.1.clone()
                                                }
                                            })),
                                    ))
                                    .on_press(move || current.revise(|value| *value = item.get().0))
                                    .build(scope)
                            })
                        }))
                        .fill(new_slide),
                    col()
                        .class_fn(move || {
                            if presenting.get() {
                                "slide-stage presenting".into()
                            } else {
                                "slide-stage".into()
                            }
                        })
                        .fill((
                            view()
                                .class("slide-canvas")
                                .style(scope.bond(move || {
                                    let (width, height) = slide_size(&content.get());
                                    Style::new()
                                        .position(Position::Relative)
                                        .width(Length::Percent(100.))
                                        .aspect_ratio(AspectRatio::Ratio(width / height))
                                        .overflow_x(Overflow::Hidden)
                                        .overflow_y(Overflow::Hidden)
                                }))
                                .fill((
                                    image().source(preview).alt("Slide preview").style(
                                        Style::new()
                                            .width(Length::Percent(100.))
                                            .aspect_ratio(AspectRatio::Auto),
                                    ),
                                    super::document_editor::diagram_objects(
                                        render_objects,
                                        slide_object_source,
                                        1920.,
                                        1080.,
                                    ),
                                )),
                            row()
                                .class_fn(move || {
                                    if presenting.get() {
                                        "slide-navigation status-bar".into()
                                    } else {
                                        "slide-navigation status-bar hidden".into()
                                    }
                                })
                                .fill((
                                    sapid::button()
                                        .theme(crate::components::ui::theme())
                                        .label("Previous")
                                        .on_press(move || {
                                            let count = previous.content.with(slide_count);
                                            current.revise(|value| {
                                                *value = value
                                                    .saturating_sub(1)
                                                    .min(count.saturating_sub(1))
                                            });
                                        }),
                                    text().content(scope.bond(move || {
                                        format!(
                                            "Slide {} / {}",
                                            current.get() + 1,
                                            content.with(slide_count)
                                        )
                                    })),
                                    sapid::button()
                                        .theme(crate::components::ui::theme())
                                        .label("Next")
                                        .on_press(move || {
                                            let count = next.content.with(slide_count);
                                            current.revise(|value| {
                                                *value = (*value + 1).min(count.saturating_sub(1))
                                            });
                                        }),
                                )),
                        )),
                    col()
                        .class_fn(move || {
                            if properties_open.get() {
                                "properties-panel slide-properties open".into()
                            } else {
                                "properties-panel slide-properties".into()
                            }
                        })
                        .fill((
                            text().kind(TextKind::Heading(3)).content("Properties"),
                            text().class("property-label").content("Presentation theme"),
                            sapid::native_select("presentation-theme")
                                .theme(crate::components::ui::theme())
                                .name("Presentation theme")
                                .value(scope.bond(move || {
                                    content.with(|value| match value["theme"]["name"].as_str()? {
                                        "syntra Light" => Some("light".to_owned()),
                                        "Midnight" => Some("midnight".to_owned()),
                                        "Editorial" => Some("editorial".to_owned()),
                                        _ => None,
                                    })
                                }))
                                .options([
                                    sapid::select_option("light", "syntra Light"),
                                    sapid::select_option("midnight", "Midnight"),
                                    sapid::select_option("editorial", "Editorial"),
                                ])
                                .on_value_change(move |value| {
                                    if let Some(value) = value {
                                        let mut next = theme.content.get();
                                        set_presentation_theme(&mut next, &value);
                                        theme.edit(next);
                                    }
                                }),
                            col().class("slide-appearance-controls").fill((
                                text().class("property-label").content("Background color"),
                                sapid::text_field()
                                    .theme(crate::components::ui::theme())
                                    .name("Background color")
                                    .value(bg)
                                    .on_value_change(move |value| {
                                        edit_slide(&edit_bg, current.get(), |slide| {
                                            slide["background"] = json!({"Solid":value})
                                        })
                                    }),
                                transition_controls(edit_transition, current),
                                text().class("property-label").content("Slide layout"),
                                each(content.map(layout_choices))
                                    .key(|choices| json!(choices).to_string())
                                    .children(move |row| {
                                        let edit = edit_layout.clone();
                                        sapid::native_select("slide-layout")
                                            .theme(crate::components::ui::theme())
                                            .name("Slide layout")
                                            .value(layout)
                                            .options(row.value.get().into_iter().map(
                                                |(key, label)| sapid::select_option(key, label),
                                            ))
                                            .on_value_change(move |value| {
                                                if let Some(value) = value {
                                                    choose_layout(&edit, current.get(), &value)
                                                }
                                            })
                                    }),
                            )),
                            master_controls::controls(session.clone(), current),
                            section_fields(session.clone()),
                            text().class("property-label").content("Speaker notes"),
                            sapid::textarea()
                                .theme(crate::components::ui::theme())
                                .name("Speaker notes")
                                .rows(4)
                                .value(notes)
                                .on_value_change(move |value| {
                                    edit_slide(&edit_notes, current.get(), |slide| {
                                        slide["notes"] = value.into()
                                    })
                                }),
                            sapid::button()
                                .theme(crate::components::ui::theme())
                                .class("slide-content-toggle")
                                .label("Content")
                                .on_press(move || content_open.revise(|value| *value = !*value)),
                            when(content_open, move || {
                                let edit_title = edit_title.clone();
                                let edit_body = edit_body.clone();
                                col().class("slide-content-fields").fill((
                                    text().class("property-label").content("Slide title"),
                                    sapid::text_field()
                                        .theme(crate::components::ui::theme())
                                        .name("Slide title")
                                        .value(title)
                                        .on_value_change(move |value| {
                                            edit_slide(&edit_title, current.get(), |slide| {
                                                set_slide_text(slide, TextBoxRole::Title, &value)
                                            })
                                        }),
                                    text().class("property-label").content("Slide body"),
                                    sapid::textarea()
                                        .theme(crate::components::ui::theme())
                                        .name("Slide body")
                                        .rows(8)
                                        .value(body)
                                        .on_value_change(move |value| {
                                            edit_slide(&edit_body, current.get(), |slide| {
                                                set_slide_text(slide, TextBoxRole::Body, &value)
                                            })
                                        }),
                                ))
                            }),
                        )),
                )),
                text().class("status-bar").content(scope.bond(move || {
                    format!(
                        "Slide {} of {}",
                        current.get() + 1,
                        content.with(slide_count)
                    )
                })),
                when(objects, move || {
                    slide_objects(object_session.clone(), current)
                }),
                crate::components::comments_pane::CommentsPane(
                    scope.clone(),
                    auth,
                    id.clone(),
                    comments,
                ),
                crate::components::version_history::VersionHistory(
                    scope.clone(),
                    auth,
                    id.clone(),
                    versions,
                    session.version,
                ),
                crate::components::ai_assist::AiAssist(scope.clone(), auth, id.clone()),
            ))
            .show_in(scope)
    })
}

fn slide_objects(session: EditorSession, current: Cage<usize>) -> impl Widget {
    widget(move |scope| {
        let source = scope.cage(String::new());
        let url = scope.cage(String::new());
        let status = scope.cage(String::new());
        let shapes = session.clone();
        let image = session.clone();
        let chart = session.clone();
        let animation = session.clone();
        let apply = session.clone();
        col().class("slide-object-panel").fill((sapid::title(2).theme(crate::components::ui::theme()).content("Objects"),
            row().fill((sapid::button().theme(crate::components::ui::theme()).label("Insert rectangle").on_press(move||{let mut value=shapes.content.get();append_slide_element(&mut value,current.get(),json!({"type":"Shape","id":uuid::Uuid::new_v4(),"shape_type":"Rectangle","x":300.,"y":300.,"width":400.,"height":240.,"rotation":0.,"fill_color":"#DBEAFE","stroke_color":"#2563eb","stroke_width":2.}));shapes.edit(value);}),
                sapid::text_field().theme(crate::components::ui::theme()).name("Image URL").value(url).on_value_change(move|value|url.revise(|current|*current=value)),
                sapid::button().theme(crate::components::ui::theme()).label("Insert image").on_press(move||{let mut value=image.content.get();append_slide_element(&mut value,current.get(),json!({"type":"Image","id":uuid::Uuid::new_v4(),"url":url.get(),"alt_text":"Slide image","x":300.,"y":300.,"width":640.,"height":360.,"rotation":0.}));image.edit(value);}),
                sapid::button().theme(crate::components::ui::theme()).label("Insert chart").on_press(move||{let mut value=chart.content.get();append_slide_element(&mut value,current.get(),json!({"type":"Chart","id":uuid::Uuid::new_v4(),"chart_type":"Bar","x":800.,"y":400.,"width":800.,"height":400.,"data":{"labels":["A","B","C"],"datasets":[{"name":"Series 1","values":[12.,24.,18.],"color":"#2563eb"}]}}));chart.edit(value);}),
            )),
            slide_object_actions(animation, current, status),
            text().content("Canonical presentation JSON retains positions, images, charts, animations and theme metadata."),
            sapid::textarea().theme(crate::components::ui::theme()).name("Presentation JSON").rows(10).value(source).on_value_change(move|value|source.revise(|current|*current=value)),
            row().fill((sapid::button().theme(crate::components::ui::theme()).label("Load JSON").on_press({let session=session.clone();move||source.revise(|value|*value=serde_json::to_string_pretty(&session.content.get()).unwrap_or_default())}),
                sapid::button().theme(crate::components::ui::theme()).label("Apply JSON").on_press(move||match serde_json::from_str::<Value>(&source.get()){Ok(value)if value["slides"].is_array()=>{current.revise(|index|*index=0);apply.edit(value);status.revise(|value|value.clear());},Ok(_)=>status.revise(|value|*value="Expected an object containing slides".into()),Err(error)=>status.revise(|value|*value=error.to_string())}))),text().content(status),
        )).show_in(scope)
    })
}

#[cfg(test)]
mod glory_roundtrip_tests {
    use super::*;
    #[test]
    fn editing_text_preserves_geometry_formatting_and_slide_metadata() {
        let mut base = json!(syntra_doc_engine::Presentation::new("Deck".into()));
        base["slides"][0]["elements"] =
            json!([SlideElement::text_field(TextBoxRole::Title, "Original")]);
        base["slides"][0]["elements"][0]["content"][0]["text"] = json!("Original");
        base["slides"][0]["elements"][0]["content"][0]["font_family"] = json!("Georgia");
        base["slides"][0]["elements"][0]["content"][0]["underline"] = json!(true);
        base["slides"][0]["elements"][0]["x"] = json!(245.);
        base["slides"][0]["elements"][0]["rotation"] = json!(15.);
        base["slides"][0]["custom_metadata"] = json!({"preserve":"yes"});
        base["slides"][0]["transition"] = json!(Transition {
            duration_ms: Some(3500),
            ..Transition::preset("fade").unwrap()
        });
        let mut saved = base.clone();
        set_slide_text(
            &mut saved["slides"][0],
            TextBoxRole::Title,
            "Original edited",
        );
        assert_eq!(
            slide_text(&saved["slides"][0], TextBoxRole::Title),
            "Original edited"
        );
        assert_eq!(saved["slides"][0]["elements"][0]["x"], 245.);
        assert_eq!(saved["slides"][0]["elements"][0]["rotation"], 15.);
        assert_eq!(
            saved["slides"][0]["elements"][0]["content"][0]["font_family"],
            "Georgia"
        );
        assert_eq!(
            saved["slides"][0]["elements"][0]["content"][0]["underline"],
            true
        );
        assert_eq!(saved["slides"][0]["transition"]["duration_ms"], 3500);
        assert_eq!(
            saved["slides"][0]["custom_metadata"],
            base["slides"][0]["custom_metadata"]
        );
        serde_json::from_value::<syntra_doc_engine::Presentation>(saved).unwrap();
    }
}

fn slide_background_source(content: &Value, index: usize) -> String {
    slide_svg_layers(content, index, false)
}
fn slide_object_source(element: &Value) -> String {
    slide_svg(
        &json!({"metadata":{"slide_width":element["_canvas_width"].as_f64().unwrap_or(1920.),"slide_height":element["_canvas_height"].as_f64().unwrap_or(1080.)},"slides":[{"id":"6f6dd7e4-c5eb-4f12-9485-9ac0f3e25318","elements":[element],"background":{"Solid":"transparent"}}]}),
        0,
    )
}
#[cfg(test)]
mod external_render_tests {
    use super::*;
    use base64::Engine;
    #[test]
    fn malformed_table_is_visible_with_the_shared_diagnostic() {
        let table = json!({"type":"Table","id":"broken","cells":[]});
        let error =
            syntra_doc_engine::slides::render_table(&table, SlideColors::default().page(), |_| {
                Ok(())
            })
            .unwrap_err();
        let mut result = String::new();
        render_slide_element(
            &table,
            &mut result,
            &mut 0,
            Flip::default(),
            SlideColors::default().page(),
        );
        assert!(result.contains(&svg_escape(&error)));
    }
    fn decode(source: String) -> String {
        String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(source.split_once(',').unwrap().1)
                .unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn text_layout_wraps_styled_runs_at_the_box_width_and_preserves_paragraph_styles() {
        let runs = json!([
            {"text":"Wrapped & styled text", "font_size":20,"paragraph":{"index":0,"alignment":"right","line_height":1.25,"space_after_points":12}},
            {"text":"\n", "paragraph_break":true,"paragraph":{"index":1}},
            {"text":"Second paragraph", "font_size":20,"paragraph":{"index":1,"alignment":"center"}}
        ]);
        let svg = slide_text_svg(
            runs.as_array().unwrap(),
            30.,
            40.,
            "rotate(15 180 160)",
            300.,
            240.,
            &json!({"wrap":true,"vertical_alignment":"center","inset_left":2,"inset_right":3,"inset_top":4,"inset_bottom":5}),
        );
        assert!(svg.contains("<foreignObject x=\"30\" y=\"40\" width=\"300\" height=\"240\""));
        assert!(svg.contains("white-space:pre-wrap") && svg.contains("overflow-wrap:break-word"));
        assert!(svg.contains("justify-content:center") && svg.contains("padding:4px 3px 5px 2px"));
        assert!(svg.contains("text-align:right;line-height:1.5;margin:0pt 0 12pt 0"));
        assert!(svg.contains("text-align:center") && svg.contains("font-size:20pt"));
        assert!(svg.contains("Wrapped &amp; styled text"));
        assert_eq!(
            svg.matches("<span").count(),
            2,
            "the plain-text separator must not create an extra rendered line"
        );
    }
    #[test]
    fn imported_canvas_runs_geometry_and_crop_are_visible_in_svg() {
        let content = json!({"metadata":{"slide_width":1280,"slide_height":720},"slides":[{"background":syntra_doc_engine::slides::Background::linear("#112233","#FFFFFF",45),"elements":[
            {"type":"TextBox","x":80,"y":60,"width":1100,"height":80,"rotation":10,"content":[{"text":"A & B","bold":true,"font_family":"Georgia","color":"#336699","font_size":24},{"text":" title","italic":true,"underline":true}]},
            {"type":"Shape","shape_type":"Ellipse","x":80,"y":180,"width":240,"height":120,"fill_color":"#CC5500","rotation":15,"border":{"color":"#123456","width":2}},
            {"type":"Image","url":"data:image/png;base64,AA==","x":400,"y":180,"width":200,"height":100,"crop":{"left":0.1,"right":0.1,"top":0.05,"bottom":0},"rotation":30}
        ]}]});
        let svg = decode(slide_svg(&content, 0));
        assert!(svg.contains("viewBox=\"0 0 1280 720\""));
        assert!(svg.contains("<linearGradient") && svg.contains("#112233"));
        assert!(svg.contains("font-family:'Georgia'") && svg.contains("font-weight:bold"));
        assert!(svg.contains("A &amp; B") && svg.contains("text-decoration:underline"));
        assert!(svg.contains("<ellipse") && svg.contains("rotate(15"));
        assert!(svg.contains("<clipPath") && svg.contains("rotate(30"));
        let background = decode(slide_background_source(&content, 0));
        assert!(background.contains("<linearGradient"));
        assert!(!background.contains("A &amp; B"));
    }
    #[test]
    fn chart_preview_uses_the_imported_chart_kind_instead_of_always_bars() {
        let base = json!({"data":{"labels":["1","2","3"],"datasets":[{"values":[3,-2,5],"color":"#123456"},{"values":[1,2,4],"color":"#654321"}]}});
        for (kind, expected) in [
            ("Bar", "<rect"),
            ("Line", "<polyline"),
            ("Area", "<polygon"),
            ("Scatter", "<circle"),
            ("Pie", "A"),
            ("Doughnut", "<circle"),
        ] {
            let mut chart = base.clone();
            chart["chart_type"] = json!(kind);
            let svg = syntra_doc_engine::chart_render::render_chart_svg(&chart, 0., 0., 400., 200.);
            assert!(svg.contains(expected), "{kind}: {svg}");
            assert!(!svg.contains("NaN") && !svg.contains("inf"));
            if matches!(kind, "Line" | "Area") {
                assert!(svg.contains("#123456") && svg.contains("#654321"));
            }
        }
    }
}
