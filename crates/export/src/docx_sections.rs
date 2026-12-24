use super::*;
use crate::ooxml_import as opc;
use syntra_doc_engine::writer::{DocumentSection, RunningText, SectionLayout};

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

impl Plan {
    pub fn new(doc: &WriterDocument) -> Result<Self, String> {
        let p = &doc.professional;
        let first = DocumentSection {
            start_block: 0,
            page_settings: doc.page_settings.clone(),
            header: (!p.header.is_empty() || p.first_section.header_page_numbers).then(|| {
                RunningText {
                    text: p.header.clone(),
                    alignment: p.header_alignment,
                    page_numbers: p.first_section.header_page_numbers,
                }
            }),
            footer: (!p.footer.is_empty() || p.page_numbers).then(|| RunningText {
                text: p.footer.clone(),
                alignment: p.footer_alignment,
                page_numbers: p.page_numbers,
            }),
            different_first_page: p.different_first_page,
            layout: p.first_section.clone(),
        };
        let mut plan = Self::default();
        if p.even_and_odd_headers {
            plan.parts.push(Part{name:"settings.xml".into(),kind:"settings",id:"rSettings".into(),xml:r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:evenAndOddHeaders/></w:settings>"#.into()});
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
                    &section.header,
                    &layout.first_header,
                    &layout.even_header,
                ),
                (
                    "footer",
                    &section.footer,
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
                            xml: running_xml(
                                j == 0,
                                &value.text,
                                value.page_numbers,
                                value.alignment,
                            ),
                        });
                    }
                }
            }
            if let Some(kind) = &layout.break_kind {
                xml.push_str(&format!(r#"<w:type w:val="{}"/>"#, check_break(kind)?));
            }
            let settings = &section.page_settings;
            let twips = |mm: f32| (mm.max(0.) * 56.692_913).round() as u32;
            xml.push_str(&format!(
        "<w:pgSz w:w=\"{}\" w:h=\"{}\"{} /><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>",
        twips(settings.width_mm),
        twips(settings.height_mm),
        if matches!(settings.orientation, syntra_doc_engine::writer::Orientation::Landscape) {
            " w:orient=\"landscape\""
        } else {
            ""
        },
        twips(settings.margin_top),
        twips(settings.margin_right),
        twips(settings.margin_bottom),
        twips(settings.margin_left),
    ));

            if let Some(n) = layout.page_number_start {
                xml.push_str(&format!(r#"<w:pgNumType w:start="{n}"/>"#));
            }
            if section.different_first_page {
                xml.push_str("<w:titlePg/>");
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
fn running_xml(
    header: bool,
    text: &str,
    page_numbers: bool,
    alignment: Option<Alignment>,
) -> String {
    let alignment = furniture_alignment(alignment.unwrap_or(if header {
        Alignment::Left
    } else {
        Alignment::Center
    }));
    let tag = if header { "hdr" } else { "ftr" };
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{tag} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:pPr><w:jc w:val="{alignment}"/></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
        escape_xml(text)
    );
    if page_numbers {
        xml.push_str("<w:r><w:tab/><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>");
    }
    xml.push_str(&format!("</w:p></w:{tag}>"));
    xml
}

pub type Links = BTreeMap<String, opc::Relationship>;

pub fn path(links: &Links, kind: &str, fallback: &str) -> Result<String, String> {
    let mut matching = links
        .values()
        .filter(|r| r.kind.rsplit('/').next() == Some(kind));
    match matching.next() {
        Some(r) if r.external || matching.next().is_some() => {
            Err(format!("Invalid DOCX {kind} relationship"))
        }
        Some(r) => Ok(r.target.clone()),
        None => Ok(fallback.into()),
    }
}

pub fn read(archive: &mut opc::Archive<'_>, path: &str) -> Result<String, String> {
    String::from_utf8(opc::bytes(archive, path)?)
        .map_err(|_| format!("Invalid DOCX XML encoding in {path}"))
}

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

pub fn apply(
    doc: &mut WriterDocument,
    archive: &mut opc::Archive<'_>,
    links: &Links,
    entries: Vec<(usize, String)>,
    settings: &str,
) -> Result<(), String> {
    let p = &mut doc.professional;
    if !settings.is_empty() {
        p.even_and_odd_headers = opc::parse(settings)?
            .child("evenAndOddHeaders")
            .is_some_and(|n| n.flag("val").unwrap_or(true));
    }
    let mut start_block = 0;
    let mut budget = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;
    let mut cache = HashMap::<String, RunningText>::new();
    for (i, (end, xml)) in entries.into_iter().enumerate() {
        let root = opc::parse(&xml)?;
        let mut section = DocumentSection {
            start_block,
            page_settings: parse_page_settings(&xml).unwrap_or_default(),
            different_first_page: root
                .child("titlePg")
                .is_some_and(|n| n.flag("val").unwrap_or(true)),
            header: None,
            footer: None,
            layout: SectionLayout {
                break_kind: root
                    .child("type")
                    .and_then(|n| n.attr("val"))
                    .map(check_break)
                    .transpose()?
                    .map(str::to_owned),
                page_number_start: root
                    .child("pgNumType")
                    .and_then(|n| n.attr("start"))
                    .map(|v| v.parse().map_err(|_| "Invalid DOCX page number"))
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
            let id = node.attr("id").ok_or("Missing DOCX furniture reference")?;
            let rel = links
                .get(id)
                .filter(|r| !r.external && r.kind.rsplit('/').next() == Some(kind))
                .ok_or_else(|| format!("Invalid DOCX {kind} reference {id}"))?;
            let slot = match (kind, node.attr("type").unwrap_or("default")) {
                ("header", "first") => &mut section.layout.first_header,
                ("footer", "first") => &mut section.layout.first_footer,
                ("header", "even") => &mut section.layout.even_header,
                ("footer", "even") => &mut section.layout.even_footer,
                ("header", "default") => &mut section.header,
                ("footer", "default") => &mut section.footer,
                _ => return Err("Invalid DOCX running text scope".into()),
            };
            if slot.is_some() {
                return Err("Duplicate DOCX running text scope".into());
            }
            if !cache.contains_key(&rel.target) {
                let part = read(archive, &rel.target)?;
                let expected = if kind == "header" { "hdr" } else { "ftr" };
                if opc::parse(&part)?.name != expected {
                    return Err(format!("Invalid {kind} part"));
                }
                cache.insert(
                    rel.target.clone(),
                    RunningText {
                        text: xml_visible_text(&part),
                        alignment: part_alignment(&part),
                        page_numbers: has_page_field(&part),
                    },
                );
            }
            let value = &cache[&rel.target];
            budget = budget
                .checked_sub(value.text.len())
                .ok_or("DOCX running text too large")?;
            *slot = Some(value.clone());
            if matches!(node.attr("type"), Some("first" | "even")) || i > 0 {
                opc::warn(
                    &mut doc.metadata.import_warnings,
                    "Section and page-specific headers and footers are retained for export. Writer preview may display only default text.",
                );
            }
        }
        if i == 0 {
            doc.page_settings = section.page_settings;
            p.different_first_page = section.different_first_page;
            p.first_section = section.layout;
            if let Some(h) = section.header {
                p.header = h.text;
                p.header_alignment = h.alignment;
                p.first_section.header_page_numbers = h.page_numbers;
            }
            if let Some(f) = section.footer {
                p.footer = f.text;
                p.footer_alignment = f.alignment;
                p.page_numbers = f.page_numbers;
            }
        } else {
            p.sections.push(section);
        }
        start_block = end;
    }
    Ok(())
}
