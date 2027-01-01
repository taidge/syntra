//! Shared direct and style-derived table borders. Keep integer OOXML units.
use super::{attr_val, escape_xml};
use crate::ooxml_import::Node;
use quick_xml::{Reader, events::Event, name::QName};
use std::fmt::Write;
use syntra_doc_engine::writer::table::{Border, Borders, Edge};

const EDGES: [(Edge, &str); 8] = [
    (Edge::Top, "top"),
    (Edge::Left, "left"),
    (Edge::Bottom, "bottom"),
    (Edge::Right, "right"),
    (Edge::InsideH, "insideH"),
    (Edge::InsideV, "insideV"),
    (Edge::Tl2br, "tl2br"),
    (Edge::Tr2bl, "tr2bl"),
];

fn insert(
    out: &mut Borders,
    name: &str,
    attr: impl Fn(&str) -> Option<String>,
) -> Result<(), String> {
    let edge = match name {
        "start" => Edge::Left,
        "end" => Edge::Right,
        _ => {
            let Some(&(edge, _)) = EDGES.iter().find(|(_, n)| *n == name) else {
                return Ok(());
            };
            edge
        }
    };
    let number = |key| {
        attr(key)
            .map(|s| {
                s.parse::<u32>()
                    .map_err(|_| format!("Invalid DOCX border {key}"))
            })
            .transpose()
    };
    let flag = |key| attr(key).map(|s| matches!(s.as_str(), "true" | "on" | "1"));
    let style = attr("val").ok_or("Missing DOCX border style")?;
    out.insert(
        edge,
        Border {
            style,
            eighths_pt: number("sz")?,
            space_pt: number("space")?,
            color: attr("color"),
            theme_color: attr("themeColor"),
            theme_tint: attr("themeTint"),
            theme_shade: attr("themeShade"),
            shadow: flag("shadow"),
            frame: flag("frame"),
        }
        .into(),
    );
    Ok(())
}

pub(super) fn read(reader: &mut Reader<&[u8]>, end: QName<'_>) -> Result<Borders, String> {
    let mut out = Borders::new();
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let open = matches!(&event, Event::Start(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                insert(
                    &mut out,
                    std::str::from_utf8(tag.local_name().as_ref()).map_err(|e| e.to_string())?,
                    |key| attr_val(&tag, key.as_bytes()),
                )?;
                if open {
                    reader.read_to_end(tag.name()).map_err(|e| e.to_string())?;
                }
            }
            Event::End(e) if e.name() == end => return Ok(out),
            Event::Eof => return Err("Unclosed DOCX borders".into()),
            _ => {}
        }
    }
}

pub(super) fn from_style(node: &Node) -> Result<Borders, String> {
    let mut out = Borders::new();
    for child in &node.children {
        insert(&mut out, &child.name, |key| {
            child.attr(key).map(str::to_owned)
        })?;
    }
    Ok(out)
}

pub(super) fn write(xml: &mut String, borders: &Borders, cell: bool) -> Result<(), String> {
    if borders.is_empty() {
        return Ok(());
    }
    let tag = if cell { "tcBorders" } else { "tblBorders" };
    write!(xml, "<w:{tag}>").unwrap();
    for (edge, name) in EDGES {
        let Some(line) = borders.get(&edge) else {
            continue;
        };
        if !cell && matches!(edge, Edge::Tl2br | Edge::Tr2bl) {
            return Err("Diagonal borders require a table cell".into());
        }
        write!(xml, r#"<w:{name} w:val="{}""#, escape_xml(&line.style)).unwrap();
        for (key, value) in [("sz", line.eighths_pt), ("space", line.space_pt)] {
            if let Some(value) = value {
                write!(xml, r#" w:{key}="{value}""#).unwrap();
            }
        }
        for (key, value) in [
            ("color", &line.color),
            ("themeColor", &line.theme_color),
            ("themeTint", &line.theme_tint),
            ("themeShade", &line.theme_shade),
        ] {
            if let Some(value) = value {
                write!(xml, r#" w:{key}="{}""#, escape_xml(value)).unwrap();
            }
        }
        for (key, value) in [("shadow", line.shadow), ("frame", line.frame)] {
            if let Some(value) = value {
                write!(xml, r#" w:{key}="{}""#, u8::from(value)).unwrap();
            }
        }
        xml.push_str("/>");
    }
    write!(xml, "</w:{tag}>").unwrap();
    Ok(())
}
