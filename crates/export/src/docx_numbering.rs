//! Native DOCX numbering rules, counters and series shared across list blocks.
use super::*;

pub(super) fn series_id(index: usize) -> u32 {
    // 1 and 2 are reserved for the built-in bullet and decimal definitions.
    index as u32 + 3
}

pub(super) fn numbering_xml(series: &[Vec<ListLevel>]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="0">"#,
    );
    let bullet_symbols = ["•", "◦", "▪"];
    for level in 0..=8 {
        let left = (level + 1) * 720;
        let symbol = bullet_symbols[level as usize % bullet_symbols.len()];
        xml.push_str(&format!(
            r#"<w:lvl w:ilvl="{level}"><w:numFmt w:val="bullet"/><w:lvlText w:val="{symbol}"/><w:pPr><w:ind w:left="{left}" w:hanging="360"/></w:pPr></w:lvl>"#,
        ));
    }
    xml.push_str(r#"</w:abstractNum><w:abstractNum w:abstractNumId="1">"#);
    for level in 0..=8 {
        let left = (level + 1) * 720;
        let number = level + 1;
        xml.push_str(&format!(
            r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%{number}."/><w:pPr><w:ind w:left="{left}" w:hanging="360"/></w:pPr></w:lvl>"#,
        ));
    }
    xml.push_str("</w:abstractNum>");
    // Write one definition per used instance, folding startOverride into start.
    // All abstract definitions must precede all concrete instances.
    for (index, levels) in series.iter().enumerate() {
        let abstract_id = series_id(index) - 1;
        xml.push_str(&format!(
            r#"<w:abstractNum w:abstractNumId="{abstract_id}">"#
        ));
        for rule in levels {
            let level = rule.level;
            xml.push_str(&format!(
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="{}"/><w:numFmt w:val="{}""#,
                rule.start,
                escape_xml(&rule.format)
            ));
            if let Some(pattern) = &rule.pattern {
                xml.push_str(&format!(r#" w:format="{}""#, escape_xml(pattern)));
            }
            xml.push_str("/>");
            if rule.restart_after != level.checked_sub(1) {
                let val = rule.restart_after.map_or(0, |n| n.saturating_add(1));
                xml.push_str(&format!(r#"<w:lvlRestart w:val="{val}"/>"#));
            }
            if rule.legal {
                xml.push_str("<w:isLgl/>");
            }
            if let Some(suffix) = &rule.suffix {
                xml.push_str(&format!(r#"<w:suff w:val="{}"/>"#, escape_xml(suffix)));
            }
            xml.push_str(&format!(
                r#"<w:lvlText w:val="{}"/>"#,
                escape_xml(&rule.text)
            ));
            if !rule.tabs.is_empty() {
                xml.push_str(&format!("<w:pPr>{}</w:pPr>", tabs_xml(&rule.tabs)));
            }
            if rule.font.is_some()
                || rule.half_points.is_some()
                || rule.language.is_some()
                || rule.bold.is_some()
                || rule.italic.is_some()
            {
                xml.push_str("<w:rPr>");
                if let Some(font) = &rule.font {
                    xml.push_str(&format!(
                        r#"<w:rFonts w:ascii="{0}" w:hAnsi="{0}"/>"#,
                        escape_xml(font)
                    ));
                }
                styles::flag(&mut xml, "b", rule.bold);
                styles::flag(&mut xml, "i", rule.italic);
                if let Some(size) = rule.half_points {
                    xml.push_str(&format!(r#"<w:sz w:val="{size}"/>"#));
                }
                if let Some(lang) = &rule.language {
                    xml.push_str(&format!(r#"<w:lang w:val="{}"/>"#, escape_xml(lang)));
                }
                xml.push_str("</w:rPr>");
            }
            xml.push_str("</w:lvl>");
        }
        xml.push_str("</w:abstractNum>");
    }
    for id in 1..series_id(series.len()) {
        xml.push_str(&format!(
            r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{}"/></w:num>"#,
            id - 1
        ));
    }
    xml.push_str("</w:numbering>");
    xml
}

pub(super) struct NumberingLevel {
    pub(super) rule: ListLevel,
    pub(super) paragraph: ParagraphProperties,
}

pub(super) struct SeriesState {
    index: usize,
    counters: ListCounters,
}

#[derive(Default)]
struct Instance {
    abstract_id: String,
    starts: HashMap<u32, u32>,
    overrides: BTreeMap<u32, NumberingLevel>,
}

#[derive(Default)]
pub(super) struct NumberingDefinitions {
    levels: HashMap<String, BTreeMap<u32, NumberingLevel>>,
    instances: HashMap<String, Instance>,
}

impl NumberingDefinitions {
    // Resolve only used instances. A level override replaces formatting,
    // but Word takes restart triggers and initial values from the abstract
    // definition, with startOverride taking precedence for this instance.
    pub(super) fn resolve(
        &self,
        reference: &NumberingRef,
        context: &mut ImportContext,
        language: Option<&str>,
    ) -> Option<(&NumberingLevel, ListPosition, Option<String>)> {
        let id = &reference.num_id;
        let instance = self.instances.get(id)?;
        let abstract_level = |n: &u32| self.levels.get(&instance.abstract_id)?.get(n);
        let effective = |n: &u32| instance.overrides.get(n).or_else(|| abstract_level(n));
        let definition = effective(&reference.level)?;
        let state = context
            .numbering_state
            .entry(id.clone())
            .or_insert_with(|| {
                let index = context.list_series.len();
                let levels = (0..9)
                    .filter_map(|n| {
                        let mut rule = effective(&n)?.rule.clone();
                        let parent = abstract_level(&n);
                        rule.start = instance
                            .starts
                            .get(&n)
                            .copied()
                            .or_else(|| parent.map(|p| p.rule.start))
                            .unwrap_or(1);
                        if let Some(parent) = parent {
                            rule.restart_after = parent.rule.restart_after;
                        }
                        Some(rule)
                    })
                    .collect();
                context.list_series.push(levels);
                SeriesState {
                    index,
                    counters: ListCounters::default(),
                }
            });
        let position = ListPosition {
            series: state.index,
            level: reference.level,
        };
        let label = state.counters.advance(
            &context.list_series[state.index],
            reference.level,
            language.or(context.default_language.as_deref()),
            |level, lang| {
                context
                    .unsupported_labels
                    .insert((id.clone(), level, lang.to_owned()));
            },
        );
        Some((definition, position, label))
    }
}

#[derive(Clone)]
pub(super) struct NumberingRef {
    pub(super) num_id: String,
    pub(super) level: u32,
}

pub(super) fn parse_numbering(xml: &str) -> Result<NumberingDefinitions, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut defs = NumberingDefinitions::default();
    let mut abstract_id = None;
    let mut instance: Option<(String, Instance)> = None;
    let mut override_level: Option<u32> = None;
    let mut current: Option<NumberingLevel> = None;
    let level_index = |e: &BytesStart| attr_val(e, b"ilvl")?.parse::<u32>().ok().filter(|n| *n < 9);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"pPr" => {
                let paragraph = parse_p_pr(&mut reader)?;
                if let Some(level) = current.as_mut() {
                    let mut paragraph = paragraph;
                    level.rule.tabs = std::mem::take(&mut paragraph.tabs).into_values().collect();
                    level.paragraph.overlay(&paragraph);
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let value = || attr_val(&e, b"val");
                let number = || value()?.parse::<u32>().ok();
                match e.local_name().as_ref() {
                    b"abstractNum" => abstract_id = attr_val(&e, b"abstractNumId"),
                    b"lvl" => {
                        let index = if instance.is_some() {
                            override_level
                        } else {
                            level_index(&e)
                        };
                        current = index.map(|level| NumberingLevel {
                            rule: ListLevel {
                                level,
                                start: 1,
                                restart_after: level.checked_sub(1),
                                text: format!("%{}.", level + 1),
                                format: "decimal".into(),
                                pattern: None,
                                language: None,
                                font: None,
                                half_points: None,
                                suffix: None,
                                tabs: Vec::new(),
                                bold: None,
                                italic: None,
                                legal: false,
                            },
                            paragraph: ParagraphProperties::default(),
                        });
                    }
                    b"num" => instance = attr_val(&e, b"numId").map(|id| (id, Instance::default())),
                    b"lvlOverride" => override_level = level_index(&e),
                    b"startOverride" => {
                        if let (Some((_, num)), Some(level), Some(start)) =
                            (instance.as_mut(), override_level, number())
                        {
                            num.starts.insert(level, start);
                        }
                    }
                    b"abstractNumId" => {
                        if let (Some((_, num)), Some(id)) = (instance.as_mut(), value()) {
                            num.abstract_id = id;
                        }
                    }
                    name => {
                        if let Some(level) = &mut current {
                            let rule = &mut level.rule;
                            match name {
                                b"numFmt" => {
                                    if let Some(format) = value() {
                                        rule.format = format;
                                        rule.pattern = attr_val(&e, b"format");
                                    }
                                }
                                b"lang" => {
                                    rule.language = value().or_else(|| attr_val(&e, b"eastAsia"))
                                }
                                b"rFonts" => {
                                    rule.font =
                                        attr_val(&e, b"ascii").or_else(|| attr_val(&e, b"hAnsi"))
                                }
                                b"b" => rule.bold = Some(run_property_enabled(&e)),
                                b"i" => rule.italic = Some(run_property_enabled(&e)),
                                b"sz" => rule.half_points = measure(&e, b"val", half_points)?,
                                b"suff" => rule.suffix = value(),
                                b"isLgl" => rule.legal = run_property_enabled(&e),
                                b"start" if instance.is_none() => {
                                    if let Some(n) = number() {
                                        rule.start = n;
                                    }
                                }
                                b"lvlText" => rule.text = value().unwrap_or_default(),
                                b"lvlRestart" if instance.is_none() => {
                                    if let Some(n) =
                                        number().filter(|n| *n <= rule.level && *n <= 7)
                                    {
                                        rule.restart_after = n.checked_sub(1);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"lvl" => {
                    if let Some(level) = current.take() {
                        if let Some((_, num)) = &mut instance {
                            num.overrides.insert(level.rule.level, level);
                        } else if let Some(id) = &abstract_id {
                            defs.levels
                                .entry(id.clone())
                                .or_default()
                                .insert(level.rule.level, level);
                        }
                    }
                }
                b"abstractNum" => abstract_id = None,
                b"lvlOverride" => override_level = None,
                b"num" => {
                    if let Some((id, num)) = instance.take() {
                        defs.instances.insert(id, num);
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse numbering: {e}")),
            _ => {}
        }
    }
    Ok(defs)
}
