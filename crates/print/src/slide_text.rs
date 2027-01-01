//! The editor's SVG foreignObject and printed slides use the same XHTML.
//! DrawingML layout metrics use points. Frame dimensions are 96 dpi pixels.
use super::{color, escape, finite, font, number};
use serde_json::Value;
use std::fmt::Write;

const PX: f64 = 96. / 72.;

struct Paragraph {
    html: String,
    before: f64,
    after: f64,
    step: f64,
    rtl_left: bool,
}

fn size(run: &Value) -> f64 {
    finite(number(&run["font_size"], 28.), 28., 1., 1000.)
}

fn paragraph(runs: &[Value], clamp: bool) -> Paragraph {
    let style = &runs[0]["paragraph"];
    let base = runs
        .iter()
        .filter(|r| r["paragraph_break"] != true)
        .reduce(|a, b| if size(b) > size(a) { b } else { a })
        .unwrap_or(&runs[0]);
    let points = size(base);
    let family = font(base["font_family"].as_str().unwrap_or("Arial"));
    // The clamp marker is drawn by the paragraph, outside the run spans.
    let ink = color(base["color"].as_str(), "#111827");
    let direction = if style["rtl"] == true { "rtl" } else { "ltr" };
    let alignment = match style["alignment"].as_str() {
        Some("center") => "center",
        Some("right") => "right",
        Some("justify") => "justify",
        _ => "left",
    };
    let spacing = |key: &str| finite(number(&style[key], 0.), 0., 0., 1000.);
    let before = spacing("space_before_points");
    let after = spacing("space_after_points");
    let fixed = spacing("line_height_points");
    let ratio = finite(number(&style["line_height"], 1.), 1., 0.1, 10.) * 1.2;
    let step = if fixed > 0. { fixed } else { points * ratio };
    // A fixed strut keeps mixed sizes on the same measured grid for clamping.
    let line = if fixed > 0. || clamp {
        format!("{step}pt")
    } else {
        ratio.to_string()
    };
    let margins = if clamp {
        String::new()
    } else {
        format!(";margin:{before}pt 0 {after}pt 0")
    };
    let shift = (step - points * 1.2) / 2.;
    let mut html = format!(
        r#"<div dir="{direction}" style="position:relative;top:{shift}pt;flex:none;min-width:0;font-family:{family};font-size:{points}pt;color:{ink};text-align:{alignment};line-height:{line}{margins}">"#
    );
    let mut empty = true;
    for run in runs {
        let text = run["text"].as_str().unwrap_or_default();
        if run["paragraph_break"] == true || text.is_empty() {
            continue;
        }
        empty = false;
        let family = font(run["font_family"].as_str().unwrap_or("Arial"));
        let points = size(run);
        let weight = if run["bold"] == true {
            "bold"
        } else {
            "normal"
        };
        let italic = if run["italic"] == true {
            "italic"
        } else {
            "normal"
        };
        let ink = color(run["color"].as_str(), "#111827");
        let decoration = match (run["underline"] == true, run["strikethrough"] == true) {
            (true, true) => "underline line-through",
            (true, false) => "underline",
            (false, true) => "line-through",
            _ => "none",
        };
        write!(html,r#"<span style="font-family:{family};font-size:{points}pt;font-weight:{weight};font-style:{italic};color:{ink};text-decoration:{decoration}">{}</span>"#,escape(text)).unwrap();
    }
    if empty {
        html.push_str("<br/>");
    }
    html.push_str("</div>");
    Paragraph {
        html,
        before: before * PX,
        after: after * PX,
        step: step * PX,
        rtl_left: direction == "rtl" && alignment == "left",
    }
}

pub fn slide_text_html(runs: &[Value], layout: &Value, padding: f64, height: f64) -> String {
    let inset = |key: &str| layout[key].as_f64().unwrap_or(padding).clamp(0., 10000.);
    let top = inset("inset_top");
    let bottom = inset("inset_bottom");
    let vertical = match layout["vertical_alignment"].as_str() {
        Some("center") => "center",
        Some("bottom") => "flex-end",
        _ => "flex-start",
    };
    let wrap = if layout["wrap"] == false {
        "pre"
    } else {
        "pre-wrap"
    };
    let x = if layout["clip_horizontal"] == true {
        "clip"
    } else {
        "visible"
    };
    let clamp = layout["vertical_overflow"] == "ellipsis";
    let y = if clamp || layout["vertical_overflow"] == "clip" {
        "clip"
    } else {
        "visible"
    };
    let mut out = format!(
        r#"<div xmlns="http://www.w3.org/1999/xhtml" style="width:100%;height:100%;box-sizing:border-box;display:flex;flex-direction:column;padding:{top}px {}px {bottom}px {}px;justify-content:{vertical};white-space:{wrap};overflow-wrap:break-word;overflow-x:{x};overflow-y:{y}">"#,
        inset("inset_right"),
        inset("inset_left")
    );
    let mut paragraphs = vec![];
    for group in runs.split(|r| r["paragraph_break"] == true) {
        for part in group.chunk_by(|a, b| {
            b["paragraph"]["index"].is_null() || a["paragraph"]["index"] == b["paragraph"]["index"]
        }) {
            let p = paragraph(part, clamp);
            if clamp {
                paragraphs.push(p)
            } else {
                out.push_str(&p.html)
            }
        }
    }
    if !paragraphs.is_empty() {
        ellipsis(&paragraphs, height - top - bottom, vertical, &mut out);
    }
    out.push_str("</div>");
    out
}

fn ellipsis(parts: &[Paragraph], height: f64, vertical: &str, out: &mut String) {
    let first = &parts[0];
    let available = height - first.before;
    if available + 0.01 < first.step {
        return;
    }
    if parts.iter().all(|p| {
        !p.rtl_left && p.step == first.step && p.before == first.before && p.after == first.after
    }) && (parts.len() == 1 || first.before + first.after == 0.)
    {
        let lines = ((available + 0.01) / first.step).floor().min(100000.) as usize;
        write!(out,r#"<div style="flex:none;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:{lines};overflow-y:clip;margin-top:{}px;margin-bottom:{}px">"#, first.before,first.after).unwrap();
        for p in parts {
            out.push_str(&p.html);
        }
        out.push_str("</div>");
        return;
    }
    mixed_lines(parts, height, vertical, out);
}

// Each paragraph reserves its natural wrapped height in a flex column.
// The following column gets the remaining space. A CSS grid here can cause
// Chromium to print a blank page when a container query reveals the tail.
// Both copies use the same shaping. Only the visible one is accessible.
fn mixed_lines(parts: &[Paragraph], height: f64, vertical: &str, out: &mut String) {
    // The clamp inherits the remaining height as 1lh. Its nearest size
    // container is the naturally wrapped paragraph (100cqh). Round down to
    // complete lines. Bound the box as well as its line count because
    // Firefox includes the shifted baseline in the clamped block height.
    // With physical left alignment, native RTL clamping puts the marker
    // outside the frame in Chromium and replaces visible text in Firefox.
    // Float a marker on the last complete line only. The measuring copy
    // stays unmodified, so an exact fit never triggers its own ellipsis.
    // The room check must be strict: in Chromium the adjusted threshold
    // can round back to exactly one line at the container's precision.
    out.push_str(r#"<style>
.slide-clamp{display:-webkit-box;-webkit-box-orient:vertical;--lines:max(1,round(down,(min(1lh,100cqh) + .01px) / var(--step),1));-webkit-line-clamp:var(--lines);max-height:calc(var(--lines) * var(--step));overflow-y:clip}
.slide-tail{display:none;visibility:hidden;font:1px/1px Arial}
@container slide-end (height > calc(1em + .01px)){
.slide-tail{display:block}
.slide-clamp:where([data-rtl-left]){display:block;height:calc(var(--lines) * var(--step))}
.slide-clamp[data-rtl-left]>div{height:100%}
.slide-clamp[data-rtl-left]>div::before{content:"…";float:left;display:flex;align-items:flex-end;height:100%;shape-outside:inset(calc(100% - var(--step)) 0 0)}
}
@container slide-room (calc(1em - .01px) > height){.slide-clamp{display:none}}
</style>"#);
    let align = vertical != "flex-start";
    if align {
        out.push_str(r#"<div style="flex:none;position:relative;max-height:100%;overflow-y:clip"><div aria-hidden="true" style="visibility:hidden;display:flex;flex-direction:column">"#);
        for p in parts {
            write!(
                out,
                r#"<div style="padding:{}px 0 {}px">{}</div>"#,
                p.before, p.after, p.html
            )
            .unwrap();
        }
        out.push_str(r#"</div><div style="position:absolute;inset:0">"#);
    }
    // At least one line per paragraph is needed. Never emit the unreachable
    // suffix, but retain the next paragraph for the overflow indicator.
    let mut remaining = height;
    let mut count = 0;
    for p in parts {
        remaining -= p.before + p.step;
        if remaining < -0.01 {
            break;
        }
        count += 1;
        remaining -= p.after;
    }
    flow(parts, count, 0., out);
    if align {
        out.push_str("</div></div>");
    }
}

// Bound DOM depth without dropping paragraphs. A group reserves its intrinsic
// height for the following sibling, while its children see all remaining room.
// The last child still knows the first line of the next group.
fn flow(parts: &[Paragraph], count: usize, mut after: f64, out: &mut String) {
    let stride = count.div_ceil(24).max(1);
    for i in (0..count).step_by(stride) {
        let end = (i + stride).min(count);
        let p = &parts[i];
        if end > i + 1 {
            out.push_str(r#"<div style="position:relative;display:flex;flex-direction:column;flex:auto;min-height:0;height:100%;width:100%"><div style="position:absolute;inset:0">"#);
            flow(&parts[i..], end - i, after, out);
            out.push_str(r#"</div><div aria-hidden="true" style="visibility:hidden;flex:none">"#);
            for q in &parts[i..end] {
                write!(
                    out,
                    r#"<div style="padding-top:{}px">{}</div>"#,
                    after + q.before,
                    q.html
                )
                .unwrap();
                after = q.after;
            }
            out.push_str("</div>");
            continue;
        }
        let gap = after + p.before;
        after = p.after;
        let next = parts.get(end);
        let needed = next.map_or(0., |q| after + q.before + q.step);
        let edge = if p.rtl_left {
            r#" data-rtl-left="""#
        } else {
            ""
        };
        // A hidden line triggers the ellipsis when the next paragraph's
        // first line would not fit, even if this one ends exactly at the edge.
        write!(out,r#"<div style="box-sizing:border-box;padding-top:{gap}px;display:flex;flex-direction:column;flex:auto;min-height:0;height:100%;width:100%;font-size:{0}px;container:slide-room / size;overflow-y:clip"><div style="position:relative;flex:none"><div aria-hidden="true" style="visibility:hidden">{1}</div><div style="position:absolute;inset:0;container:slide-end / size;line-height:100cqh;font-size:max(0px,calc(100cqh - {needed}px))"><div class="slide-clamp"{edge} style="--step:{0}px">{1}"#,p.step,p.html).unwrap();
        if next.is_some() && !p.rtl_left {
            out.push_str(r#"<div class="slide-tail" aria-hidden="true">.</div>"#);
        }
        out.push_str("</div></div></div>");
    }
    for _ in 0..count.div_ceil(stride) {
        out.push_str("</div>");
    }
}

#[cfg(test)]
mod tests {
    use super::slide_text_html;
    use serde_json::json;

    #[test]
    fn only_full_lines_fit_between_vertical_insets() {
        let runs = [
            json!({"text":"Title\nBody\nTail","font_size":18,"paragraph":{"line_height_points":24}}),
        ];
        let mut layout = json!({"vertical_overflow":"ellipsis","inset_top":6,"inset_bottom":10});
        let render = |h| slide_text_html(&runs, &layout, 0., h);
        assert!(!render(47.).contains("Title"));
        assert!(render(79.).contains("-webkit-line-clamp:1;"));
        assert!(render(80.).contains("-webkit-line-clamp:2;"));
        assert!(render(80.).contains("Tail"));
        layout["vertical_overflow"] = json!("clip");
        assert!(!slide_text_html(&runs, &layout, 0., 48.).contains("line-clamp"));
    }

    #[test]
    fn mixed_groups_keep_overflow_across_boundaries() {
        let layout = json!({"vertical_overflow":"ellipsis"});
        let runs: Vec<_> = (0..600)
            .map(|i| {
                json!({"text":format!("row-{i}."),"paragraph":{"index":i,
                "line_height_points":if i%2==0 {18} else {24}}})
            })
            .collect();
        let html = slide_text_html(&runs, &layout, 0., 300. * 56.);
        assert_eq!(html.matches(r#"class="slide-clamp""#).count(), 600);
        assert_eq!(html.matches(r#"class="slide-tail""#).count(), 599);
        assert!(html.contains("row-599."));
        let short = slide_text_html(&runs, &layout, 0., 129. * 56. + 23.);
        assert_eq!(short.matches(r#"class="slide-clamp""#).count(), 258);
        assert_eq!(short.matches(r#"class="slide-tail""#).count(), 258);
        assert!(!short.contains("row-258."));
    }

    #[test]
    fn slide_markup_escapes_text_and_cannot_inject_styles() {
        let runs =
            [json!({"text":"<script>","font_family":"';color:red;","color":"red;display:none"})];
        let html = slide_text_html(&runs, &json!({}), 0., 60.);
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("color:red") && !html.contains("display:none"));
    }
}
