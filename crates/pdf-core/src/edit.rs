//! Edits always produce a separate candidate. Hosts validate before publishing.
use anyhow::{Result, anyhow, ensure};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Edit {
    Rotate {
        degrees: i64,
    },
    Move {
        to: usize,
    },
    Delete,
    Highlight {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    Text {
        x: f32,
        y: f32,
        size: f32,
        color: [f32; 3],
        text: String,
    },
}
fn inherited(doc: &Document, mut id: ObjectId, key: &[u8]) -> Result<Option<Object>> {
    for _ in 0..128 {
        let d = doc.get_dictionary(id)?;
        if let Ok(value) = d.get(key) {
            return Ok(Some(value.clone()));
        }
        let Ok(parent) = d.get(b"Parent") else {
            return Ok(None);
        };
        id = parent.as_reference()?;
    }
    anyhow::bail!("Invalid page tree")
}

pub fn edit(bytes: &[u8], index: usize, change: Edit, font: &[u8]) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(bytes)?;
    ensure!(
        !doc.is_encrypted() && !doc.was_encrypted(),
        "Encrypted PDF is read-only"
    );
    let mut ids: Vec<_> = doc.page_iter().collect();
    let id = *ids.get(index).ok_or_else(|| anyhow!("Invalid page"))?;
    match change {
        Edit::Rotate { degrees } => {
            ensure!(degrees == 90 || degrees == -90, "Invalid rotation");
            let old = inherited(&doc, id, b"Rotate")?
                .map(|v| doc.dereference(&v)?.1.as_i64())
                .transpose()?
                .unwrap_or(0);
            doc.get_dictionary_mut(id)?
                .set("Rotate", (old.rem_euclid(360) + degrees).rem_euclid(360));
        }
        Edit::Move { .. } | Edit::Delete => {
            ensure!(ids.len() > 1, "Cannot remove the last page");
            ids.remove(index);
            if let Edit::Move { to } = change {
                ensure!(to <= ids.len(), "Invalid destination");
                ids.insert(to, id);
            }
            // Materialize inherited attributes before flattening a nested page tree.
            let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
            for &page in &ids {
                for key in ["MediaBox", "CropBox", "Resources", "Rotate"] {
                    if let Some(v) = inherited(&doc, page, key.as_bytes())? {
                        doc.get_dictionary_mut(page)?.set(key, v);
                    }
                }
                doc.get_dictionary_mut(page)?.set("Parent", root);
            }
            let tree = doc.get_dictionary_mut(root)?;
            tree.set("Count", ids.len() as i64);
            tree.set(
                "Kids",
                Object::Array(ids.into_iter().map(Object::Reference).collect()),
            );
            doc.prune_objects();
        }
        Edit::Highlight {
            x,
            y,
            width,
            height,
        } => {
            ensure!(
                [x, y, width, height].iter().all(|v| v.is_finite()) && width > 0. && height > 0.,
                "Invalid rectangle"
            );
            let gs =
                doc.add_object(dictionary! {"Type"=>"ExtGState","ca"=>0.35f32,"BM"=>"Multiply"});
            let name = resource(&mut doc, id, "ExtGState", gs)?;
            doc.add_page_contents(
                id,
                format!("\nq /{name} gs 1 0.85 0 rg {x} {y} {width} {height} re f Q\n")
                    .into_bytes(),
            )?;
        }
        Edit::Text {
            x,
            y,
            size,
            color: [r, g, b],
            text,
        } => {
            ensure!(
                [x, y, size, r, g, b].iter().all(|v| v.is_finite())
                    && (6.0..=96.).contains(&size)
                    && !text.trim().is_empty()
                    && text.len() <= 65536,
                "Invalid annotation"
            );
            let (font_id, lines) = encode(&mut doc, font, &text)?;
            let name = resource(&mut doc, id, "Font", font_id)?;
            let rotation = inherited(&doc, id, b"Rotate")?
                .map(|v| doc.dereference(&v)?.1.as_i64())
                .transpose()?
                .unwrap_or(0);
            let matrix = match rotation.rem_euclid(360) {
                90 => "0 1 -1 0",
                180 => "-1 0 0 -1",
                270 => "0 -1 1 0",
                _ => "1 0 0 1",
            };
            let mut content = format!(
                "\nq BT /{name} {size} Tf {r} {g} {b} rg {matrix} {x} {y} Tm {} TL\n",
                size * 1.25
            );
            for line in lines {
                content.push_str(&format!("<{line}> Tj T*\n"));
            }
            content.push_str("ET Q\n");
            doc.add_page_contents(id, content.into_bytes())?;
        }
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

fn resource(doc: &mut Document, id: ObjectId, kind: &str, value: ObjectId) -> Result<String> {
    let mut resources = match inherited(doc, id, b"Resources")? {
        Some(r) => doc.dereference(&r)?.1.as_dict()?.clone(),
        None => Dictionary::new(),
    };
    let mut group = match resources.get(kind.as_bytes()) {
        Ok(v) => doc.dereference(v)?.1.as_dict()?.clone(),
        Err(_) => Dictionary::new(),
    };
    let mut name = format!("Syntra{}", value.0);
    while group.has(name.as_bytes()) {
        name.push('X')
    }
    group.set(name.as_bytes(), value);
    resources.set(kind, group);
    doc.get_dictionary_mut(id)?.set("Resources", resources);
    Ok(name)
}

fn encode(doc: &mut Document, bytes: &[u8], text: &str) -> Result<(ObjectId, Vec<String>)> {
    let face = ttf_parser::Face::parse(bytes, 0).map_err(|_| anyhow!("Invalid annotation font"))?;
    let mut codes = BTreeMap::new();
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut encoded = String::new();
        for c in line.chars() {
            let gid = face
                .glyph_index(c)
                .ok_or_else(|| anyhow!("Unsupported annotation character"))?;
            let width = face.glyph_hor_advance(gid).unwrap_or(face.units_per_em()) as i64 * 1000
                / i64::from(face.units_per_em());
            codes.insert(gid.0, (c, width));
            encoded.push_str(&format!("{:04X}", gid.0));
        }
        lines.push(encoded);
    }
    let existing = doc.objects.iter().find_map(|(id, obj)| {
        let stream = obj.as_stream().ok()?;
        (stream.content == bytes).then_some(*id)
    });
    let file = existing.unwrap_or_else(|| {
        doc.add_object(Stream::new(
            dictionary! {"Length1"=>bytes.len() as i64},
            bytes.to_vec(),
        ))
    });
    let desc=doc.add_object(dictionary!{"Type"=>"FontDescriptor","FontName"=>"SyntraCJK","Flags"=>4,"FontBBox"=>vec![(-1100).into(),(-1100).into(),3000.into(),2000.into()],"ItalicAngle"=>0,"Ascent"=>900,"Descent"=>-250,"CapHeight"=>730,"StemV"=>80,"FontFile2"=>file});
    let info = dictionary! {"Registry"=>Object::string_literal("Adobe"),"Ordering"=>Object::string_literal("Identity"),"Supplement"=>0};
    let mut widths = Vec::new();
    let mut mappings = Vec::new();
    for (gid, (ch, w)) in codes {
        widths.push(Object::Integer(gid.into()));
        widths.push(Object::Array(vec![w.into()]));
        let hex: String = ch
            .encode_utf16(&mut [0; 2])
            .iter()
            .map(|v| format!("{v:04X}"))
            .collect();
        mappings.push(format!("<{gid:04X}> <{hex}>"));
    }
    let cid=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"CIDFontType2","BaseFont"=>"SyntraCJK","CIDSystemInfo"=>info,"FontDescriptor"=>desc,"CIDToGIDMap"=>"Identity","W"=>widths});
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Syntra-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in mappings.chunks(100) {
        cmap.push_str(&format!(
            "{} beginbfchar\n{}\nendbfchar\n",
            chunk.len(),
            chunk.join("\n")
        ));
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend end");
    let unicode = doc.add_object(Stream::new(Dictionary::new(), cmap.into_bytes()));
    Ok((doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type0","BaseFont"=>"SyntraCJK","Encoding"=>"Identity-H","DescendantFonts"=>vec![Object::Reference(cid)],"ToUnicode"=>unicode}),lines))
}
