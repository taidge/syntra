use super::document_editor::{EditorSession, editor_header};
use crate::state::AuthState;
use glory::prelude::*;
use glory::style::AspectRatio;
use serde_json::{Value, json};
use syntra_doc_engine::slides::TextBoxRole;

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

fn canonical_transition(transition: &str) -> serde_json::Value {
    if transition == "none" {
        serde_json::Value::Null
    } else {
        let name = match transition {
            "fade" => "Fade",
            "slide" => "Slide",
            "zoom" => "Zoom",
            "flip" => "Flip",
            "push" => "Push",
            "dissolve" => "Dissolve",
            _ => "None",
        };
        serde_json::json!({"transition_type": name, "duration_ms": 500})
    }
}

fn text_box(id: serde_json::Value, text: &str, title: bool) -> serde_json::Value {
    serde_json::json!({
        "type": "TextBox", "id": id, "role": if title { TextBoxRole::Title } else { TextBoxRole::Body },
        "x": 120.0, "y": if title { 100.0 } else { 300.0 },
        "width": 1680.0, "height": if title { 160.0 } else { 600.0 }, "rotation": 0.0,
        "content": [{"text": text, "bold": title, "italic": false, "underline": false,
            "strikethrough": false, "font_family": null,
            "font_size": if title { 44.0 } else { 24.0 }, "color": null, "link": null}],
        "background_color": null, "border": null, "padding": 8.0
    })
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
        elements.push(text_box(
            json!(uuid::Uuid::new_v4()),
            text,
            role == TextBoxRole::Title,
        ));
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

fn add_default_animation(content: &mut serde_json::Value, slide: usize) -> bool {
    let Some(slide) = content
        .get_mut("slides")
        .and_then(|value| value.as_array_mut())
        .and_then(|slides| slides.get_mut(slide))
    else {
        return false;
    };
    let Some(target) = slide
        .get("elements")
        .and_then(|value| value.as_array())
        .and_then(|elements| elements.first())
        .and_then(|element| element.get("id"))
        .cloned()
    else {
        return false;
    };
    let Some(object) = slide.as_object_mut() else {
        return false;
    };
    let animations = object
        .entry("animations")
        .or_insert_with(|| serde_json::json!([]));
    let Some(animations) = animations.as_array_mut() else {
        return false;
    };
    let Ok(id) = serde_json::from_value(target) else {
        return false;
    };
    animations.push(serde_json::json!(
        syntra_doc_engine::slides::Animation::fade(id, animations.len() as u32 + 1)
    ));
    true
}

fn set_presentation_theme(content: &mut serde_json::Value, name: &str) {
    let theme = match name {
        "Midnight" => {
            serde_json::json!({"name":"Midnight","primary_color":"#38BDF8","secondary_color":"#020617","accent_colors":["#38BDF8","#A78BFA","#34D399","#FBBF24","#FB7185","#22D3EE"],"heading_font":"Aptos Display","body_font":"Aptos"})
        }
        "Editorial" => {
            serde_json::json!({"name":"Editorial","primary_color":"#B91C1C","secondary_color":"#292524","accent_colors":["#B91C1C","#C2410C","#A16207","#4D7C0F","#0F766E","#1D4ED8"],"heading_font":"Georgia","body_font":"Aptos"})
        }
        _ => {
            serde_json::json!({"name":"syntra Light","primary_color":"#2563EB","secondary_color":"#0F172A","accent_colors":["#2563EB","#7C3AED","#059669","#D97706","#DC2626","#0891B2"],"heading_font":"Aptos Display","body_font":"Aptos"})
        }
    };
    if let Some(object) = content.as_object_mut() {
        object.insert("theme".into(), theme);
    }
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use syntra_doc_engine::{Presentation, Slide, SlideLayout};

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
    rotation: f64,
    width: f64,
    height: f64,
    layout: &Value,
) -> String {
    // DrawingML fonts and paragraph spacing use points; slide bounds use
    // 96-dpi pixels. HTML inside the SVG lets the browser measure actual fonts
    // and wrap mixed styled runs instead of guessing character widths.
    const POINT: f64 = 96. / 72.;
    let number =
        |value: &Value, fallback: f64| value.as_f64().filter(|n| n.is_finite()).unwrap_or(fallback);
    let inset = |name| number(&layout[name], 0.).max(0.);
    let (left, right, top, bottom) = (
        inset("inset_left"),
        inset("inset_right"),
        inset("inset_top"),
        inset("inset_bottom"),
    );
    let wrap = if layout["wrap"].as_bool() == Some(false) {
        "pre"
    } else {
        "pre-wrap"
    };
    let vertical = match layout["vertical_alignment"].as_str() {
        Some("center") => "center",
        Some("bottom") => "flex-end",
        _ => "flex-start",
    };
    let mut paragraphs: Vec<(Value, String, f64, String)> = Vec::new();
    let mut paragraph_index = None;
    for run in runs {
        if run["paragraph_break"].as_bool() == Some(true) {
            continue;
        }
        let index = run["paragraph"]["index"].as_u64();
        if paragraphs.is_empty() || (index.is_some() && index != paragraph_index) {
            paragraphs.push((run["paragraph"].clone(), String::new(), 0., String::new()));
        }
        paragraph_index = index;
        let size = run["font_size"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.)
            .unwrap_or(28.)
            * POINT;
        let color = svg_escape(run["color"].as_str().unwrap_or("#111827"));
        let font = svg_escape(run["font_family"].as_str().unwrap_or("Arial,sans-serif"));
        let css_font = svg_escape(
            &run["font_family"]
                .as_str()
                .unwrap_or("Arial,sans-serif")
                .replace('\\', "\\\\")
                .replace('\'', "\\27 ")
                .replace(['\r', '\n'], " "),
        );
        if size > paragraphs.last().unwrap().2 {
            let paragraph = paragraphs.last_mut().unwrap();
            paragraph.2 = size;
            paragraph.3 = css_font.clone();
        }
        let bold = if run["bold"].as_bool() == Some(true) {
            "bold"
        } else {
            "normal"
        };
        let italic = if run["italic"].as_bool() == Some(true) {
            "italic"
        } else {
            "normal"
        };
        let decorations = [
            ("underline", "underline"),
            ("strikethrough", "line-through"),
        ]
        .iter()
        .filter(|(key, _)| run[*key].as_bool() == Some(true))
        .map(|(_, value)| *value)
        .collect::<Vec<_>>()
        .join(" ");
        for (line, text) in run["text"]
            .as_str()
            .unwrap_or_default()
            .split('\n')
            .enumerate()
        {
            if line > 0 {
                if index.is_some() {
                    paragraphs.last_mut().unwrap().1.push_str("<br/>");
                } else {
                    paragraphs.push((Value::Null, String::new(), size, css_font.clone()));
                }
            }
            paragraphs.last_mut().unwrap().1.push_str(&format!("<span font-family=\"{font}\" font-weight=\"{bold}\" text-decoration=\"{decorations}\" style=\"font-family:'{css_font}',sans-serif;font-size:{size}px;font-weight:{bold};font-style:{italic};text-decoration:{decorations};color:{color}\">{}</span>", svg_escape(text)));
        }
    }
    let mut result = format!(
        "<foreignObject x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" transform=\"rotate({rotation} {} {})\" overflow=\"visible\"><div xmlns=\"http://www.w3.org/1999/xhtml\" style=\"box-sizing:border-box;width:100%;height:100%;padding:{top}px {right}px {bottom}px {left}px;display:flex;flex-direction:column;justify-content:{vertical};white-space:{wrap};overflow-wrap:break-word;overflow:visible\">",
        x + width / 2.,
        y + height / 2.
    );
    for (style, text, size, paragraph_font) in paragraphs {
        let alignment = match style["alignment"].as_str() {
            Some("center") => "center",
            Some("right") => "right",
            Some("justify") => "justify",
            _ => "left",
        };
        let line_height = style["line_height_points"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.)
            .map(|n| format!("{}px", n * POINT))
            // DrawingML percentages scale the default 120% text line, rather
            // than the font's em. Keep the paragraph's own font size explicit
            // so mixed-size spans do not inherit the browser's 16px strut.
            .unwrap_or_else(|| (number(&style["line_height"], 1.0).max(0.1) * 1.2).to_string());
        let before = number(&style["space_before_points"], 0.).max(0.) * POINT;
        let after = number(&style["space_after_points"], 0.).max(0.) * POINT;
        let configured_line = style["line_height_points"]
            .as_f64()
            .filter(|n| n.is_finite() && *n > 0.)
            .map(|n| n * POINT)
            .unwrap_or(size * number(&style["line_height"], 1.).max(0.1) * 1.2);
        // CSS splits added leading around the glyph box; DrawingML places it
        // before the baseline. Shift ink without adding paragraph flow height.
        let baseline_shift = (configured_line - size * 1.2) / 2.;
        result.push_str(&format!("<div style=\"position:relative;top:{baseline_shift}px;flex:0 0 auto;min-width:0;font-family:'{paragraph_font}',sans-serif;font-size:{}px;text-align:{alignment};line-height:{line_height};margin:{before}px 0 {after}px 0\">{}</div>",size.max(1.), if text.is_empty() { "<br/>" } else { &text }));
    }
    result.push_str("</div></foreignObject>");
    result
}
fn slide_chart_svg(element: &Value, x: f64, y: f64, width: f64, height: f64) -> String {
    syntra_doc_engine::chart_render::render_chart_svg(element, x, y, width, height)
}
fn slide_svg(content: &Value, index: usize) -> String {
    use base64::Engine;
    let (canvas_width, canvas_height) = slide_size(content);
    let Some(slide_value) = content.pointer(&format!("/slides/{index}")) else {
        return String::new();
    };
    let background = &slide_value["background"];
    let color = background["Solid"].as_str().unwrap_or("#FFFFFF");
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{canvas_width}\" height=\"{canvas_height}\" viewBox=\"0 0 {canvas_width} {canvas_height}\"><rect width=\"100%\" height=\"100%\" fill=\"{}\"/>",
        svg_escape(color)
    );
    if let Some(url) = background["Image"].as_str() {
        svg.push_str(&format!(
            "<image href=\"{}\" width=\"100%\" height=\"100%\" preserveAspectRatio=\"none\"/>",
            svg_escape(url)
        ));
    }
    if let Some(stops) = background["Gradient"].as_array() {
        let first = svg_escape(stops.first().and_then(Value::as_str).unwrap_or("#FFFFFF"));
        let last = svg_escape(stops.get(1).and_then(Value::as_str).unwrap_or("#000000"));
        let angle = stops
            .get(2)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .unwrap_or(0.);
        svg.push_str(&format!("<defs><linearGradient id=\"background\" gradientTransform=\"rotate({angle} .5 .5)\"><stop offset=\"0%\" stop-color=\"{first}\"/><stop offset=\"100%\" stop-color=\"{last}\"/></linearGradient></defs><rect width=\"100%\" height=\"100%\" fill=\"url(#background)\"/>"));
    }
    let elements = content
        .pointer(&format!("/slides/{index}/elements"))
        .and_then(Value::as_array);
    let mut flat = Vec::new();
    collect_slide_objects(
        elements.map(Vec::as_slice).unwrap_or_default(),
        "preview",
        &mut flat,
    );
    for (element_index, (_, element)) in flat.iter().enumerate() {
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
        let transform = format!("rotate({rotation} {} {})", x + width / 2., y + height / 2.);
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
                        "Arrow" => {
                            syntra_doc_engine::slides::default_right_arrow_points(width, height)
                        }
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
                        rotation,
                        width,
                        height,
                        &element["text_layout"].as_object().map(|_| element["text_layout"].clone()).unwrap_or_else(|| json!({"inset_left":num("padding",0.),"inset_right":num("padding",0.),"inset_top":num("padding",0.),"inset_bottom":num("padding",0.)})),
                    ));
                }
            }
            "Image" => {
                let url = svg_escape(element["url"].as_str().unwrap_or_default());
                let crop = |key: &str| element["crop"][key].as_f64().unwrap_or(0.).clamp(0., 0.99);
                let (left, right, top, bottom) =
                    (crop("left"), crop("right"), crop("top"), crop("bottom"));
                let iw = width / (1. - left - right).max(0.01);
                let ih = height / (1. - top - bottom).max(0.01);
                svg.push_str(&format!("<defs><clipPath id=\"crop{element_index}\"><rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\"/></clipPath></defs><g transform=\"{transform}\"><g clip-path=\"url(#crop{element_index})\"><image href=\"{url}\" x=\"{}\" y=\"{}\" width=\"{iw}\" height=\"{ih}\" preserveAspectRatio=\"none\"/></g></g>",x-iw*left,y-ih*top));
            }
            "Chart" => svg.push_str(&slide_chart_svg(element, x, y, width, height)),
            "Video" => {
                svg.push_str(&format!("<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" fill=\"#111827\"/><text x=\"{}\" y=\"{}\" fill=\"white\" font-size=\"24\">Video</text>",x+10.,y+30.));
            }
            _ => {}
        }
    }
    if elements.is_none_or(Vec::is_empty) {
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

fn slides_command(session: &EditorSession, current: Cage<usize>, command: &str) {
    let mut content = session.content.get();
    let Some(slides) = content["slides"].as_array_mut() else {
        return;
    };
    let pos = current.get().min(slides.len().saturating_sub(1));
    match command {
        "new-slide" => {
            slides.push(json!(syntra_doc_engine::Slide::new(
                syntra_doc_engine::SlideLayout::TitleAndContent
            )));
            current.revise(|value| *value = slides.len() - 1);
        }
        "duplicate-slide" => {
            if let Some(mut slide) = slides.get(pos).cloned() {
                slide["id"] = json!(uuid::Uuid::new_v4());
                slides.insert(pos + 1, slide);
                current.revise(|value| *value = pos + 1);
            }
        }
        "delete-slide" if slides.len() > 1 => {
            slides.remove(pos);
            current.revise(|value| *value = pos.min(slides.len() - 1));
        }
        "move-up" if pos > 0 => {
            slides.swap(pos, pos - 1);
            current.revise(|value| *value = pos - 1);
        }
        "move-down" if pos + 1 < slides.len() => {
            slides.swap(pos, pos + 1);
            current.revise(|value| *value = pos + 1);
        }
        _ => return,
    }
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
            value["slides"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(index, slide)| (index, slide_text(slide, TextBoxRole::Title)))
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
                value["slides"][current.get()]["background"]["Solid"]
                    .as_str()
                    .unwrap_or("#ffffff")
                    .to_owned()
            })
        });
        let transition = scope.bond(move || {
            content.with(|value| {
                Some(
                    value["slides"][current.get()]["transition"]["transition_type"]
                        .as_str()
                        .unwrap_or("none")
                        .to_ascii_lowercase(),
                )
            })
        });
        let layout = scope.bond(move || {
            content.with(|value| Some(slide_layout(&value["slides"][current.get()])))
        });
        let preview = scope.bond(move || slide_background_source(&content.get(), current.get()));
        let render_objects = scope.bond(move || {
            let value = content.get();
            let mut items = Vec::new();
            collect_slide_objects(
                value
                    .pointer(&format!("/slides/{}/elements", current.get()))
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                "slide",
                &mut items,
            );
            let (width, height) = slide_size(&value);
            for (_, item) in &mut items {
                item["_canvas_width"] = json!(width);
                item["_canvas_height"] = json!(height);
            }
            items
        });
        let edit_title = session.clone();
        let edit_body = session.clone();
        let edit_notes = session.clone();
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
                    "Slides",
                    &["pptx", "pdf", "odp", "html"],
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
                                .default_value(Some("current".into()))
                                .options([sapid::select_option("current", "syntra Light")])
                                .enabled(false),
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
                                text().class("property-label").content("Transition"),
                                sapid::native_select("slide-transition")
                                    .theme(crate::components::ui::theme())
                                    .name("Transition")
                                    .value(transition)
                                    .options(
                                        [
                                            "none", "fade", "slide", "zoom", "flip", "push",
                                            "dissolve",
                                        ]
                                        .map(|key| sapid::select_option(key, key)),
                                    )
                                    .on_value_change(move |value| {
                                        if let Some(value) = value {
                                            edit_slide(&edit_transition, current.get(), |slide| {
                                                slide["transition"] = canonical_transition(&value)
                                            })
                                        }
                                    }),
                                text().class("property-label").content("Slide layout"),
                                sapid::native_select("slide-layout")
                                    .theme(crate::components::ui::theme())
                                    .name("Slide layout")
                                    .value(layout)
                                    .options(
                                        [
                                            "title-body",
                                            "title-slide",
                                            "title-only",
                                            "two-column",
                                            "section-header",
                                            "blank",
                                        ]
                                        .map(|key| sapid::select_option(key, key)),
                                    )
                                    .on_value_change(move |value| {
                                        if let Some(value) = value {
                                            edit_slide(&edit_layout, current.get(), |slide| {
                                                slide["layout"] = json!(canonical_layout(&value))
                                            })
                                        }
                                    }),
                            )),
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
        let theme = session.clone();
        col().class("slide-object-panel").fill((sapid::title(2).theme(crate::components::ui::theme()).content("Objects & theme"),
            row().fill((sapid::button().theme(crate::components::ui::theme()).label("Insert rectangle").on_press(move||{let mut value=shapes.content.get();append_slide_element(&mut value,current.get(),json!({"type":"Shape","id":uuid::Uuid::new_v4(),"shape_type":"Rectangle","x":300.,"y":300.,"width":400.,"height":240.,"rotation":0.,"fill_color":"#DBEAFE","stroke_color":"#2563eb","stroke_width":2.}));shapes.edit(value);}),
                sapid::text_field().theme(crate::components::ui::theme()).name("Image URL").value(url).on_value_change(move|value|url.revise(|current|*current=value)),
                sapid::button().theme(crate::components::ui::theme()).label("Insert image").on_press(move||{let mut value=image.content.get();append_slide_element(&mut value,current.get(),json!({"type":"Image","id":uuid::Uuid::new_v4(),"url":url.get(),"alt_text":"Slide image","x":300.,"y":300.,"width":640.,"height":360.,"rotation":0.}));image.edit(value);}),
                sapid::button().theme(crate::components::ui::theme()).label("Insert chart").on_press(move||{let mut value=chart.content.get();append_slide_element(&mut value,current.get(),json!({"type":"Chart","id":uuid::Uuid::new_v4(),"chart_type":"Bar","x":800.,"y":400.,"width":800.,"height":400.,"data":{"labels":["A","B","C"],"datasets":[{"name":"Series 1","values":[12.,24.,18.],"color":"#2563eb"}]}}));chart.edit(value);}),
                sapid::button().theme(crate::components::ui::theme()).label("Animate first object").on_press(move||{let mut value=animation.content.get();add_default_animation(&mut value,current.get());animation.edit(value);}),
                sapid::native_select("presentation-theme").theme(crate::components::ui::theme()).name("Theme").options(["syntra Light","Midnight","Editorial"].map(|key|sapid::select_option(key,key))).on_value_change(move|value|if let Some(value)=value{let mut next=theme.content.get();set_presentation_theme(&mut next,&value);theme.edit(next);})
            )),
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
            json!([text_box(json!(uuid::Uuid::new_v4()), "Original", true)]);
        base["slides"][0]["elements"][0]["content"][0]["text"] = json!("Original");
        base["slides"][0]["elements"][0]["content"][0]["font_family"] = json!("Georgia");
        base["slides"][0]["elements"][0]["content"][0]["underline"] = json!(true);
        base["slides"][0]["elements"][0]["x"] = json!(245.);
        base["slides"][0]["elements"][0]["rotation"] = json!(15.);
        base["slides"][0]["custom_metadata"] = json!({"preserve":"yes"});
        base["slides"][0]["transition"] = json!({"transition_type":"Fade","duration_ms":3500});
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
    slide_svg(
        &json!({"metadata":content["metadata"],"slides":[{"background":content.pointer(&format!("/slides/{index}/background")),"elements":[{"type":"background"}]}]}),
        0,
    )
}
fn slide_object_source(element: &Value) -> String {
    slide_svg(
        &json!({"metadata":{"slide_width":element["_canvas_width"].as_f64().unwrap_or(1920.),"slide_height":element["_canvas_height"].as_f64().unwrap_or(1080.)},"slides":[{"id":"6f6dd7e4-c5eb-4f12-9485-9ac0f3e25318","elements":[element],"background":{"Solid":"transparent"}}]}),
        0,
    )
}
fn collect_slide_objects(elements: &[Value], prefix: &str, result: &mut Vec<(String, Value)>) {
    for (index, element) in elements.iter().enumerate() {
        let key = format!(
            "{prefix}-{}",
            element["id"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| index.to_string())
        );
        if element["type"] == "Table" {
            if let Err(error) = syntra_doc_engine::slides::render_table(element, |cell| {
                result.push((
                    format!("{key}-{}", cell["id"].as_str().unwrap_or_default()),
                    cell,
                ));
                Ok(())
            }) {
                result.push((key, text_box(element["id"].clone(), &error, false)));
            }
        } else if element["type"] == "Group" {
            collect_slide_objects(
                element["elements"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                &key,
                result,
            );
        } else {
            result.push((key, element.clone()));
        }
    }
}

#[cfg(test)]
mod external_render_tests {
    use super::*;
    use base64::Engine;
    #[test]
    fn malformed_table_is_visible_with_the_shared_diagnostic() {
        let table = json!({"type":"Table","id":"broken","cells":[]});
        let error = syntra_doc_engine::slides::render_table(&table, |_| Ok(())).unwrap_err();
        let mut result = vec![];
        collect_slide_objects(&[table], "test", &mut result);
        assert_eq!(result[0].1["content"][0]["text"], error);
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
            15.,
            300.,
            240.,
            &json!({"wrap":true,"vertical_alignment":"center","inset_left":2,"inset_right":3,"inset_top":4,"inset_bottom":5}),
        );
        assert!(svg.contains("<foreignObject x=\"30\" y=\"40\" width=\"300\" height=\"240\""));
        assert!(svg.contains("white-space:pre-wrap") && svg.contains("overflow-wrap:break-word"));
        assert!(svg.contains("justify-content:center") && svg.contains("padding:4px 3px 5px 2px"));
        assert!(svg.contains("text-align:right;line-height:1.5;margin:0px 0 16px 0"));
        assert!(svg.contains("text-align:center") && svg.contains("font-size:26.666"));
        assert!(svg.contains("Wrapped &amp; styled text"));
        assert_eq!(
            svg.matches("<span").count(),
            2,
            "the plain-text separator must not create an extra rendered line"
        );
    }
    #[test]
    fn imported_canvas_runs_geometry_and_crop_are_visible_in_svg() {
        let content = json!({"metadata":{"slide_width":1280,"slide_height":720},"slides":[{"background":{"Gradient":["#112233","#FFFFFF",45]},"elements":[
            {"type":"TextBox","x":80,"y":60,"width":1100,"height":80,"rotation":10,"content":[{"text":"A & B","bold":true,"font_family":"Georgia","color":"#336699","font_size":24},{"text":" title","italic":true,"underline":true}]},
            {"type":"Shape","shape_type":"Ellipse","x":80,"y":180,"width":240,"height":120,"fill_color":"#CC5500","rotation":15,"border":{"color":"#123456","width":2}},
            {"type":"Image","url":"data:image/png;base64,AA==","x":400,"y":180,"width":200,"height":100,"crop":{"left":0.1,"right":0.1,"top":0.05,"bottom":0},"rotation":30}
        ]}]});
        let svg = decode(slide_svg(&content, 0));
        assert!(svg.contains("viewBox=\"0 0 1280 720\""));
        assert!(svg.contains("<linearGradient") && svg.contains("#112233"));
        assert!(svg.contains("font-family=\"Georgia\"") && svg.contains("font-weight=\"bold\""));
        assert!(svg.contains("A &amp; B") && svg.contains("text-decoration=\"underline\""));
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
            let svg = slide_chart_svg(&chart, 0., 0., 400., 200.);
            assert!(svg.contains(expected), "{kind}: {svg}");
            assert!(!svg.contains("NaN") && !svg.contains("inf"));
            if matches!(kind, "Line" | "Area") {
                assert!(svg.contains("#123456") && svg.contains("#654321"));
            }
        }
    }
}
