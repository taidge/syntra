//! Serialize only declarations made at this level of the text cascade.
use super::*;
use std::fmt::Write as _;

fn properties(xml: &mut String, tag: &str, s: &TextStyle, link: Option<&String>) {
    write!(xml, "<a:{tag}").unwrap();
    if tag == "rPr" {
        xml.push_str(r#" lang="en-US""#);
    }
    for (name, setting, yes, no) in [
        ("b", s.bold, "1", "0"),
        ("i", s.italic, "1", "0"),
        ("u", s.underline, "sng", "none"),
        ("strike", s.strikethrough, "sngStrike", "noStrike"),
    ] {
        if let Some(enabled) = setting {
            write!(xml, r#" {name}="{}""#, if enabled { yes } else { no }).unwrap();
        }
    }
    if let Some(size) = s.font_size {
        write!(xml, r#" sz="{}""#, (size * 100.).round() as u32).unwrap();
    }
    xml.push('>');
    if let Some(color) = &s.color {
        xml.push_str(&solid_fill_xml(color));
    }
    if let Some(font) = &s.font_family {
        let name = escape_xml(font);
        write!(xml, r#"<a:latin typeface="{name}"/>"#).unwrap();
        if !font.starts_with('+') {
            write!(xml, r#"<a:ea typeface="{name}"/><a:cs typeface="{name}"/>"#).unwrap();
        }
    }
    if let Some(id) = link {
        write!(xml, r#"<a:hlinkClick r:id="{}"/>"#, escape_xml(id)).unwrap();
    }
    write!(xml, "</a:{tag}>").unwrap();
}

pub(super) fn paragraph_xml(xml: &mut String, tag: &str, level: Option<u8>, s: &TextStyle) {
    write!(xml, "<a:{tag}").unwrap();
    if let Some(level) = level {
        write!(xml, r#" lvl="{level}""#).unwrap();
    }
    if let Some(rtl) = s.rtl {
        write!(xml, r#" rtl="{}""#, u8::from(rtl)).unwrap();
    }
    if let Some(value) = s.alignment.as_deref() {
        let align = match value {
            "center" => "ctr",
            "right" => "r",
            "justify" => "just",
            _ => "l",
        };
        write!(xml, r#" algn="{align}""#).unwrap();
    }
    xml.push('>');
    for (tag, units, value, factor) in [
        ("lnSpc", "spcPts", s.line_height_points, 100.),
        ("lnSpc", "spcPct", s.line_height, 100000.),
        ("spcBef", "spcPts", s.space_before_points, 100.),
        ("spcAft", "spcPts", s.space_after_points, 100.),
    ] {
        if let Some(v) = value {
            write!(
                xml,
                r#"<a:{tag}><a:{units} val="{}"/></a:{tag}>"#,
                (v * factor).round() as i64
            )
            .unwrap();
        }
    }
    if s.bold.is_some()
        || s.italic.is_some()
        || s.underline.is_some()
        || s.strikethrough.is_some()
        || s.font_family.is_some()
        || s.font_size.is_some()
        || s.color.is_some()
    {
        properties(xml, "defRPr", s, None);
    }
    write!(xml, "</a:{tag}>").unwrap();
}

pub(super) fn levels_xml(levels: Option<&TextLevels>, tag: &str) -> String {
    let Some(levels) = levels.filter(|s| !s.is_empty()) else {
        return format!("<{tag}/>");
    };
    let mut xml = format!("<{tag}>");
    for (&level, s) in levels {
        let name = if level == 0 {
            "defPPr".into()
        } else {
            format!("lvl{level}pPr")
        };
        paragraph_xml(&mut xml, &name, None, s);
    }
    write!(xml, "</{tag}>").unwrap();
    xml
}

pub(super) fn run_to_xml(
    run: &SlideTextRun,
    part: &str,
    source: Option<&RunSource>,
    resources: &SlideResources,
    xml: &mut String,
) {
    xml.push_str("<a:r>");
    let link = run.link.as_ref().and_then(|url| resources.links.get(url));
    let style;
    let direct = if let Some(source) = source {
        source.direct.as_deref()
    } else {
        style = TextStyle {
            bold: run.bold.then_some(true),
            italic: run.italic.then_some(true),
            underline: run.underline.then_some(true),
            strikethrough: run.strikethrough.then_some(true),
            font_family: run.font_family.clone(),
            font_size: run.font_size,
            color: run.color.clone().map(Into::into),
            ..Default::default()
        };
        Some(&style)
    };
    if direct.is_none() && link.is_none() {
        xml.push_str(r#"<a:rPr lang="en-US"/>"#);
    } else {
        properties(xml, "rPr", direct.unwrap_or(&TextStyle::default()), link);
    }
    write!(xml, "<a:t>{}</a:t></a:r>", escape_xml(part)).unwrap();
}
