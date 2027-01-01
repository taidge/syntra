//! Master text controls edit the sparse definition, never its inherited preview.
use super::*;
use syntra_doc_engine::slides::TextStyle;

pub(crate) fn sync_runs(page: &mut Value, slide: &Slide) {
    sync_elements(page, "elements", &slide.elements);
}

fn sync_elements(owner: &mut Value, key: &str, elements: &[SlideElement]) {
    let Some(nodes) = owner.get_mut(key).and_then(Value::as_array_mut) else {
        return;
    };
    for (node, element) in nodes.iter_mut().zip(elements) {
        match element {
            SlideElement::Group(group) => sync_elements(node, "elements", &group.elements),
            SlideElement::TextBox(tb) => sync_content(node, &tb.content),
            SlideElement::Table(table) => {
                if let Some(cells) = node["cells"].as_array_mut() {
                    for (raw, cell) in cells.iter_mut().zip(&table.cells) {
                        sync_content(raw, &cell.content);
                    }
                }
            }
            _ => {}
        }
    }
}

fn sync_content(node: &mut Value, runs: &[syntra_doc_engine::slides::SlideTextRun]) {
    let Some(content) = node["content"].as_array_mut() else {
        return;
    };
    for (raw, run) in content.iter_mut().zip(runs) {
        if run.source.is_none() {
            continue;
        }
        let Ok(data) = serde_json::to_string(run).and_then(|s| serde_json::from_str::<Value>(&s))
        else {
            continue;
        };
        for key in [
            "bold",
            "italic",
            "underline",
            "strikethrough",
            "color",
            "font_family",
            "font_size",
            "source",
        ] {
            if raw[key] != data[key] {
                raw[key] = data[key].clone();
            }
        }
        if let Some(fields) = data["paragraph"].as_object() {
            for (key, value) in fields {
                if raw["paragraph"][key] != *value {
                    raw["paragraph"][key] = value.clone();
                }
            }
        }
    }
}

fn apply(doc: &mut Value, id: u32, kind: &str, level: u8, style: TextStyle) -> Result<(), String> {
    let mut deck = Presentation::deserialize(&*doc).map_err(|e| e.to_string())?;
    deck.set_master_text_style(id, kind, level, style)?;
    let (i, master) = deck
        .masters
        .iter()
        .enumerate()
        .find(|(_, m)| m.id == id)
        .ok_or("Missing master")?;
    let node = &mut doc["masters"][i];
    if master.text_styles.is_empty() {
        node.as_object_mut().unwrap().remove("text_styles");
    } else {
        node["text_styles"] = json!(master.text_styles);
    }
    sync_deck(doc, &deck);
    Ok(())
}

fn sync_deck(doc: &mut Value, deck: &Presentation) {
    if let Some(nodes) = doc["masters"].as_array_mut() {
        for (raw, master) in nodes.iter_mut().zip(&deck.masters) {
            sync_elements(raw, "decorations", &master.decorations);
            if let Some(layouts) = raw["layouts"].as_array_mut() {
                for (node, layout) in layouts.iter_mut().zip(&master.layouts) {
                    sync_elements(node, "decorations", &layout.decorations);
                }
            }
        }
    }
    if let Some(pages) = doc["slides"].as_array_mut() {
        for (raw, page) in pages.iter_mut().zip(&deck.slides) {
            sync_runs(raw, page);
        }
    }
}

pub(crate) fn set_theme(doc: &mut Value, theme: Value) {
    if let Ok(mut deck) = Presentation::deserialize(&*doc)
        && let Ok(style) = syntra_doc_engine::slides::PresentationTheme::deserialize(&theme)
    {
        deck.set_theme(style);
        sync_deck(doc, &deck);
    }
    doc["theme"] = theme;
}

fn choice(
    name: &'static str,
    values: &'static [(&'static str, &'static str)],
    value: Cage<String>,
) -> impl Widget {
    col().fill((
        text().class("property-label").content(name),
        sapid::native_select(name.replace(' ', "-"))
            .theme(crate::components::ui::theme())
            .name(name)
            .value(value.map(|v| Some(v.clone())))
            .options(
                values
                    .iter()
                    .map(|&(key, label)| sapid::select_option(key, label)),
            )
            .on_value_change(move |v| {
                if let Some(v) = v {
                    value.revise(|old| *old = v)
                }
            }),
    ))
}

fn style_editor(session: EditorSession, id: u32, key: String, source: Value) -> impl Widget {
    widget(move |scope| {
        let style = TextStyle::deserialize(&source).unwrap_or_default();
        let family = scope.cage(style.font_family.clone().unwrap_or_default());
        let size = scope.cage(style.font_size.map(|v| v.to_string()).unwrap_or_default());
        let color = scope.cage(
            style
                .color
                .as_ref()
                .map(|s| s.base().to_owned())
                .unwrap_or_default(),
        );
        let align = scope.cage(style.alignment.clone().unwrap_or_else(|| "inherit".into()));
        let [rtl, bold, italic, underline, strike] = [
            style.rtl,
            style.bold,
            style.italic,
            style.underline,
            style.strikethrough,
        ]
        .map(|v| scope.cage(v.map(|b| b.to_string()).unwrap_or_else(|| "inherit".into())));
        let change = session.clone();
        let status = scope.cage(String::new());
        let key = key.clone();
        const OPTIONS: &[(&str, &str)] =
            &[("inherit", "Inherit"), ("true", "On"), ("false", "Off")];
        col()
            .fill((
                text().content(
                    "Leave fields blank to inherit. Use +mj-lt or +mn-lt for theme fonts.",
                ),
                field("Master font family".into(), family),
                field("Master font size".into(), size),
                field("Master text color".into(), color),
                row().fill((
                    choice("Master bold", OPTIONS, bold),
                    choice("Master italic", OPTIONS, italic),
                )),
                row().fill((
                    choice("Master underline", OPTIONS, underline),
                    choice("Master strike", OPTIONS, strike),
                )),
                choice(
                    "Master paragraph direction",
                    &[
                        ("inherit", "Inherit"),
                        ("false", "Left to right"),
                        ("true", "Right to left"),
                    ],
                    rtl,
                ),
                choice(
                    "Master alignment",
                    &[
                        ("inherit", "Inherit"),
                        ("left", "Left"),
                        ("center", "Center"),
                        ("right", "Right"),
                        ("justify", "Justify"),
                    ],
                    align,
                ),
                sapid::button()
                    .theme(crate::components::ui::theme())
                    .label("Apply master text style")
                    .on_press(move || {
                        let Some((kind, level)) = key.split_once('-') else {
                            return;
                        };
                        let Ok(level) = level.parse::<u8>() else {
                            return;
                        };
                        let mut next = style.clone();
                        let font = family.get().trim().to_owned();
                        next.font_family = (!font.is_empty()).then_some(font);
                        let input = size.get();
                        next.font_size = if input.trim().is_empty() {
                            None
                        } else {
                            let Ok(n) = input.trim().parse::<f32>() else {
                                status.revise(|s| *s = "Enter a size in points.".into());
                                return;
                            };
                            Some(n)
                        };
                        let fill = color.get().trim().to_owned();
                        next.color = if next.color.as_ref().is_some_and(|c| c.base() == fill) {
                            next.color.take()
                        } else if fill.is_empty() {
                            None
                        } else if syntra_doc_engine::slides::is_scheme_color(&fill)
                            || syntra_doc_engine::slides::DrawingColor::from_css(&fill).is_some()
                        {
                            Some(fill.into())
                        } else {
                            status.revise(|s| {
                                *s = "Use a hex color or a theme color such as tx1 or accent1."
                                    .into()
                            });
                            return;
                        };
                        let value = align.get();
                        next.alignment = (value != "inherit").then_some(value);
                        [
                            next.rtl,
                            next.bold,
                            next.italic,
                            next.underline,
                            next.strikethrough,
                        ] = [rtl, bold, italic, underline, strike].map(|v| v.get().parse().ok());
                        let mut doc = change.content.get();
                        match apply(&mut doc, id, kind, level, next) {
                            Ok(()) => {
                                status.revise(String::clear);
                                change.edit(doc);
                            }
                            Err(e) => status.revise(|s| *s = e),
                        }
                    }),
                text().content(status),
            ))
            .show_in(scope)
    })
}

pub(super) fn controls(
    session: EditorSession,
    id: u32,
    styles: Value,
    selected: Cage<String>,
) -> impl Widget {
    widget(move |scope| {
        let options = [("title", "Title"), ("body", "Body"), ("other", "Other")]
            .into_iter()
            .flat_map(|(kind, name)| {
                (0..=9).map(move |i| {
                    let label = if i == 0 {
                        format!("{name} default")
                    } else {
                        format!("{name} level {i}")
                    };
                    sapid::select_option(format!("{kind}-{i}"), label)
                })
            });
        let values = styles.clone();
        let edit = session.clone();
        col()
            .fill((
                text().class("property-label").content("Master text style"),
                sapid::native_select("master-text-style")
                    .theme(crate::components::ui::theme())
                    .name("Master text style")
                    .value(selected.map(|v| Some(v.clone())))
                    .options(options)
                    .on_value_change(move |v| {
                        if let Some(v) = v {
                            selected.revise(|key| *key = v)
                        }
                    }),
                each(selected.map(|v| vec![v.clone()]))
                    .key(Clone::clone)
                    .children(move |row| {
                        let key = row.value.get();
                        let (kind, level) = key.split_once('-').unwrap();
                        let style = values[kind][level].clone();
                        style_editor(edit.clone(), id, key, style)
                    }),
            ))
            .show_in(scope)
    })
}
