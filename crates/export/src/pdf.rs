//! Assemble the browser's page artwork without expanding the text area.
use lopdf::{Document, Object, Stream, dictionary};
pub use syntra_print::*;

pub fn print_pdf(
    content: &serde_json::Value,
    kind: &str,
    origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let Printed { bytes, artwork } = render_pdf_layers(content, kind, origins, print)?;
    let Some(art) = artwork else { return Ok(bytes) };
    let (mut body, _) = crate::pdf_import::load_pdf(&bytes)?;
    let (mut layers, _) = crate::pdf_import::load_pdf(&art.bytes)?;
    layers.renumber_objects_with(body.max_id + 1);
    let sheets = layers.page_iter().collect::<Vec<_>>();
    if sheets.len() != art.targets.len() {
        return Err("Writer artwork overflowed the paper".into());
    }
    let pages = body.page_iter().collect::<Vec<_>>();
    body.max_id = layers.max_id;
    body.objects.append(&mut layers.objects);
    for (sheet, (page, behind)) in sheets.into_iter().zip(art.targets) {
        let target = *pages.get(page).ok_or("Missing Writer artwork page")?;
        attach(&mut body, target, sheet, behind)
            .map_err(|e| format!("Could not attach Writer artwork: {e}"))?;
    }
    body.prune_objects();
    let mut out = Vec::new();
    body.save_to(&mut out).map_err(|e| e.to_string())?;
    if out.len() > 64 * 1024 * 1024 {
        return Err("Writer PDF exceeds the rendering budget".into());
    }
    Ok(out)
}

// Only called on the pair of freshly printed browser PDFs. Preserve the
// original page tree, content streams and annotations. A Form XObject keeps
// each sheet's resource names local, even when the two PDFs reuse names.
fn attach(
    doc: &mut Document,
    target: lopdf::ObjectId,
    sheet: lopdf::ObjectId,
    behind: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let page = doc.get_dictionary(sheet)?;
    let bbox = page.get(b"MediaBox")?;
    if bbox != doc.get_dictionary(target)?.get(b"MediaBox")? {
        return Err("Mismatched artwork page size".into());
    }
    let mut form = Stream::new(
        dictionary! {
            "Type"=>"XObject", "Subtype"=>"Form",
            "BBox"=>bbox.clone(), "Resources"=>page.get(b"Resources")?.clone(),
        },
        doc.get_page_content_with_limit(sheet, 8 * 1024 * 1024)?,
    );
    if form.content.iter().all(u8::is_ascii_whitespace) {
        return Err("Empty artwork layer".into());
    }
    form.compress()?;
    let id = doc.add_object(form);
    let name = format!("WriterPaper{}", id.0);
    doc.add_xobject(target, name.as_bytes(), id)?;
    let draw = format!("q /{name} Do Q\n");
    let prefix = if behind {
        format!("{draw}q\n")
    } else {
        "q\n".into()
    };
    let suffix = if behind {
        "\nQ\n".into()
    } else {
        format!("\nQ\n{draw}")
    };
    let mut streams = doc.get_page_contents(target);
    streams.insert(
        0,
        doc.add_object(Stream::new(dictionary! {}, prefix.into_bytes())),
    );
    streams.push(doc.add_object(Stream::new(dictionary! {}, suffix.into_bytes())));
    doc.get_dictionary_mut(target)?.set(
        "Contents",
        streams
            .into_iter()
            .map(Object::Reference)
            .collect::<Vec<_>>(),
    );

    let links = doc
        .get_page_annotations(sheet)?
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    if !links.is_empty() {
        let mut annotations = match doc.get_dictionary(target)?.get(b"Annots") {
            Ok(a) => doc.dereference(a)?.1.as_array()?.clone(),
            Err(_) => Vec::new(),
        };
        for mut link in links {
            if link.get(b"Subtype")?.as_name()? != b"Link" {
                return Err("Unexpected artwork annotation".into());
            }
            link.remove(b"StructParent");
            link.set("P", target);
            annotations.push(Object::Reference(doc.add_object(link)));
        }
        doc.get_dictionary_mut(target)?.set("Annots", annotations);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_layers_isolate_resources_and_preserve_links_in_both_orders() {
        let mut doc = Document::new();
        let mut page = |size: i64, content: &[u8]| {
            let stream = doc.add_object(Stream::new(dictionary! {}, content.to_vec()));
            let link = doc.add_object(dictionary!{
                "Subtype"=>"Link", "StructParent"=>7, "Rect"=>vec![0.into(),0.into(),5.into(),5.into()],
            });
            doc.add_object(dictionary!{
                "Type"=>"Page", "MediaBox"=>vec![0.into(),0.into(),size.into(),300.into()],
                "Contents"=>stream, "Resources"=>dictionary!{}, "Annots"=>vec![Object::Reference(link)]
            })
        };
        let base = page(400, b"BT ET");
        let front = page(400, b"0 0 1 1 re f");
        let back = page(400, b"0 0 2 2 re f");
        let wrong = page(399, b"q Q");
        let empty = page(400, b"");
        assert!(attach(&mut doc, base, wrong, false).is_err());
        assert!(attach(&mut doc, base, empty, true).is_err());
        attach(&mut doc, base, front, false).unwrap();
        attach(&mut doc, base, back, true).unwrap();
        let contents = String::from_utf8(doc.get_page_content(base)).unwrap();
        let (before, after) = contents.split_once("BT ET").unwrap();
        for part in [before, after] {
            assert_eq!(part.matches(" Do ").count(), 1);
        }
        let links = doc.get_page_annotations(base).unwrap();
        assert_eq!(links.len(), 3);
        assert!(links[0].has(b"StructParent"));
        for link in &links[1..] {
            assert!(!link.has(b"StructParent"));
            assert_eq!(link.get(b"P").unwrap().as_reference().unwrap(), base);
        }
    }
}
