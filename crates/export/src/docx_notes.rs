//! Resolve note parts once and move each body to its inline reference.
//! Separator records are layout metadata, never user notes.
use super::{
    BlockWriter, ImageLinks, ImportContext, Media, NumberingDefinitions, Resources, RevisionNode,
    attr_val, marks_at, paragraph_properties_xml, parse_paragraph, revised_runs_to_xml,
};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::collections::{BTreeMap, HashMap};
use syntra_doc_engine::writer::{Block, DocumentNote, NoteKind, Paragraph, TextRun};

pub(super) type Notes = BTreeMap<NoteKind, BTreeMap<u32, DocumentNote>>;

pub(super) fn name(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Footnote => "footnote",
        NoteKind::Endnote => "endnote",
    }
}

fn id(element: &BytesStart) -> Result<u32, String> {
    attr_val(element, b"id")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Missing or invalid note id".into())
}

pub(super) fn take(
    notes: &mut Notes,
    element: &BytesStart,
    language: Option<&str>,
) -> Result<TextRun, String> {
    let kind = match element.local_name().as_ref() {
        b"footnoteReference" => NoteKind::Footnote,
        _ => NoteKind::Endnote,
    };
    let id = id(element)?;
    let mut note = notes
        .get_mut(&kind)
        .and_then(|part| part.remove(&id))
        .ok_or_else(|| format!("Missing or repeated {} reference {id}", name(kind)))?;
    note.language = language.map(str::to_owned);
    Ok(note.into_run())
}

pub(super) fn paragraph(
    reader: &mut Reader<&[u8]>,
    images: &ImageLinks,
    links: &HashMap<String, String>,
    context: &mut ImportContext,
    blocks: &mut Vec<Block>,
) -> Result<(), String> {
    let parsed = parse_paragraph(reader, images, links, context, false)?;
    context.formats.extend(parsed.format);
    for block in parsed.blocks {
        match block {
            Block::Paragraph(_) => blocks.push(block),
            Block::Heading(h) => blocks.push(Block::Paragraph(Paragraph {
                id: h.id,
                runs: h.runs,
                alignment: Default::default(),
                spacing: Default::default(),
            })),
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn read(
    xml: &str,
    kind: NoteKind,
    notes: &mut Notes,
    context: &mut ImportContext,
    images: &ImageLinks,
    links: &HashMap<String, String>,
) -> Result<(), String> {
    let tag = name(kind).as_bytes();
    let mut reader = Reader::from_str(xml);
    let mut current = None;
    let mut blocks = Vec::new();
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) if e.local_name().as_ref() == tag => {
                if let Some(t) = attr_val(&e, b"type")
                    && t != "normal"
                {
                    reader.read_to_end(e.name()).map_err(|e| e.to_string())?;
                    continue;
                }
                if current.replace(id(&e)?).is_some() {
                    return Err("Nested note definition".into());
                }
            }
            Event::Start(e) if current.is_some() && e.local_name().as_ref() == b"p" => {
                paragraph(&mut reader, images, links, context, &mut blocks)?;
            }
            Event::Start(e) if current.is_some() && e.local_name().as_ref() == b"tbl" => {
                blocks.push(super::parse_table(
                    &mut reader,
                    &NumberingDefinitions::default(),
                    images,
                    links,
                    context,
                )?);
            }
            Event::Empty(e) if current.is_some() && e.local_name().as_ref() == b"p" => {
                blocks.push(Block::Paragraph(super::empty_paragraph(None)));
            }
            Event::End(e) if e.local_name().as_ref() == tag => {
                let id = current.take().ok_or("Unexpected note end")?;
                let mut paragraph_formats = std::mem::take(&mut context.formats);
                paragraph_formats.retain(|f| {
                    *f != syntra_doc_engine::writer::ParagraphFormat {
                        block_id: f.block_id,
                        ..Default::default()
                    }
                });
                let note = DocumentNote {
                    kind,
                    id,
                    language: None,
                    blocks: std::mem::take(&mut blocks),
                    paragraph_formats,
                };
                if notes.entry(kind).or_default().insert(id, note).is_some() {
                    return Err(format!("Duplicate {} id {id}", name(kind)));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}

fn validate(blocks: &[Block]) -> Result<(), String> {
    for block in blocks {
        match block {
            Block::Paragraph(p) if !p.runs.iter().any(|r| r.note.is_some()) => {}
            Block::Table(t) => {
                for cell in t.rows.iter().flat_map(|r| &r.cells) {
                    validate(&cell.blocks)?;
                }
            }
            _ => return Err("Unsupported nested object in note".into()),
        }
    }
    Ok(())
}

/// LibreOffice 26.8 pairs definitions by ascending ID, even when the XML
/// lists them in reference order. Allocate dense IDs per part in body order.
#[derive(Default)]
pub(super) struct Part {
    ids: std::collections::HashMap<u32, usize>,
    body: String,
    pub(super) resources: Resources,
}

impl Part {
    pub(super) fn id(&self, note: &DocumentNote) -> usize {
        self.ids[&note.id]
    }

    pub(super) fn push(&mut self, note: &DocumentNote, media: &mut Media) -> Result<(), String> {
        let tag = name(note.kind);
        let id = self.ids.len() + 1;
        if self.ids.insert(note.id, id).is_some() {
            return Err(format!("Duplicate {tag} id {}", note.id));
        }
        if note.blocks.is_empty() {
            return Err("Empty note definition".into());
        }
        validate(&note.blocks)?;
        super::validate_paragraph_layout(&note.blocks)?;
        self.resources.blocks(&note.blocks, media)?;
        let mut changes = HashMap::new();
        for mark in media
            .note_revisions
            .remove(&(note.kind, note.id))
            .unwrap_or_default()
        {
            if mark.deleted_runs.iter().any(|r| r.note.is_some()) {
                return Err("Nested note in deleted runs".into());
            }
            self.resources.runs(&mark.deleted_runs, media)?;
            RevisionNode::insert(&mut changes, mark, &mark.path[1..]);
        }
        let xml = &mut self.body;
        xml.push_str(&format!(r#"<w:{tag} w:id="{id}">"#));
        let mut writer = BlockWriter {
            links: &self.resources,
            formats: &super::paragraph_index(&note.paragraph_formats)?,
            list_series: &[],
            revision_id: media.revision_id,
            comments: Default::default(),
        };
        let mut blocks = note.blocks.as_slice();
        // Only the leading paragraph carries the reference mark.
        if let Some(Block::Paragraph(p)) = blocks.first() {
            xml.push_str("<w:p><w:pPr>");
            xml.push_str(&paragraph_properties_xml(
                p.alignment,
                p.spacing,
                writer.formats.get(&p.id).copied(),
            ));
            xml.push_str("</w:pPr>");
            xml.push_str(&format!("<w:r><w:{tag}Ref/></w:r>"));
            revised_runs_to_xml(
                &p.runs,
                self.resources.context(None),
                (marks_at(changes.get(&0)), &mut Default::default()),
                &mut writer.revision_id,
                xml,
            );
            xml.push_str("</w:p>");
            blocks = &blocks[1..];
        } else {
            xml.push_str(&format!("<w:p><w:r><w:{tag}Ref/></w:r></w:p>"));
        }
        let skip = note.blocks.len() - blocks.len();
        writer.write_blocks(blocks, |index| changes.get(&(index + skip)), |_, _| {}, xml)?;
        media.revision_id = writer.revision_id;
        xml.push_str(&format!("</w:{tag}>"));
        Ok(())
    }

    pub(super) fn write(
        &self,
        kind: NoteKind,
        out: &mut impl std::io::Write,
    ) -> std::io::Result<()> {
        let tag = name(kind);
        write!(
            out,
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{tag}s xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">{}</w:{tag}s>"#,
            self.body
        )
    }
}
