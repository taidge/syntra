//! PresentationML transition effects, exact duration and slide advancement.
use crate::ooxml_import::{Node, warn};
use serde_json::{Value, json};
use std::fmt::Write;
use syntra_doc_engine::slides::{Transition, TransitionEffect, TransitionSound, TransitionSpeed};

fn effect_node(node: &Node) -> Option<&Node> {
    node.children
        .iter()
        .find(|e| !matches!(e.name.as_str(), "sndAc" | "extLst"))
}

fn effect(node: &Node) -> Option<TransitionEffect> {
    let Some(e) = effect_node(node) else {
        return Some(Transition::default().effect);
    };
    let mut value = json!({"kind":e.name});
    for key in ["dir", "orient"] {
        if let Some(direction) = e.attr(key) {
            value[key] = json!(direction);
        }
    }
    if let Some(flag) = e.attr("thruBlk") {
        value["through_black"] = json!(boolean(flag)?);
    }
    if let Some(spokes) = e.attr("spokes") {
        value["spokes"] = json!(spokes.parse::<u32>().ok()?);
    }
    serde_json::from_value(value).ok()
}

fn boolean(value: &str) -> Option<bool> {
    match value {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

fn attribute<T>(
    node: &Node,
    key: &str,
    parse: impl FnOnce(&str) -> Option<T>,
    warnings: &mut Vec<String>,
) -> Option<T> {
    let raw = node.attr(key)?;
    let value = parse(raw);
    if value.is_none() {
        warn(
            warnings,
            format!("Invalid slide transition {key}; the original retains it."),
        );
    }
    value
}

pub(super) const SOUND_ID: &str = "rIdSound";

// Check RIFF bounds without decoding audio. Unknown chunks (e.g. LIST) have
// an extra pad byte when their declared size is odd.
pub(super) fn wave(bytes: &[u8]) -> bool {
    if bytes.len() > super::external_import::MAX_INLINE_MEDIA_BYTES
        || bytes.get(..4) != Some(b"RIFF")
        || bytes.get(8..12) != Some(b"WAVE")
    {
        return false;
    }
    let size = |chunk: &[u8]| u32::from_le_bytes(chunk[4..8].try_into().unwrap()) as usize;
    if size(bytes) != bytes.len() - 8 {
        return false;
    }
    let mut chunks = &bytes[12..];
    let mut format = false;
    let mut samples = false;
    while chunks.len() >= 8 {
        let length = size(chunks);
        let data = &chunks[8..];
        if length > data.len() {
            return false;
        }
        match &chunks[..4] {
            b"fmt " if length >= 16 && !format => {
                format = true;
            }
            b"data" if format && length > 0 => samples = true,
            b"fmt " | b"data" => return false,
            _ => {}
        }
        let Some(rest) = data.get(length + (length & 1)..) else {
            return false;
        };
        chunks = rest;
    }
    samples && chunks.is_empty()
}

fn sound(
    action: &Node,
    warnings: &mut Vec<String>,
    load: impl FnOnce(&str, &mut Vec<String>) -> Option<String>,
) -> Option<TransitionSound> {
    let [command] = action.children.as_slice() else {
        return None;
    };
    if command.name == "endSnd" && command.children.is_empty() {
        return Some(TransitionSound::Stop);
    }
    let [audio] = command.children.as_slice() else {
        return None;
    };
    if command.name != "stSnd" || audio.name != "snd" {
        return None;
    }
    let looped = boolean(command.attr("loop").unwrap_or("0"))?;
    let built_in = boolean(audio.attr("builtIn").unwrap_or("0"))?;
    let url = load(audio.attr("r:embed")?, warnings)?;
    Some(TransitionSound::Start {
        url: url.into(),
        name: audio.attr("name").map(str::to_owned),
        looped,
        built_in,
    })
}

fn write_sound(sound: Option<&TransitionSound>, xml: &mut String) {
    match sound {
        None => {}
        Some(TransitionSound::Stop) => xml.push_str("<p:sndAc><p:endSnd/></p:sndAc>"),
        Some(TransitionSound::Start {
            name,
            looped,
            built_in,
            ..
        }) => {
            write!(
                xml,
                r#"<p:sndAc><p:stSnd loop="{looped}"><p:snd r:embed="{SOUND_ID}""#
            )
            .unwrap();
            if let Some(name) = name {
                write!(xml, r#" name="{}""#, super::escape_xml(name)).unwrap();
            }
            if *built_in {
                xml.push_str(r#" builtIn="1""#);
            }
            xml.push_str("/></p:stSnd></p:sndAc>");
        }
    }
}

pub(super) fn read(
    root: &Node,
    warnings: &mut Vec<String>,
    load: impl FnOnce(&str, &mut Vec<String>) -> Option<String>,
) -> Option<Transition> {
    // Only slide-level alternatives are relevant, never a choice in spTree.
    let node = root.child("transition").or_else(|| {
        root.children
            .iter()
            .filter(|n| n.name == "AlternateContent")
            .find_map(|alt| {
                let mut first = None;
                for choice in alt.children.iter().filter(|n| n.name == "Choice") {
                    let Some(t) = choice.child("transition") else {
                        continue;
                    };
                    if effect(t).is_some() {
                        return Some(t);
                    }
                    first.get_or_insert(t);
                }
                let fallback = alt.child("Fallback").and_then(|n| n.child("transition"));
                if first.is_some() && fallback.is_some() {
                    warn(
                        warnings,
                        "Unsupported slide transition extension; imported the fallback.",
                    );
                }
                fallback.or(first)
            })
    })?;
    let effect = effect(node).unwrap_or_else(|| {
        warn(
            warnings,
            format!(
                "Unsupported or invalid slide transition {}; the original retains it.",
                effect_node(node).map_or("", |n| n.name.as_str())
            ),
        );
        Transition::default().effect
    });
    let sound = node.child("sndAc").and_then(|action| {
        let value = sound(action, warnings, load);
        if value.is_none() {
            warn(
                warnings,
                "Invalid or unsupported transition sound. The original retains the audio action.",
            );
        }
        value
    });
    let number = |s: &str| s.parse::<u32>().ok();
    Some(Transition {
        sound,
        effect,
        speed: attribute(
            node,
            "spd",
            |s| serde_json::from_value(json!(s)).ok(),
            warnings,
        ),
        duration_ms: attribute(node, "dur", number, warnings),
        advance_on_click: attribute(node, "advClick", boolean, warnings).unwrap_or(true),
        advance_after_ms: attribute(node, "advTm", number, warnings),
    })
}

pub(super) fn write(transition: &Transition, xml: &mut String) {
    const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
    const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    let mut attrs = String::new();
    if let Some(speed) = transition.speed {
        let code = match speed {
            TransitionSpeed::Fast => "fast",
            TransitionSpeed::Med => "med",
            TransitionSpeed::Slow => "slow",
        };
        write!(attrs, r#" spd="{code}""#).unwrap();
    }
    if !transition.advance_on_click {
        attrs.push_str(r#" advClick="0""#);
    }
    if let Some(ms) = transition.advance_after_ms {
        write!(attrs, r#" advTm="{ms}""#).unwrap();
    }
    let flip = matches!(transition.effect, TransitionEffect::Flip { .. });
    if flip {
        write!(
            xml,
            r#"<mc:AlternateContent xmlns:mc="{MC}" xmlns:p14="{P14}"><mc:Choice Requires="p14">"#
        )
        .unwrap();
    }
    write!(xml, "<p:transition{attrs}").unwrap();
    if let Some(ms) = transition.duration_ms {
        if !flip {
            write!(
                xml,
                r#" xmlns:p14="{P14}" xmlns:mc="{MC}" mc:Ignorable="p14""#
            )
            .unwrap();
        }
        write!(xml, r#" p14:dur="{ms}""#).unwrap();
    }
    xml.push('>');
    // Names and tokens are exclusively from the closed, typed effect enum.
    let effect = json!(transition.effect);
    let name = effect["kind"].as_str().unwrap();
    let prefix = if flip { "p14" } else { "p" };
    write!(xml, "<{prefix}:{name}").unwrap();
    for key in ["dir", "orient"] {
        if let Some(value) = effect[key].as_str() {
            write!(xml, r#" {key}="{value}""#).unwrap();
        }
    }
    if effect["through_black"] == Value::Bool(true) {
        xml.push_str(r#" thruBlk="1""#);
    }
    if let Some(n) = effect["spokes"].as_u64() {
        write!(xml, r#" spokes="{n}""#).unwrap();
    }
    xml.push_str("/>");
    write_sound(transition.sound.as_ref(), xml);
    xml.push_str("</p:transition>");
    if flip {
        write!(
            xml,
            r#"</mc:Choice><mc:Fallback><p:transition{attrs}><p:fade/>"#
        )
        .unwrap();
        write_sound(transition.sound.as_ref(), xml);
        xml.push_str("</p:transition></mc:Fallback></mc:AlternateContent>");
    }
}
