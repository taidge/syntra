//! Speaker notes are owned by their slide. Fields and the slide preview
//! belong to the notes page, not to the speaker's text.
use super::{PackageWriter, Write, escape_xml};
use crate::ooxml_import::{self as xml, Node};

pub(super) fn read(notes: &Node) -> String {
    let mut paragraphs = Vec::new();
    for shape in notes.descendants("sp") {
        if shape
            .desc("ph")
            .and_then(|p| p.attr("type"))
            .is_some_and(|kind| kind != "body")
        {
            continue;
        }
        let Some(body) = shape.child("txBody") else {
            continue;
        };
        for p in body.children.iter().filter(|n| n.name == "p") {
            let mut line = String::new();
            for run in &p.children {
                match run.name.as_str() {
                    "br" => line.push('\n'),
                    "r" | "fld" => line.push_str(&xml::text(run, "t")),
                    _ => {}
                }
            }
            paragraphs.push(line);
        }
    }
    paragraphs.join("\n")
}

const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const RELS: &str =
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn content(paragraphs: &str) -> String {
    format!(
        r#"<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide"/><p:cNvSpPr/><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="685800" y="685800"/><a:ext cx="5486400" cy="3657600"/></a:xfrm></p:spPr></p:sp>
<p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="685800" y="4572000"/><a:ext cx="5486400" cy="3886200"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody></p:sp></p:spTree></p:cSld>"#
    )
}

pub(super) fn write_master(zip: &mut PackageWriter) -> Result<(), String> {
    zip.start_file("ppt/notesMasters/notesMaster1.xml")?;
    write!(zip,r#"<p:notesMaster {NS}>{}<p:clrMap accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" bg1="lt1" bg2="lt2" tx1="dk1" tx2="dk2" hlink="hlink" folHlink="folHlink"/></p:notesMaster>"#,content("<a:p/>")).map_err(|e|e.to_string())?;
    zip.start_file("ppt/notesMasters/_rels/notesMaster1.xml.rels")?;
    write!(zip,r#"{RELS}<Relationship Id="theme" Type="{R}/theme" Target="../theme/theme1.xml"/></Relationships>"#).map_err(|e|e.to_string())
}

pub(super) fn write_slide(zip: &mut PackageWriter, index: usize, text: &str) -> Result<(), String> {
    let paragraphs = text
        .split('\n')
        .map(|line| {
            format!(
                "<a:p><a:r><a:t>{}</a:t></a:r></a:p>",
                escape_xml(line.trim_end_matches('\r'))
            )
        })
        .collect::<String>();
    zip.start_file(format!("ppt/notesSlides/notesSlide{index}.xml"))?;
    write!(zip, r#"<p:notes {NS}>{}</p:notes>"#, content(&paragraphs))
        .map_err(|e| e.to_string())?;
    zip.start_file(format!("ppt/notesSlides/_rels/notesSlide{index}.xml.rels"))?;
    write!(zip,r#"{RELS}<Relationship Id="master" Type="{R}/notesMaster" Target="../notesMasters/notesMaster1.xml"/><Relationship Id="slide" Type="{R}/slide" Target="../slides/slide{index}.xml"/></Relationships>"#).map_err(|e|e.to_string())
}
