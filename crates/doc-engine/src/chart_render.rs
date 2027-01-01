//! Shared, self-contained chart drawing for the editor and print/export paths.
//! It consumes the serialized chart model so Calc and Slides use identical axes,
//! legends and labels, while keeping the numeric data independently editable.
use serde_json::Value;

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn number(value: &Value, fallback: f64) -> f64 {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .unwrap_or(fallback)
        .clamp(-1e100, 1e100)
}
fn color(value: &Value, fallback: &str, layer: Option<crate::slides::LayerColors<'_>>) -> String {
    use crate::slides::DrawingColor;
    let projected = layer.and_then(|c| c.chart_color(value));
    projected
        .as_deref()
        .or_else(|| value.as_str())
        .and_then(DrawingColor::from_css)
        .map(DrawingColor::css)
        .unwrap_or_else(|| fallback.into())
}
fn label_number(value: f64, format: Option<&str>) -> String {
    if let Some(code) =
        format.filter(|code| !code.is_empty() && !code.eq_ignore_ascii_case("General"))
    {
        return crate::calc::format_display_value(&value.to_string(), code).text;
    }
    if (value - value.round()).abs() < 1e-8 {
        format!("{value:.0}")
    } else {
        format!("{value:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}
fn nice_step(value: f64) -> f64 {
    let exponent = value.max(1e-12).log10().floor();
    let base = 10f64.powf(exponent);
    let fraction = value / base;
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .find(|n| *n >= fraction)
        .unwrap_or(10.)
        * base
}

fn scatter_x(dataset: &Value, index: usize) -> Option<f64> {
    match &dataset["x_values"] {
        Value::Null => Some((index + 1) as f64),
        xs => xs
            .get(index)?
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-1e100, 1e100)),
    }
}

fn direction(axis: &Value, t: f64) -> f64 {
    if axis["reversed"] == true { 1. - t } else { t }
}

struct ScatterScale {
    min: f64,
    max: f64,
    step: f64,
}
impl ScatterScale {
    fn new(axis: &Value, xs: impl Iterator<Item = f64>) -> Self {
        let (mut lo, mut hi) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
        if !lo.is_finite() {
            (lo, hi) = (0., 1.);
        }
        if lo == hi {
            let pad = (lo.abs() * 0.1).max(1.);
            lo -= pad;
            hi += pad;
        }
        let min = number(&axis["minimum"], lo);
        let max = number(&axis["maximum"], hi);
        let (min, max) = if min < max { (min, max) } else { (lo, hi) };
        let step = number(&axis["major_unit"], nice_step((max - min) / 6.));
        Self {
            min,
            max,
            step: if step > 0. { step } else { max - min },
        }
    }
    fn position(&self, axis: &Value, x: f64) -> f64 {
        direction(axis, (x - self.min) / (self.max - self.min))
    }
}

struct DataLabel<'a> {
    text: String,
    ink: Option<String>,
    position: &'a str,
}

fn data_label<'a>(
    element: &'a Value,
    s: usize,
    i: usize,
    value: f64,
    total: f64,
    label_budget: &mut usize,
) -> Option<DataLabel<'a>> {
    let data = &element["data"];
    let style = &data["presentation"];
    let key = i.to_string();
    let series = &style["series_labels"][s];
    let chart = &style["labels"];
    let scopes = [
        &series["points"][&key],
        &series["defaults"],
        &chart["points"][&key],
        &chart["defaults"],
    ];
    let attr = |name: &str| {
        scopes
            .iter()
            .map(|v| &v[name])
            .find(|v| !v.is_null())
            .unwrap_or(&Value::Null)
    };
    if attr("delete") == true || *label_budget == 0 {
        return None;
    }
    let format = scopes.iter().find(|v| v["number_format"].is_string());
    let codes = &style["value_formats"][s];
    let code = if format.is_none_or(|f| f["source_linked"] == true) {
        codes[i].as_str().or_else(|| codes[0].as_str())
    } else {
        format.and_then(|f| f["number_format"].as_str())
    };
    *label_budget = label_budget.saturating_sub(code.map_or(0, str::len));
    if *label_budget == 0 {
        return None;
    }
    let mut parts = Vec::new();
    let mut ink = None;
    if attr("show_series") == true {
        parts.push(
            data["datasets"][s]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
    }
    if attr("show_category") == true {
        if element["chart_type"] == "Scatter" {
            if let Some(x) = scatter_x(&data["datasets"][s], i) {
                parts.push(label_number(
                    x,
                    style["category_axis"]["number_format"].as_str(),
                ));
            }
        } else if let Some(label) = data["labels"].get(i).and_then(Value::as_str) {
            parts.push(label.to_owned());
        }
    }
    let mut add_number = |v: f64, pattern: &str| {
        let display = crate::calc::format_display_in_system(
            &v.to_string(),
            pattern,
            style["date1904"] == true,
        );
        if !display.text.is_empty() {
            parts.push(display.text);
            ink = display.color;
        }
    };
    if attr("show_value") == true {
        add_number(value, code.unwrap_or("General"));
    }
    if attr("show_percent") == true && total > 0. {
        let percent = code.filter(|c| c.contains('%')).unwrap_or("0%");
        add_number(value / total, percent);
    }
    if parts.is_empty() {
        return None;
    }
    let text = parts.join(attr("separator").as_str().unwrap_or(" "));
    // A single shared title or format can be repeated across many points.
    *label_budget = label_budget.saturating_sub(text.len() + text.lines().count() * 180);
    if *label_budget == 0 {
        return None;
    }
    Some(DataLabel {
        text,
        ink,
        position: attr("position").as_str().unwrap_or(""),
    })
}

/// Render chart geometry and semantic labels. All user strings are XML escaped.
pub fn render_chart_svg(element: &Value, x: f64, y: f64, width: f64, height: f64) -> String {
    oriented_chart_svg(element, x, y, width, height, Default::default(), None)
}

pub fn oriented_chart_svg(
    element: &Value,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    reflection: crate::slides::Flip,
    layer: Option<crate::slides::LayerColors<'_>>,
) -> String {
    let color = |v: &Value, fallback: &str| color(v, fallback, layer);
    let upright = reflection.text_style();
    let data = &element["data"];
    let style = &data["presentation"];
    let datasets = data["datasets"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let labels = data["labels"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let values: Vec<Vec<f64>> = datasets
        .iter()
        .take(100)
        .map(|s| {
            s["values"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .take(10000)
                .map(|n| number(n, 0.))
                .collect()
        })
        .collect();
    if values.iter().map(Vec::len).sum::<usize>() > 10000 || width <= 0. || height <= 0. {
        return String::new();
    }
    let palette = [
        "#336699", "#D97706", "#16A34A", "#9333EA", "#0891B2", "#DC2626",
    ];
    let series_color = |i: usize| {
        color(
            &datasets.get(i).unwrap_or(&Value::Null)["color"],
            palette[i % palette.len()],
        )
    };
    let vary_colors = style.is_null() || style["vary_colors"] == true;
    let point_color = |s: usize, i: usize| {
        let fallback = if vary_colors {
            palette[i % palette.len()].to_string()
        } else {
            series_color(s)
        };
        color(&style["point_colors"][s][i], &fallback)
    };
    let kind = element["chart_type"].as_str().unwrap_or("Bar");
    let pie = matches!(kind, "Pie" | "Doughnut");
    let font = escape(&format!(
        "{},Arial,Microsoft YaHei,Office CJK,Noto Sans CJK SC,sans-serif",
        style["font_family"].as_str().unwrap_or("Arial")
    ));
    let font_size = number(&style["font_size"], 12.).clamp(6., 96.);
    let title = style["title"]
        .as_str()
        .or_else(|| element["title"].as_str())
        .unwrap_or_default();
    let title_size = number(&style["title_font_size"], 24.).clamp(8., 144.);
    let show_legend = style["show_legend"] == true;
    let legend_position = style["legend_position"].as_str().unwrap_or("bottom");
    let title_space = if title.is_empty() {
        height * 0.04
    } else {
        (height * 0.16).max(title_size * 1.6)
    };
    let side_legend = show_legend && matches!(legend_position, "right" | "left" | "r" | "l");
    let legend_space = if show_legend {
        if side_legend {
            width.min(180.) * 0.28 + 70.
        } else {
            (height * 0.07).max(font_size + 8.)
        }
    } else {
        0.
    };
    let left_margin = if pie {
        8.
    } else {
        (width * 0.04).max(font_size * 1.9 + 8.)
    };
    let right_margin = if pie { 8. } else { (width * 0.02).max(8.) };
    let mut plot_x = x + left_margin;
    let mut plot_y = y + title_space;
    let mut plot_w = (width - left_margin - right_margin).max(1.);
    let mut plot_h = (height
        - title_space
        - if pie {
            8.
        } else {
            (height * 0.065).max(font_size * 1.8)
        })
    .max(1.);
    if side_legend {
        plot_w = (plot_w - legend_space).max(1.);
        if matches!(legend_position, "left" | "l") {
            plot_x += legend_space;
        }
    } else if show_legend {
        plot_h = (plot_h - legend_space).max(1.);
        if matches!(legend_position, "top" | "t") {
            plot_y += legend_space;
        }
    }
    let mut out = format!("<g font-family=\"{font}\" font-size=\"{font_size}\" fill=\"#333333\">");
    if !title.is_empty() {
        out.push_str(&format!("<text{upright} x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"{title_size}\" font-weight=\"bold\">{}</text>",x+width/2.,y+(title_space+title_size)/2.,escape(title)));
    }
    // Paint labels last. Later segments, area fills and doughnut holes
    // must not cover text for an earlier point.
    let mut annotation = String::new();
    let total = values
        .first()
        .filter(|_| pie)
        .map(|points| points.iter().map(|n| n.max(0.)).sum::<f64>())
        .unwrap_or(0.);
    let mut budget = crate::MAX_DOCUMENT_CONTENT_BYTES;
    let annotations: Vec<Vec<_>> = values
        .iter()
        .enumerate()
        .map(|(s, points)| {
            points
                .iter()
                .enumerate()
                .map(|(i, v)| data_label(element, s, i, *v, total, &mut budget))
                .collect()
        })
        .collect();
    let outside = annotations
        .iter()
        .flatten()
        .flatten()
        .filter(|label| label.position == "outEnd");
    if kind == "Bar" {
        let max_width = outside
            .clone()
            .map(|label| label.text.chars().count())
            .max()
            .unwrap_or(0);
        if max_width > 0 {
            if style["horizontal"] == true {
                let space = (font_size * max_width as f64 * 0.65 + 6.).min(plot_w * 0.3);
                plot_x += space;
                plot_w -= space * 2.;
            } else {
                let space = (font_size * 1.4).min(plot_h * 0.15);
                plot_y += space;
                plot_h -= space * 2.;
            }
        }
    }
    let mut draw = |DataLabel { text, ink, .. }: &DataLabel<'_>, tx: f64, ty: f64, anchor: &str| {
        let fill = ink.as_deref().unwrap_or("#111111");
        let lines = text.lines().count().max(1);
        let cy = ty - (lines - 1) as f64 * font_size * 0.55;
        for (j, line) in text.lines().enumerate() {
            let baseline = (cy + (j as f64 * 1.1 + 0.35) * font_size)
                .clamp(y + font_size.min(height), y + height);
            annotation.push_str(&format!(r#"<text{upright} x="{tx}" y="{baseline}" text-anchor="{anchor}" fill="{fill}">{}</text>"#,escape(line)));
        }
    };
    if pie {
        let points = values.first().map(Vec::as_slice).unwrap_or_default();
        let hole = if kind == "Doughnut" {
            number(&style["hole_size"], 50.).clamp(10., 90.) / 100.
        } else {
            0.
        };
        let outside = outside.count() > 0;
        let radius = (plot_w.min(plot_h) * if outside { 0.36 } else { 0.49 }).max(1.);
        let (cx, cy) = (plot_x + plot_w / 2., plot_y + plot_h / 2.);
        let mut angle = (-90. + number(&style["first_slice_angle"], 0.)).to_radians();
        for (i, value) in points.iter().enumerate().filter(|(_, n)| **n > 0.) {
            let delta = value / total * std::f64::consts::TAU;
            let next = angle + delta;
            let fill = point_color(0, i);
            if delta >= std::f64::consts::TAU - 1e-9 {
                out.push_str(&format!(
                    "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{radius}\" fill=\"{fill}\"/>"
                ));
            } else {
                out.push_str(&format!("<path d=\"M{cx},{cy} L{},{} A{radius},{radius} 0 {} 1 {},{} Z\" fill=\"{fill}\"/>",cx+radius*angle.cos(),cy+radius*angle.sin(),u8::from(delta>std::f64::consts::PI),cx+radius*next.cos(),cy+radius*next.sin()));
            }
            if let Some(label) = &annotations[0][i] {
                let a = angle + delta / 2.;
                let r = match label.position {
                    "outEnd" => radius + font_size,
                    "inEnd" => (radius - font_size).max(radius * (1. + hole) / 2.),
                    "ctr" => radius * (1. + hole) / 2.,
                    "inBase" => (radius * hole + font_size).min(radius * (1. + hole) / 2.),
                    _ => radius * (0.75_f64.max((1. + hole) / 2.)),
                };
                let anchor = if label.position != "outEnd" || a.cos().abs() < 0.2 {
                    "middle"
                } else if a.cos() > 0. {
                    "start"
                } else {
                    "end"
                };
                draw(label, cx + r * a.cos(), cy + r * a.sin(), anchor);
            }
            angle = next;
        }
        if kind == "Doughnut" {
            out.push_str(&format!(
                "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{}\" fill=\"white\"/>",
                radius * hole
            ));
        }
    } else {
        let axis = &style["value_axis"];
        let cat_axis = &style["category_axis"];
        let raw_min = values.iter().flatten().copied().fold(0., f64::min);
        let raw_max = values.iter().flatten().copied().fold(1., f64::max);
        let step = number(&axis["major_unit"], nice_step((raw_max - raw_min) / 8.)).max(1e-12);
        let minimum = number(&axis["minimum"], (raw_min / step).floor() * step);
        let maximum =
            number(&axis["maximum"], ((raw_max * 1.05) / step).ceil() * step).max(minimum + step);
        let horizontal = style["horizontal"] == true;
        let point_count = values.iter().map(Vec::len).max().unwrap_or(1).max(1);
        let scatter = (kind == "Scatter").then(|| {
            ScatterScale::new(
                cat_axis,
                values.iter().enumerate().flat_map(|(s, series)| {
                    (0..series.len()).filter_map(move |i| scatter_x(&datasets[s], i))
                }),
            )
        });
        let mode = style["scatter_style"].as_str().unwrap_or("marker");
        let connect =
            scatter.is_some() && matches!(mode, "line" | "lineMarker" | "smooth" | "smoothMarker");
        let markers = scatter.is_none() || !matches!(mode, "line" | "smooth" | "none");
        let category_position =
            |i: usize| direction(cat_axis, (i as f64 + 0.5) / point_count as f64);
        let value_position = |v: f64| direction(axis, (v - minimum) / (maximum - minimum));
        if axis["hidden"] != true {
            let ticks = ((maximum - minimum) / step).ceil().clamp(0., 100.) as usize;
            for i in 0..=ticks {
                let v = minimum + i as f64 * step;
                if v > maximum + step * 0.001 {
                    break;
                }
                let fraction = value_position(v);
                let (tx, ty) = if horizontal {
                    (plot_x + fraction * plot_w, plot_y + plot_h + font_size + 5.)
                } else {
                    (
                        plot_x - 6.,
                        plot_y + plot_h - fraction * plot_h + font_size * 0.35,
                    )
                };
                out.push_str(&format!(
                    "<text{upright} x=\"{tx}\" y=\"{ty}\" text-anchor=\"{}\">{}</text>",
                    if horizontal { "middle" } else { "end" },
                    escape(&label_number(v, axis["number_format"].as_str()))
                ));
                if axis["major_gridlines"] == true {
                    let gc = color(&axis["grid_color"], "#D3DAE2");
                    let gw = number(&axis["grid_width"], 1.).clamp(0., 10.);
                    let (x1, y1, x2, y2) = if horizontal {
                        (tx, plot_y, tx, plot_y + plot_h)
                    } else {
                        (
                            plot_x,
                            ty - font_size * 0.35,
                            plot_x + plot_w,
                            ty - font_size * 0.35,
                        )
                    };
                    out.push_str(&format!("<line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" stroke=\"{gc}\" stroke-width=\"{gw}\"/>"));
                }
            }
        }
        out.push_str(&format!(
            "<path d=\"M{plot_x},{plot_y} V{} H{}\" fill=\"none\" stroke=\"#AAB4C0\"/>",
            plot_y + plot_h,
            plot_x + plot_w
        ));
        if let Some(scale) = &scatter
            && cat_axis["hidden"] != true
        {
            for tick in 0..=100 {
                let value = scale.min + tick as f64 * scale.step;
                if value > scale.max + scale.step * 0.001 {
                    break;
                }
                let tx = plot_x + scale.position(cat_axis, value) * plot_w;
                if cat_axis["major_gridlines"] == true {
                    let stroke = color(&cat_axis["grid_color"], "#D3DAE2");
                    let width = number(&cat_axis["grid_width"], 1.).clamp(0., 10.);
                    out.push_str(&format!("<line x1=\"{tx}\" y1=\"{plot_y}\" x2=\"{tx}\" y2=\"{}\" stroke=\"{stroke}\" stroke-width=\"{width}\"/>",plot_y+plot_h));
                }
                out.push_str(&format!(
                    "<text{upright} x=\"{tx}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
                    plot_y + plot_h + font_size + 7.,
                    escape(&label_number(value, cat_axis["number_format"].as_str()))
                ));
            }
        }
        let baseline = value_position(0.).clamp(0., 1.);
        for (si, series) in values.iter().enumerate() {
            let fill = series_color(si);
            let mut coordinates = Vec::new();
            let mut previous = None;
            for (i, value) in series.iter().enumerate() {
                let fraction = value_position(*value);
                let category = if let Some(scale) = &scatter {
                    let Some(x) = scatter_x(&datasets[si], i) else {
                        previous = None;
                        continue;
                    };
                    let t = scale.position(cat_axis, x);
                    if !(0.0..=1.0).contains(&t) || !(0.0..=1.0).contains(&fraction) {
                        previous = None;
                        continue;
                    }
                    t
                } else {
                    category_position(i)
                };
                let (px, py) = if horizontal {
                    (plot_x + fraction * plot_w, plot_y + category * plot_h)
                } else {
                    (
                        plot_x + category * plot_w,
                        plot_y + (1. - fraction) * plot_h,
                    )
                };
                if kind == "Bar" {
                    let slot = if horizontal { plot_h } else { plot_w } / point_count as f64;
                    // DrawingML gapWidth is measured in units of one bar's
                    // width, not a fixed fraction of the category slot.
                    let bw = slot
                        / (values.len().max(1) as f64
                            + number(&style["gap_width"], 150.).clamp(0., 500.) / 100.);
                    let offset = (si as f64 - values.len().saturating_sub(1) as f64 / 2.) * bw;
                    let (rx, ry, rw, rh) = if horizontal {
                        let z = plot_x + baseline * plot_w;
                        (z.min(px), py + offset - bw / 2., (px - z).abs(), bw)
                    } else {
                        let z = plot_y + (1. - baseline) * plot_h;
                        (px + offset - bw / 2., z.min(py), bw, (py - z).abs())
                    };
                    out.push_str(&format!(
                        "<rect x=\"{rx}\" y=\"{ry}\" width=\"{rw}\" height=\"{rh}\" fill=\"{}\"/>",
                        point_color(si, i)
                    ));
                    if let Some(label) = &annotations[si][i] {
                        let (base, end) = if horizontal {
                            (plot_x + baseline * plot_w, px)
                        } else {
                            (plot_y + (1. - baseline) * plot_h, py)
                        };
                        let forward = if end == base {
                            horizontal != (axis["reversed"] == true)
                        } else {
                            end > base
                        };
                        let sign = if forward { 1. } else { -1. };
                        let pad = if horizontal { 5. } else { font_size * 0.85 };
                        let (pos, side) = match label.position {
                            "ctr" => ((base + end) / 2., 0.),
                            "inBase" => (base + sign * pad, sign),
                            "inEnd" => (end - sign * pad, -sign),
                            _ => (end + sign * pad, sign),
                        };
                        if horizontal {
                            let anchor = if side == 0. {
                                "middle"
                            } else if side > 0. {
                                "start"
                            } else {
                                "end"
                            };
                            draw(label, pos, py + offset, anchor);
                        } else {
                            draw(label, px + offset, pos, "middle");
                        }
                    }
                } else {
                    if scatter.is_none() {
                        coordinates.push((px, py));
                    }
                    if connect && let Some((prev_x, prev_y)) = previous.replace((px, py)) {
                        out.push_str(&format!("<line x1=\"{prev_x}\" y1=\"{prev_y}\" x2=\"{px}\" y2=\"{py}\" stroke=\"{fill}\" stroke-width=\"2\"/>"));
                    }
                    if markers {
                        out.push_str(&format!(
                            "<circle cx=\"{px}\" cy=\"{py}\" r=\"3\" fill=\"{fill}\"/>"
                        ));
                    }
                    if let Some(label) = &annotations[si][i] {
                        let distance = font_size * 0.55 + 5.;
                        let (tx, ty, anchor) = match label.position {
                            "ctr" => (px, py, "middle"),
                            "b" => (px, py + distance, "middle"),
                            "r" => (px + 7., py, "start"),
                            "l" => (px - 7., py, "end"),
                            _ => (px, py - distance, "middle"),
                        };
                        draw(label, tx, ty, anchor);
                    }
                }
            }
            if matches!(kind, "Line" | "Area") && !coordinates.is_empty() {
                let points = coordinates
                    .iter()
                    .map(|(x, y)| format!("{x},{y}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                if kind == "Area" {
                    out.push_str(&format!("<polygon points=\"{},{} {points} {},{}\" fill=\"{fill}\" fill-opacity=\"0.3\"/>",coordinates[0].0,plot_y+plot_h,coordinates.last().unwrap().0,plot_y+plot_h));
                }
                out.push_str(&format!("<polyline points=\"{points}\" fill=\"none\" stroke=\"{fill}\" stroke-width=\"2\"/>"));
            }
        }
        if scatter.is_none() && cat_axis["hidden"] != true {
            for (i, label) in labels.iter().take(point_count).enumerate() {
                let (tx, ty) = if horizontal {
                    (
                        plot_x - 7.,
                        plot_y + category_position(i) * plot_h + font_size * 0.35,
                    )
                } else {
                    (
                        plot_x + category_position(i) * plot_w,
                        plot_y + plot_h + font_size + 7.,
                    )
                };
                out.push_str(&format!(
                    "<text{upright} x=\"{tx}\" y=\"{ty}\" text-anchor=\"{}\">{}</text>",
                    if horizontal { "end" } else { "middle" },
                    escape(label.as_str().unwrap_or_default())
                ));
            }
        }
        if let Some(t) = axis["title"].as_str().filter(|v| !v.is_empty()) {
            let axis = crate::slides::Flip {
                horizontal: reflection.vertical,
                vertical: reflection.horizontal,
            }
            .text_style();
            out.push_str(&format!("<g transform=\"translate({}, {}) rotate(-90)\"><text{axis} text-anchor=\"middle\">{}</text></g>",x+font_size,plot_y+plot_h/2.,escape(t)));
        }
        if let Some(t) = cat_axis["title"].as_str().filter(|v| !v.is_empty()) {
            out.push_str(&format!(
                "<text{upright} x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
                plot_x + plot_w / 2.,
                plot_y + plot_h + font_size * 2.5,
                escape(t)
            ));
        }
    }
    out.push_str(&annotation);
    if show_legend {
        let items: Vec<(String, String)> = if pie {
            labels
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    (
                        l.as_str().unwrap_or_default().to_string(),
                        point_color(0, i),
                    )
                })
                .collect()
        } else {
            datasets
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    (
                        s["name"].as_str().unwrap_or_default().to_string(),
                        series_color(i),
                    )
                })
                .collect()
        };
        let item_widths: Vec<f64> = items
            .iter()
            .map(|(s, _)| {
                s.chars()
                    .map(|c| {
                        if c.is_ascii() {
                            font_size * 0.55
                        } else {
                            font_size
                        }
                    })
                    .sum::<f64>()
                    + 28.
            })
            .collect();
        let total = item_widths.iter().sum::<f64>();
        let mut lx = if side_legend {
            if matches!(legend_position, "left" | "l") {
                x + 4.
            } else {
                plot_x + plot_w + 12.
            }
        } else {
            x + (width - total) / 2.
        };
        let mut ly = if side_legend {
            plot_y + plot_h / 2. - items.len() as f64 * (font_size + 10.) / 2.
        } else if matches!(legend_position, "top" | "t") {
            y + title_space + font_size + 5.
        } else {
            y + height - 10.
        };
        for ((name, fill), item_width) in items.into_iter().zip(item_widths) {
            out.push_str(&format!("<rect x=\"{lx}\" y=\"{}\" width=\"9\" height=\"9\" fill=\"{fill}\"/><text{upright} x=\"{}\" y=\"{ly}\">{}</text>",ly-9.,lx+14.,escape(&name)));
            if side_legend {
                ly += font_size + 10.;
            } else {
                lx += item_width;
            }
        }
    }
    out.push_str("</g>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scatter_extent_includes_later_series_and_gaps_break_lines() {
        let chart = serde_json::json!({"chart_type":"Scatter","data":{"datasets":[
            {"values":[2,4,6,8],"x_values":[2,null,4,6]},
            {"values":[3,5],"x_values":[10,-2]}],"presentation":{"scatter_style":"lineMarker"}}});
        let svg = render_chart_svg(&chart, 0., 0., 500., 300.);
        let xs: Vec<f64> = svg
            .split("<circle cx=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(xs.len(), 5);
        assert!(xs[4] < xs[0] && xs[3] > xs[2]);
        assert!(((xs[0] - xs[4]) / (xs[3] - xs[4]) - 1. / 3.).abs() < 1e-6);
        assert_eq!(svg.matches("stroke-width=\"2\"").count(), 2);
    }
    #[test]
    fn chart_strings_and_color_fallbacks_cannot_inject_svg_markup() {
        let element = serde_json::json!({"chart_type":"Pie","data":{"labels":["<script>category</script>"],"datasets":[{"name":"unsafe","values":[1],"color":"\"/><script>color</script>"}],"presentation":{"title":"<script>title</script>","show_legend":true,"point_colors":[["\" onload=\"alert(1)"]]}}});
        let svg = render_chart_svg(&element, 0., 0., 500., 300.);
        assert!(!svg.contains("<script>") && !svg.contains(" onload="));
        assert!(svg.contains("&lt;script&gt;title&lt;/script&gt;"));
        assert!(svg.contains("fill=\"#336699\""));
    }
    #[test]
    fn legacy_pie_without_presentation_retains_distinct_slice_colors() {
        let chart = serde_json::json!({"chart_type":"Pie","data":{"labels":["A","B","C"],"datasets":[{"name":"Old chart","values":[50,30,20],"color":null}]}});
        let svg = render_chart_svg(&chart, 0., 0., 500., 300.);
        for color in ["#336699", "#D97706", "#16A34A"] {
            assert!(svg.contains(&format!("fill=\"{color}\"")));
        }
        let mut explicit = chart;
        explicit["data"]["presentation"] = serde_json::json!({"vary_colors":false});
        let svg = render_chart_svg(&explicit, 0., 0., 500., 300.);
        assert!(
            !svg.contains("fill=\"#D97706\""),
            "explicit source color policy must override the legacy default"
        );
    }
}
