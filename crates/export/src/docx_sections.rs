use super::*;
use crate::ooxml_import as opc;
use std::fmt::Write as _;
use syntra_doc_engine::writer::{
    DocumentGrid, DocumentSection, NoteKind, NoteNumbering, NoteRestart, NoteSettings,
    PageSettings, RunningText, SectionLayout, TextColumn, TextColumns,
};

pub(super) struct Part {
    pub name: String,
    pub id: String,
    pub kind: &'static str,
    pub xml: String,
}

#[derive(Default)]
pub(super) struct Plan {
    pub parts: Vec<Part>,
    boundaries: BTreeMap<usize, String>,
    pub last: String,
}

fn check_break(value: &str) -> Result<&str, String> {
    match value {
        "continuous" | "nextPage" | "evenPage" | "oddPage" | "nextColumn" => Ok(value),
        _ => Err("Invalid DOCX section break".into()),
    }
}

fn read_note_settings(
    node: &opc::Node,
    mut settings: NoteSettings,
) -> Result<NoteSettings, String> {
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        let Some(part) = node.child(&format!("{}Pr", notes::name(kind))) else {
            continue;
        };
        let rule = settings.entry(kind).or_default();
        for child in &part.children {
            let value = || {
                child
                    .attr("val")
                    .ok_or_else(|| format!("Missing {} value", child.name))
            };
            match child.name.as_str() {
                "numFmt" => {
                    rule.format = Some(value()?.to_owned());
                    rule.pattern = child.attr("format").map(str::to_owned);
                }
                "numStart" => {
                    rule.start = Some(value()?.parse().map_err(|_| "Invalid note number")?)
                }
                "numRestart" => {
                    rule.restart = Some(match value()? {
                        "eachPage" => NoteRestart::EachPage,
                        "eachSect" => NoteRestart::EachSect,
                        "continuous" => NoteRestart::Continuous,
                        _ => return Err("Invalid note restart policy".into()),
                    })
                }
                _ => {}
            }
        }
    }
    Ok(settings)
}

fn write_note_settings(settings: &NoteSettings, xml: &mut String) {
    for (
        &kind,
        NoteNumbering {
            format,
            pattern,
            start,
            restart,
        },
    ) in settings
    {
        let name = notes::name(kind);
        xml.push_str(&format!("<w:{name}Pr>"));
        if let Some(fmt) = format {
            xml.push_str(&format!(r#"<w:numFmt w:val="{}""#, escape_xml(fmt)));
            if let Some(pattern) = pattern {
                xml.push_str(&format!(r#" w:format="{}""#, escape_xml(pattern)));
            }
            xml.push_str("/>");
        }
        if let Some(n) = start {
            xml.push_str(&format!(r#"<w:numStart w:val="{n}"/>"#));
        }
        if let Some(policy) = restart {
            let restart = match policy {
                NoteRestart::Continuous => "continuous",
                NoteRestart::EachSect => "eachSect",
                NoteRestart::EachPage => "eachPage",
            };
            xml.push_str(&format!(r#"<w:numRestart w:val="{restart}"/>"#));
        }
        xml.push_str(&format!("</w:{name}Pr>"));
    }
}

fn section_measure(node: &opc::Node, key: &str) -> Result<u32, String> {
    twips(node.attr(key).unwrap_or("0"))
        .ok_or_else(|| format!("Invalid {}@{key} length", node.name))
}

const TWIPS_PER_MM: f32 = 1440. / 25.4;

fn page_twips(mm: f32) -> u32 {
    (mm * TWIPS_PER_MM).round() as u32
}

fn default_page() -> PageSettings {
    // Saving always writes pgSz in whole twips. Use that same grid on the
    // first layout, since a subpixel height change can move a bottom note.
    let mut page = PageSettings::default();
    for mm in [&mut page.width_mm, &mut page.height_mm] {
        *mm = page_twips(*mm) as f32 / TWIPS_PER_MM;
    }
    page
}

fn page_settings(root: &opc::Node) -> Result<PageSettings, String> {
    use syntra_doc_engine::writer::Orientation;
    let mut page = default_page();
    if let Some(size) = root.child("pgSz") {
        for (key, target) in [("w", &mut page.width_mm), ("h", &mut page.height_mm)] {
            if size.attr(key).is_some() {
                *target = section_measure(size, key)? as f32 / TWIPS_PER_MM;
            }
        }
        if size.attr("orient") == Some("landscape") {
            page.orientation = Orientation::Landscape;
        }
    }
    if let Some(margin) = root.child("pgMar") {
        for (key, target) in [
            ("top", &mut page.margin_top),
            ("bottom", &mut page.margin_bottom),
            ("left", &mut page.margin_left),
            ("right", &mut page.margin_right),
        ] {
            if let Some(raw) = margin.attr(key) {
                let value = if matches!(key, "top" | "bottom") {
                    signed_twips(raw).map(|v| v as f32)
                } else {
                    twips(raw).map(|v| v as f32)
                };
                *target =
                    value.ok_or_else(|| format!("Invalid pgMar@{key} length"))? / TWIPS_PER_MM;
            }
        }
    }
    Ok(page)
}

fn parse_columns(node: &opc::Node) -> Result<TextColumns, String> {
    let flag = |key: &str, default| match node.attr(key) {
        None => Ok(default),
        Some("1" | "true" | "on") => Ok(true),
        Some("0" | "false" | "off") => Ok(false),
        _ => Err(format!("Invalid column {key}")),
    };
    let separator = flag("sep", false)?;
    let layout = if flag("equalWidth", true)? {
        TextColumns::Equal {
            count: node
                .attr("num")
                .unwrap_or("1")
                .parse()
                .map_err(|_| "Invalid column count")?,
            gap: section_measure(node, "space")?,
            separator,
        }
    } else {
        let mut columns = Vec::new();
        for col in node.children.iter().filter(|child| child.name == "col") {
            if columns.len() >= TextColumns::MAX_COUNT {
                return Err("Unsupported section column count".into());
            }
            columns.push(TextColumn {
                width: section_measure(col, "w")?,
                gap: section_measure(col, "space")?,
            });
        }
        TextColumns::Explicit { columns, separator }
    };
    layout.validate()?;
    Ok(layout)
}

fn write_columns(layout: &TextColumns, xml: &mut String) -> Result<(), String> {
    layout.validate()?;
    match layout {
        TextColumns::Equal {
            count,
            gap,
            separator,
        } => {
            write!(
                xml,
                r#"<w:cols w:equalWidth="1" w:num="{count}" w:space="{gap}" w:sep="{}"/>"#,
                u8::from(*separator)
            )
            .unwrap();
        }
        TextColumns::Explicit { columns, separator } => {
            write!(
                xml,
                r#"<w:cols w:equalWidth="0" w:sep="{}">"#,
                u8::from(*separator)
            )
            .unwrap();
            for col in columns {
                write!(xml, r#"<w:col w:w="{}" w:space="{}"/>"#, col.width, col.gap).unwrap();
            }
            xml.push_str("</w:cols>");
        }
    }
    Ok(())
}

impl Plan {
    pub fn new(doc: &WriterDocument) -> Result<Self, String> {
        let p = &doc.professional;
        let first = DocumentSection {
            start_block: 0,
            page_settings: doc.page_settings.clone(),
            layout: p.first_section.clone(),
        };
        let mut plan = Self::default();
        let mut tail = super::styles::theme_languages(p);
        let symbols = p.field_symbols;
        symbols.validate()?;
        for (tag, symbol) in [
            ("decimalSymbol", symbols.decimal),
            ("listSeparator", symbols.list),
        ] {
            if let Some(c) = symbol {
                write!(tail, r#"<w:{tag} w:val="{c}"/>"#).unwrap();
            }
        }
        let tabs = p
            .default_tab_twips
            .map(|step| format!(r#"<w:defaultTabStop w:val="{step}"/>"#))
            .unwrap_or_default();
        let compat = if p.ignore_numbering_indent {
            "<w:compat><w:doNotUseIndentAsNumberingTabStop/></w:compat>"
        } else {
            ""
        };
        if p.even_and_odd_headers || !tail.is_empty() || !tabs.is_empty() || !compat.is_empty() {
            let parity = if p.even_and_odd_headers {
                "<w:evenAndOddHeaders/>"
            } else {
                ""
            };
            plan.parts.push(Part{name:"settings.xml".into(),kind:"settings",id:"rSettings".into(),xml:format!(r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{tabs}{parity}{compat}{tail}</w:settings>"#)});
        }
        let mut counts = [0; 2];
        let mut start = 0;
        for (i, section) in std::iter::once(&first).chain(&p.sections).enumerate() {
            if i > 0 {
                if section.start_block <= start || section.start_block > doc.body.len() {
                    return Err("Invalid DOCX section boundary".into());
                }
                start = section.start_block;
                plan.boundaries
                    .insert(start - 1, std::mem::take(&mut plan.last));
            }
            let layout = &section.layout;
            let mut xml = String::from("<w:sectPr>");
            for (j, (kind, default, first, even)) in [
                (
                    "header",
                    &section.layout.header,
                    &layout.first_header,
                    &layout.even_header,
                ),
                (
                    "footer",
                    &section.layout.footer,
                    &layout.first_footer,
                    &layout.even_footer,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                for (scope, value) in [("default", default), ("first", first), ("even", even)] {
                    if let Some(value) = value {
                        counts[j] += 1;
                        let id = format!("r{kind}{}", counts[j]);
                        xml.push_str(&format!(
                            r#"<w:{kind}Reference w:type="{scope}" r:id="{id}"/>"#
                        ));
                        plan.parts.push(Part {
                            name: format!("{kind}{}.xml", counts[j]),
                            kind,
                            id,
                            xml: fields::running_xml(j == 0, value, symbols)?,
                        });
                    }
                }
            }
            write_note_settings(&layout.note_numbering, &mut xml);
            if let Some(kind) = &layout.break_kind {
                xml.push_str(&format!(r#"<w:type w:val="{}"/>"#, check_break(kind)?));
            }
            let settings = &section.page_settings;
            let signed = |mm: f32| (mm * TWIPS_PER_MM).round() as i32;
            xml.push_str(&format!(
        "<w:pgSz w:w=\"{}\" w:h=\"{}\"{} /><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>",
        page_twips(settings.width_mm),
        page_twips(settings.height_mm),
        if matches!(settings.orientation, syntra_doc_engine::writer::Orientation::Landscape) {
            " w:orient=\"landscape\""
        } else {
            ""
        },
        signed(settings.margin_top),
        page_twips(settings.margin_right),
        signed(settings.margin_bottom),
        page_twips(settings.margin_left),
        layout.header_distance_twips.unwrap_or(720),
        layout.footer_distance_twips.unwrap_or(720),
    ));

            if layout.page_number_start.is_some() || layout.page_number_format.is_some() {
                xml.push_str("<w:pgNumType");
                if let Some(start) = layout.page_number_start {
                    write!(xml, r#" w:start="{start}""#).unwrap();
                }
                if let Some(fmt) = &layout.page_number_format {
                    write!(xml, r#" w:fmt="{}""#, escape_xml(fmt)).unwrap();
                }
                xml.push_str("/>");
            }
            if let Some(columns) = &layout.columns {
                write_columns(columns, &mut xml)?;
            }
            if section.layout.different_first_page {
                xml.push_str("<w:titlePg/>");
            }
            write_text_flow(&mut xml, layout.text_flow);
            if let Some(grid) = &layout.grid {
                write!(
                    xml,
                    r#"<w:docGrid w:type="{}" w:linePitch="{}""#,
                    escape_xml(&grid.kind),
                    grid.line_pitch_twips
                )
                .unwrap();
                if let Some(space) = grid.char_space {
                    write!(xml, r#" w:charSpace="{space}""#).unwrap();
                }
                xml.push_str("/>");
            }
            xml.push_str("</w:sectPr>");
            plan.last = xml;
        }
        Ok(plan)
    }

    pub fn after(&self, index: usize, xml: &mut String) {
        let Some(props) = self.boundaries.get(&index) else {
            return;
        };
        if xml.ends_with("</w:p>")
            && let Some(pos) = xml.rfind("<w:p>")
        {
            if let Some(end) = xml[pos..].find("</w:pPr>") {
                xml.insert_str(pos + end, props);
            } else {
                xml.insert_str(pos + 5, &format!("<w:pPr>{props}</w:pPr>"));
            }
        } else {
            xml.push_str(&format!("<w:p><w:pPr>{props}</w:pPr></w:p>"));
        }
    }
}

pub type Links = opc::Links;

pub fn capture(fragment: &str) -> Result<Option<String>, String> {
    if !fragment.contains("sectPr") {
        return Ok(None);
    }
    let mut r = Reader::from_str(fragment);
    loop {
        let start = r.buffer_position() as usize;
        match r.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) if e.local_name().as_ref() == b"sectPr" => {
                r.read_to_end(e.name()).map_err(|e| e.to_string())?;
            }
            Event::Empty(e) if e.local_name().as_ref() == b"sectPr" => {}
            Event::Start(e) if e.local_name().as_ref() == b"pPrChange" => {
                r.read_to_end(e.name()).map_err(|e| e.to_string())?;
                continue;
            }
            Event::Eof => return Ok(None),
            _ => continue,
        }
        return Ok(Some(fragment[start..r.buffer_position() as usize].into()));
    }
}

fn apply_grid(format: &mut ParagraphFormat, spacing: Spacing, pitch: f32) {
    if format.line_height_pt.is_none() && format.snap_to_grid != Some(false) {
        format.snap_to_grid = Some(true);
        format.line_height_pt = Some(pitch * format.spacing.unwrap_or(spacing).line_height);
    }
}

fn apply_list_grid(items: &mut [ListItem], pitch: f32) {
    for item in items {
        if let Some(layout) = &mut item.layout {
            apply_grid(&mut layout.format, layout.spacing, pitch);
        }
        apply_list_grid(&mut item.children, pitch);
    }
}

pub fn read_settings(
    doc: &mut WriterDocument,
    settings: &import::XmlPart,
    region: syntra_doc_engine::writer::FieldSymbols,
) -> Result<NoteSettings, Diagnostic> {
    let p = &mut doc.professional;
    let mut defaults = NoteSettings::new();
    if !settings.xml.is_empty() {
        let root = opc::parse(&settings.xml).map_err(|msg| settings.invalid("/settings", msg))?;
        if root.child("attachedTemplate").is_some() {
            doc.metadata.record_loss(Diagnostic::new(
                Category::Omission,
                &settings.path,
                "/settings/attachedTemplate",
                "Attached template was not loaded. Only the original retains the template reference.",
            ));
        }
        let symbol = |tag: &str| {
            let mut nodes = root.children.iter().filter(|child| child.name == tag);
            let Some(node) = nodes.next() else {
                return Ok(None);
            };
            let location = format!("/settings/{tag}");
            if nodes.next().is_some() {
                return Err(settings.invalid(&location, "Duplicate field symbol"));
            }
            node.attr("val")
                .and_then(|s| s.parse::<char>().ok())
                .map(Some)
                .ok_or_else(|| {
                    settings.invalid(&location, "Expected one field separator character")
                })
        };
        p.field_symbols.decimal = symbol("decimalSymbol")?;
        p.field_symbols.list = symbol("listSeparator")?;
        p.ignore_numbering_indent = root
            .child("compat")
            .and_then(|c| c.child("doNotUseIndentAsNumberingTabStop"))
            .is_some_and(|n| n.flag("val").unwrap_or(true));
        p.default_tab_twips = root
            .child("defaultTabStop")
            .map(|n| section_measure(n, "val"))
            .transpose()
            .map_err(|msg| settings.invalid("/settings/defaultTabStop", msg))?;
        p.even_and_odd_headers = root
            .child("evenAndOddHeaders")
            .is_some_and(|n| n.flag("val").unwrap_or(true));
        defaults = read_note_settings(&root, defaults)
            .map_err(|msg| settings.invalid("/settings", msg))?;
    }
    p.field_symbols = p
        .field_symbols
        .with_defaults(region)
        .map_err(|msg| settings.invalid("/settings", msg))?;
    Ok(defaults)
}

pub fn apply(
    doc: &mut WriterDocument,
    archive: &mut opc::Archive<'_>,
    links: &Links,
    entries: Vec<(usize, String)>,
    styles: &ImportStyles,
    defaults: NoteSettings,
    main: &import::XmlPart,
) -> Result<(), Diagnostic> {
    let p = &mut doc.professional;
    p.first_section.note_numbering = defaults.clone();
    if entries.is_empty() {
        doc.page_settings = default_page();
    }
    let mut format_index = None;
    let mut start_block = 0;
    let mut budget = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;
    let mut cache = HashMap::<String, (RunningText, usize)>::new();
    for (i, (end, xml)) in entries.into_iter().enumerate() {
        let position = format!("sectPr[{}]", i + 1);
        let invalid = |message: &str| main.invalid(&position, message);
        let root = opc::parse(&xml).map_err(|msg| invalid(&msg))?;
        let note_numbering =
            read_note_settings(&root, defaults.clone()).map_err(|msg| invalid(&msg))?;
        if note_numbering
            .values()
            .any(|r| r.restart == Some(NoteRestart::EachPage))
        {
            doc.metadata.record_loss(Diagnostic::new(
                Category::Approximation,
                &main.path,
                &position,
                "Note numbering restarts at explicit page breaks only in the preview.",
            ));
        }
        let columns = root
            .child("cols")
            .map(parse_columns)
            .transpose()
            .map_err(|msg| main.invalid(&format!("{position}/cols"), msg))?;
        let grid = root.child("docGrid").and_then(|node| {
            let kind = node.attr("type")?;
            if !matches!(kind, "lines" | "linesAndChars" | "snapToChars") {
                return None;
            }
            Some(DocumentGrid {
                kind: kind.to_owned(),
                line_pitch_twips: node.attr("linePitch")?.parse().ok().filter(|n| *n > 0)?,
                char_space: node.attr("charSpace").and_then(|s| s.parse().ok()),
            })
        });
        if let Some(grid) = &grid {
            let index = format_index.get_or_insert_with(|| {
                p.paragraph_formats
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (f.block_id, i))
                    .collect::<HashMap<_, _>>()
            });
            let pitch = grid.line_pitch_twips as f32 / 20.;
            for block in &mut doc.body[start_block..end] {
                let (id, spacing) = match block {
                    Block::Paragraph(para) => (para.id, para.spacing),
                    Block::Heading(heading) => (heading.id, Spacing::default()),
                    Block::List(list) => {
                        apply_list_grid(&mut list.items, pitch);
                        continue;
                    }
                    // The body grid does not apply inside table cells.
                    _ => continue,
                };
                if let Some(&i) = index.get(&id) {
                    apply_grid(&mut p.paragraph_formats[i], spacing, pitch);
                }
            }
        }
        let distance = |key| {
            root.child("pgMar")
                .filter(|m| m.attr(key).is_some())
                .map(|m| section_measure(m, key))
                .transpose()
                .map_err(|msg| invalid(&msg))
        };
        let mut section = DocumentSection {
            start_block,
            page_settings: page_settings(&root).map_err(|msg| invalid(&msg))?,
            layout: SectionLayout {
                text_flow: root
                    .child("textDirection")
                    .map(|node| text_flow(node.attr("val")))
                    .transpose()
                    .map_err(|msg| invalid(&msg))?,
                grid,
                header_distance_twips: distance("header")?,
                footer_distance_twips: distance("footer")?,
                different_first_page: root
                    .child("titlePg")
                    .is_some_and(|n| n.flag("val").unwrap_or(true)),
                page_number_format: root
                    .child("pgNumType")
                    .and_then(|n| n.attr("fmt"))
                    .map(str::to_owned),
                note_numbering,
                columns,
                break_kind: root
                    .child("type")
                    .and_then(|n| n.attr("val"))
                    .map(check_break)
                    .transpose()
                    .map_err(|msg| invalid(&msg))?
                    .map(str::to_owned),
                page_number_start: root
                    .child("pgNumType")
                    .and_then(|n| n.attr("start"))
                    .map(|v| v.parse().map_err(|_| invalid("Invalid DOCX page number")))
                    .transpose()?,
                ..Default::default()
            },
        };
        for node in &root.children {
            let kind = match node.name.as_str() {
                "headerReference" => "header",
                "footerReference" => "footer",
                _ => continue,
            };
            let location = format!(
                "{position}/{}[{}]",
                node.name,
                node.attr("type").unwrap_or("default")
            );
            let reference = |message: &str| {
                Diagnostic::new(
                    Category::InvalidRelationship,
                    &main.path,
                    &location,
                    message,
                )
            };
            let id = node
                .attr("id")
                .ok_or_else(|| reference("Missing DOCX furniture reference"))?;
            let rel = links
                .get(id)
                .filter(|r| !r.external && r.kind.rsplit('/').next() == Some(kind))
                .ok_or_else(|| reference(&format!("Invalid DOCX {kind} reference {id}")))?;
            let slot = match (kind, node.attr("type").unwrap_or("default")) {
                ("header", "first") => &mut section.layout.first_header,
                ("footer", "first") => &mut section.layout.first_footer,
                ("header", "even") => &mut section.layout.even_header,
                ("footer", "even") => &mut section.layout.even_footer,
                ("header", "default") => &mut section.layout.header,
                ("footer", "default") => &mut section.layout.footer,
                _ => return Err(reference("Invalid DOCX running text scope")),
            };
            if slot.is_some() {
                return Err(reference("Duplicate DOCX running text scope"));
            }
            if !cache.contains_key(&rel.target) {
                let part = import::XmlPart::load(archive, rel.target.clone())?;
                let expected = if kind == "header" { "hdr" } else { "ftr" };
                part.validate(expected)?;
                let line =
                    fields::read(&part.xml, &rel.target, styles, p.field_symbols, |warning| {
                        doc.metadata.record_loss(warning)
                    })?;
                cache.insert(rel.target.clone(), line);
            }
            let (value, bytes) = &cache[&rel.target];
            budget = budget.checked_sub(*bytes).ok_or_else(|| {
                Diagnostic::new(
                    Category::ResourceLimit,
                    &rel.target,
                    &location,
                    "DOCX running text too large",
                )
            })?;
            *slot = Some(value.clone());
        }
        if i == 0 {
            doc.page_settings = section.page_settings;
            p.first_section = section.layout;
        } else {
            p.sections.push(section);
        }
        start_block = end;
    }
    // The first supported value says nothing about a later counter in the
    // same language. Deduplicate failures only after checking the actual value.
    let mut missing = std::collections::BTreeSet::new();
    p.visit_note_numbers(&doc.body, &doc.page_settings, |note, section, number, rule| {
        let Some(fmt) = rule.format.as_deref() else {
            return;
        };
        let language = note
            .language
            .as_deref()
            .or(p.numbering_language());
        if syntra_doc_engine::writer::try_format_number(
            number,
            fmt,
            rule.pattern.as_deref(),
            language,
        )
        .is_none() && missing.insert((section, note.kind, language))
        {
            let language = language.unwrap_or("en");
            doc.metadata.record_loss(Diagnostic::new(
                Category::Approximation,
                &main.path,
                format!("sectPr[{}]/{}Pr/numFmt", section + 1, notes::name(note.kind)),
                format!("Unsupported note numbering {fmt} for {language}. The first affected value is {number}. Preview and PDF use decimal numbering for unsupported values. DOCX retains the original format."),
            ));
        }
    });
    Ok(())
}
