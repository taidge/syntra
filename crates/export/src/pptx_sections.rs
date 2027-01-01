//! Office 2010 section membership is an ordered partition of p:sldIdLst.
use crate::ooxml_import::{Namespace, Node};
use std::{collections::HashSet, fmt::Write};
use syntra_doc_engine::slides::SlideSection;
use uuid::Uuid;

const URI: &str = "{521415D9-36F7-43E2-AB2F-B90AF26B5E84}";
const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";

pub(super) fn read(root: &Node, pages: &[(u32, String)]) -> Result<Vec<SlideSection>, String> {
    let mut extensions = root
        .children
        .iter()
        .filter(|n| n.name == "extLst" && n.namespace == Namespace::Presentation)
        .flat_map(|n| &n.children)
        .filter(|n| {
            n.name == "ext"
                && n.namespace == Namespace::Presentation
                && n.attrs
                    .get("uri")
                    .is_some_and(|v| v.eq_ignore_ascii_case(URI))
        });
    let Some(extension) = extensions.next() else {
        return Ok(Vec::new());
    };
    let [list] = extension.children.as_slice() else {
        return Err("Expected a single sectionLst".into());
    };
    if extensions.next().is_some()
        || list.namespace != Namespace::PowerPoint2010
        || list.name != "sectionLst"
        || list.children.is_empty()
    {
        return Err("Invalid or repeated PowerPoint section list".into());
    }
    let mut sections = Vec::new();
    let mut ids = HashSet::new();
    let mut index = 0;
    for (i, section) in list.children.iter().enumerate() {
        let loc = format!("section[{}]", i + 1);
        if section.name != "section" || section.namespace != Namespace::PowerPoint2010 {
            return Err(format!("{loc}: expected a PowerPoint section"));
        }
        let id = match section.attrs.get("id") {
            Some(value) => {
                Uuid::parse_str(value).map_err(|_| format!("{loc}: invalid section ID {value}"))?
            }
            None => Uuid::new_v4(),
        };
        if !ids.insert(id) {
            return Err(format!("{loc}: duplicate section ID {id}"));
        }
        let mut lists = section.children.iter().filter(|n| n.name == "sldIdLst");
        let Some(members) = lists
            .next()
            .filter(|n| n.namespace == Namespace::PowerPoint2010 && lists.next().is_none())
        else {
            return Err(format!("{loc}: expected one sldIdLst"));
        };
        for item in &members.children {
            let value = item.attrs.get("id").map(String::as_str).unwrap_or("");
            let expected = pages.get(index).map(|p| p.0);
            if item.name != "sldId"
                || item.namespace != Namespace::PowerPoint2010
                || expected.is_none()
                || value.parse::<u32>().ok() != expected
            {
                return Err(format!(
                    "{loc}: slide ID {value} does not match presentation position {}",
                    index + 1
                ));
            }
            index += 1;
        }
        sections.push(SlideSection {
            id,
            name: section.attrs.get("name").cloned().unwrap_or_default(),
            slide_count: members.children.len(),
        });
    }
    if let Some((id, _)) = pages.get(index) {
        return Err(format!("Slide ID {id} missing from sections"));
    }
    Ok(sections)
}

pub(super) fn write(xml: &mut String, sections: &[SlideSection], pages: &[u32]) {
    if sections.is_empty() {
        return;
    }
    write!(
        xml,
        r#"<p:extLst><p:ext uri="{URI}"><p14:sectionLst xmlns:p14="{P14}">"#
    )
    .unwrap();
    let mut pages = pages.iter();
    for section in sections {
        let name = super::escape_xml(&section.name)
            .replace('\n', "&#10;")
            .replace('\r', "&#13;")
            .replace('\t', "&#9;");
        write!(
            xml,
            r#"<p14:section name="{name}" id="{{{}}}"><p14:sldIdLst>"#,
            section.id.to_string().to_ascii_uppercase()
        )
        .unwrap();
        for id in pages.by_ref().take(section.slide_count) {
            write!(xml, r#"<p14:sldId id="{id}"/>"#).unwrap();
        }
        xml.push_str("</p14:sldIdLst></p14:section>");
    }
    xml.push_str("</p14:sectionLst></p:ext></p:extLst>");
}
