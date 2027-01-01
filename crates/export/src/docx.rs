//! DOCX export for Writer documents.
//!
//! Converts a [`WriterDocument`] into a `.docx` byte vector (a ZIP archive
//! containing Open XML files).  The output is compatible with Microsoft Word,
//! LibreOffice, and other word processors that support the OOXML format.

use crate::ooxml_units::{half_points, signed_twips, table_percent, twips};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
#[cfg(test)]
use std::io::{Cursor, Read};
use syntra_doc_engine::writer::table::{Layout as TableLayout, Sizing, Width as TableWidth};

use crate::package::PackageWriter;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use syntra_doc_engine::writer::{
    Alignment, Block, CellVerticalAlignment, CodeBlock, DocumentRevision, Heading, ImageBlock,
    List, ListItem, ListItemLayout, ListLevel, ListPosition, OBJECT, Paragraph, ParagraphDirection,
    ParagraphFormat, ParagraphRevision, Picture, PictureAnchor, PictureAxis, PicturePosition,
    RevisionKind, RevisionPathStep, RowHeight, Spacing, Table, TableCell, TableCellLayout,
    TableRow, TextFlow, TextRun, WriterDocument, revision_text_parts,
};
use uuid::Uuid;
#[cfg(test)]
use zip::ZipArchive;

#[path = "docx_numbering.rs"]
mod numbering;
use numbering::{NumberingDefinitions, NumberingRef, SeriesState, numbering_xml, parse_numbering};

#[path = "docx_borders.rs"]
mod borders;
#[path = "docx_fonts.rs"]
mod fonts;
#[path = "docx_styles.rs"]
mod styles;
#[path = "docx_table_styles.rs"]
mod table_styles;
#[path = "writer_font_metrics.rs"]
mod writer_font_metrics;
use syntra_doc_engine::writer::DocumentFonts;
use syntra_doc_engine::writer::{InlineStyle, NamedStyle, Typeface, Typography, WriterStyles};

const MAX_EMBEDDED_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_TOTAL_IMAGE_BYTES: usize = 50 * 1024 * 1024;
#[path = "docx_comments.rs"]
mod comments;
#[path = "docx_fields.rs"]
mod fields;
#[path = "docx_notes.rs"]
mod notes;
#[path = "docx_sections.rs"]
mod sections;
const HYPERLINK_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

use syntra_doc_engine::writer::{ListCounters, TabStop, safe_hyperlink};

#[derive(Default)]
struct Resources {
    symbols: syntra_doc_engine::writer::FieldSymbols,
    notes: BTreeMap<syntra_doc_engine::writer::NoteKind, notes::Part>,
    styles: styles::Export,
    hyperlinks: BTreeMap<String, String>,
    images: BTreeMap<Uuid, EmbeddedImage>,
}

/// Blobs and drawing IDs belong to the package. Each story has its own
/// relationships, so the same rId can point at different images.
#[derive(Default)]
struct Media<'a> {
    revisions: HashMap<usize, RevisionNode<'a>>,
    note_revisions: HashMap<(syntra_doc_engine::writer::NoteKind, u32), Vec<&'a DocumentRevision>>,
    revision_id: u64,
    files: BTreeMap<(&'static str, Vec<u8>), String>,
    drawings: std::collections::HashSet<Uuid>,
    bytes: usize,
}

impl Resources {
    fn write_relationships(&self, document_relationships: &mut String) {
        // The map is keyed by fresh model UUIDs. Serialize in drawing
        // order so independent imports produce the same relationship part.
        let mut images: Vec<_> = self.images.values().collect();
        images.sort_unstable_by_key(|image| image.drawing_id);
        for image in images {
            document_relationships.push_str(&format!(
                r#"<Relationship Id="{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/{}"/>"#,
                image.relationship_id, image.file_name
            ));
        }
        for (url, id) in &self.hyperlinks {
            document_relationships.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{HYPERLINK_RELATIONSHIP}\" Target=\"{}\" TargetMode=\"External\"/>",
            escape_xml(id), escape_xml(url)
        ));
        }
    }
    fn image(&mut self, image: &ImageBlock, media: &mut Media) -> Result<(), String> {
        let Some((extension, bytes)) = image_data_from_url(&image.url) else {
            if image.url.starts_with("data:") {
                return Err("Invalid or oversized embedded image".into());
            }
            return Ok(());
        };
        if !media.drawings.insert(image.id) {
            return Err("Duplicate picture ID".into());
        }
        let key = (extension, bytes);
        let file_name = if let Some(existing) = media.files.get(&key) {
            existing.clone()
        } else {
            media.bytes += key.1.len();
            if media.bytes > MAX_TOTAL_IMAGE_BYTES {
                return Err("Images exceed the DOCX export budget".into());
            }
            let name = format!("image{}.{}", media.files.len() + 1, extension);
            media.files.insert(key, name.clone());
            name
        };
        self.images.insert(
            image.id,
            EmbeddedImage {
                relationship_id: format!("rId{}", self.images.len() + 10),
                file_name,
                drawing_id: media.drawings.len() as u32,
            },
        );
        Ok(())
    }
    fn link(&self, run: &TextRun) -> Option<&String> {
        run.link.as_ref().and_then(|url| self.hyperlinks.get(url))
    }
    fn runs(&mut self, runs: &[TextRun], media: &mut Media) -> Result<(), String> {
        for run in runs {
            if let Some(field) = &run.field {
                if run.text != OBJECT || run.picture.is_some() || run.note.is_some() {
                    return Err("Invalid inline field run".into());
                }
                fields::inline_xml(field, self.symbols, "")?;
            }
            if let Some(note) = &run.note {
                if run.text != OBJECT || run.picture.is_some() {
                    return Err("Invalid note run".into());
                }
                let part = self.notes.entry(note.kind).or_default();
                part.resources.symbols = self.symbols;
                part.push(note, media)?;
            }
            if let Some(pic) = &run.picture {
                if run.text != OBJECT {
                    return Err("Invalid picture run".into());
                }
                pic.validate()?;
                self.image(&pic.image, media)?;
            }
            if let Some(url) = run.link.as_ref().filter(|url| safe_hyperlink(url)) {
                let index = self.hyperlinks.len() + 1;
                self.hyperlinks
                    .entry(url.clone())
                    .or_insert_with(|| format!("rIdHyperlink{index}"));
            }
        }
        Ok(())
    }
    fn items(&mut self, items: &[ListItem], media: &mut Media) -> Result<(), String> {
        for item in items {
            self.runs(&item.runs, media)?;
            self.items(&item.children, media)?;
        }
        Ok(())
    }
    fn blocks(&mut self, blocks: &[Block], media: &mut Media) -> Result<(), String> {
        for block in blocks {
            match block {
                Block::Paragraph(p) => self.runs(&p.runs, media)?,
                Block::Heading(h) => self.runs(&h.runs, media)?,
                Block::Image(img) => self.image(img, media)?,
                Block::List(list) => self.items(&list.items, media)?,
                Block::Table(table) => {
                    for row in &table.rows {
                        for cell in &row.cells {
                            self.blocks(&cell.blocks, media)?;
                        }
                    }
                }
                Block::Blockquote(q) => self.blocks(&q.blocks, media)?,
                _ => {}
            }
        }
        Ok(())
    }
    fn collect(doc: &WriterDocument) -> Result<(Self, Media<'_>), String> {
        let mut media = Media::default();
        let mut res = Self {
            styles: styles::Export::new(doc)?,
            symbols: doc.professional.field_symbols,
            ..Self::default()
        };
        // Index changes before collecting resources. Each note part must own
        // even links or pictures present only in a pending deletion.
        for mark in &doc.professional.revisions {
            if let Some(RevisionPathStep::Note { kind, id }) = mark.path.first() {
                if mark.paragraph.is_some() {
                    return Err("Unsupported structural note revision".into());
                }
                media
                    .note_revisions
                    .entry((*kind, *id))
                    .or_default()
                    .push(mark);
            } else {
                RevisionNode::insert(&mut media.revisions, mark, &mark.path);
            }
        }
        res.blocks(&doc.body, &mut media)?;
        for mark in &doc.professional.revisions {
            if matches!(mark.path.first(), Some(RevisionPathStep::Note { .. })) {
                continue;
            }
            res.runs(&mark.deleted_runs, &mut media)?;
            if let Some(ParagraphRevision::Deleted(original)) = &mark.paragraph {
                if let Ok(block) = serde_json::from_value::<Block>(original.clone()) {
                    res.blocks(&[block], &mut media)?;
                } else if let Ok(item) = serde_json::from_value::<ListItem>(original.clone()) {
                    res.items(&[item], &mut media)?;
                }
            }
        }
        if !media.note_revisions.is_empty() {
            return Err("Revision references an absent note".into());
        }
        Ok((res, media))
    }
}

struct EmbeddedImage {
    relationship_id: String,
    file_name: String,
    drawing_id: u32,
}

fn image_data_from_url(url: &str) -> Option<(&'static str, Vec<u8>)> {
    let (metadata, encoded) = url.strip_prefix("data:")?.split_once(',')?;
    if !metadata.ends_with(";base64") {
        return None;
    }
    let mime = metadata.strip_suffix(";base64")?.to_ascii_lowercase();
    let extension = match mime.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        _ => return None,
    };
    let bytes = BASE64.decode(encoded).ok()?;
    (!bytes.is_empty() && bytes.len() <= MAX_EMBEDDED_IMAGE_BYTES).then_some((extension, bytes))
}

fn paragraph_index(formats: &[ParagraphFormat]) -> Result<HashMap<Uuid, &ParagraphFormat>, String> {
    let mut index = HashMap::with_capacity(formats.len());
    for format in formats {
        if index.insert(format.block_id, format).is_some() {
            return Err("Duplicate paragraph format".into());
        }
        if format.line_height_pt.is_some_and(|value| value <= 0.0) {
            return Err("DOCX exact line height must be positive".into());
        }
        for value in [
            format.first_line_indent_pt,
            format.first_line_indent_chars,
            format.start_indent_pt,
            format.end_indent_pt,
            format.start_indent_chars,
            format.end_indent_chars,
            format.line_height_pt,
        ]
        .into_iter()
        .flatten()
        {
            if !value.is_finite() || value.abs() > 1_000_000.0 {
                return Err("Unsupported DOCX paragraph format".into());
            }
        }
    }
    Ok(index)
}

/// Convert a [`WriterDocument`] to a `.docx` byte vector (ZIP archive with Open XML).
pub fn writer_to_docx(doc: &WriterDocument) -> Result<Vec<u8>, String> {
    validate_paragraph_layout(&doc.body)?;
    let paragraph_formats = paragraph_index(&doc.professional.paragraph_formats)?;
    let mut zip = PackageWriter::new();
    let (resources, media) = Resources::collect(doc)?;
    let mut content_types = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Default Extension="jpg" ContentType="image/jpeg"/>
  <Default Extension="jpeg" ContentType="image/jpeg"/>
  <Default Extension="gif" ContentType="image/gif"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>
"#,
    );
    if resources.styles.has_theme() {
        content_types.push_str(r#"<Override PartName="/word/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#);
    }
    let comments = &doc.professional.comments;
    if !comments.is_empty() {
        content_types.push_str(r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#);
    }
    let mut plan = sections::Plan::new(doc)?;
    if let Some(table) = doc
        .professional
        .styles
        .as_ref()
        .and_then(|s| fonts::table_part(&s.font_charsets))
    {
        plan.parts.push(table);
    }
    for part in &plan.parts {
        content_types.push_str(&format!(r#"<Override PartName="/word/{}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{}+xml"/>"#,part.name,part.kind));
    }
    for kind in resources.notes.keys() {
        let tag = notes::name(*kind);
        content_types.push_str(&format!(r#"<Override PartName="/word/{tag}s.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{tag}s+xml"/>"#));
    }
    zip.manifest(&content_types, crate::package::Document::Writer(doc))?;

    // word/_rels/document.xml.rels
    zip.start_file("word/_rels/document.xml.rels")?;
    let mut document_relationships = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#,
    );
    for part in &plan.parts {
        document_relationships.push_str(&format!(r#"<Relationship Id="{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{}" Target="{}"/>"#,part.id,part.kind,part.name));
    }
    for kind in resources.notes.keys() {
        let tag = notes::name(*kind);
        document_relationships.push_str(&format!(r#"<Relationship Id="rId{tag}s" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{tag}s" Target="{tag}s.xml"/>"#));
    }
    if resources.styles.has_theme() {
        document_relationships.push_str(r#"<Relationship Id="rTheme" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#);
    }
    resources.write_relationships(&mut document_relationships);
    if !comments.is_empty() {
        document_relationships.push_str(r#"<Relationship Id="rComments" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/>"#);
    }
    document_relationships.push_str("</Relationships>");
    write!(zip, "{document_relationships}").map_err(|e| e.to_string())?;

    if !comments.is_empty() {
        zip.start_file("word/comments.xml")?;
        zip.write_all(comments::xml(comments).as_bytes())
            .map_err(|e| e.to_string())?;
    }
    for part in &plan.parts {
        zip.start_file(format!("word/{}", part.name))?;
        zip.write_all(part.xml.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    for (kind, part) in &resources.notes {
        zip.start_file(format!("word/{}s.xml", notes::name(*kind)))?;
        part.write(*kind, &mut zip).map_err(|e| e.to_string())?;
        if !part.resources.hyperlinks.is_empty() || !part.resources.images.is_empty() {
            zip.start_file(format!("word/_rels/{}s.xml.rels", notes::name(*kind)))?;
            let mut rels = String::from(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
            );
            part.resources.write_relationships(&mut rels);
            rels.push_str("</Relationships>");
            zip.write_all(rels.as_bytes()).map_err(|e| e.to_string())?;
        }
    }
    for ((_, bytes), name) in media.files {
        zip.start_file(format!("word/media/{name}"))?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }

    if resources.styles.has_theme() {
        zip.start_file("word/theme/theme1.xml")?;
        zip.write_all(resources.styles.theme_xml().as_bytes())
            .map_err(|e| e.to_string())?;
    }
    zip.start_file("word/styles.xml")?;
    zip.write_all(styles::xml(doc).as_bytes())
        .map_err(|e| e.to_string())?;

    // OOXML supports levels 0..=8; define all of them so deeply nested lists
    // never reference a missing numbering level.
    zip.start_file("word/numbering.xml")?;
    write!(zip, "{}", numbering_xml(&doc.professional.list_series)).map_err(|e| e.to_string())?;

    // word/document.xml — the actual content
    zip.start_file("word/document.xml")?;
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
<w:body>"#,
    );

    if doc.professional.table_of_contents {
        xml.push_str("<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> TOC \\o &quot;1-3&quot; \\h \\z \\u </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>Update field to generate table of contents</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>");
    }

    // Note and merge-field markers follow their block. Inline text revisions
    // wrap the actual changed runs within the paragraph.
    let revisions = media.revisions;
    let mut writer = BlockWriter {
        links: &resources,
        formats: &paragraph_formats,
        list_series: &doc.professional.list_series,
        revision_id: media.revision_id,
        comments: comments::Ranges::new(comments, &doc.professional.bookmarks)?,
    };
    writer.write_blocks(
        &doc.body,
        |index| revisions.get(&index),
        |index, xml| {
            append_mail_merge_fields(doc, index, xml);
            plan.after(index, xml)
        },
        &mut xml,
    )?;

    writer
        .comments
        .validate(comments, &doc.professional.bookmarks)?;
    if !doc.professional.bibliography.is_empty() {
        xml.push_str("<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>Bibliography</w:t></w:r></w:p>");
        for entry in &doc.professional.bibliography {
            let year = entry
                .year
                .map(|year| format!(" ({year})"))
                .unwrap_or_default();
            xml.push_str(&format!(
                "<w:p><w:r><w:t>{}. {}{}</w:t></w:r></w:p>",
                escape_xml(&entry.author),
                escape_xml(&entry.title),
                year
            ));
        }
    }

    xml.push_str(&plan.last);

    xml.push_str("</w:body></w:document>");
    write!(zip, "{}", xml).map_err(|e| e.to_string())?;

    zip.finish()
}

fn append_mail_merge_fields(doc: &WriterDocument, block_index: usize, xml: &mut String) {
    for field in &doc.professional.mail_merge_fields {
        if field.block_index == block_index {
            xml.push_str(&format!(
                "<w:p><w:fldSimple w:instr=\" MERGEFIELD {} \"><w:r><w:t>{}</w:t></w:r></w:fldSimple></w:p>",
                escape_xml(&field.name),
                escape_xml(field.default_value.as_deref().unwrap_or(&field.name))
            ));
        }
    }
}

#[derive(Default)]
struct RevisionNode<'a> {
    marks: Vec<&'a DocumentRevision>,
    children: HashMap<RevisionPathStep, RevisionNode<'a>>,
}

impl<'a> RevisionNode<'a> {
    fn insert(
        tree: &mut HashMap<usize, Self>,
        mark: &'a DocumentRevision,
        path: &[RevisionPathStep],
    ) {
        let mut node = tree.entry(mark.block_index).or_default();
        for step in path {
            node = node.children.entry(step.clone()).or_default();
        }
        node.marks.push(mark);
    }
}

fn marks_at<'a>(node: Option<&'a RevisionNode<'a>>) -> &'a [&'a DocumentRevision] {
    node.map(|node| node.marks.as_slice()).unwrap_or_default()
}

fn separator_at<'a>(node: Option<&'a RevisionNode<'a>>) -> Option<&'a DocumentRevision> {
    marks_at(node)
        .iter()
        .copied()
        .find(|mark| matches!(mark.paragraph, Some(ParagraphRevision::Separator)))
}

fn paragraph_order<'a>(
    count: usize,
    node_at: impl Fn(usize) -> Option<&'a RevisionNode<'a>>,
) -> Vec<(usize, Option<&'a DocumentRevision>)> {
    let mut entries = Vec::new();
    for index in 0..=count {
        let marks = marks_at(node_at(index));
        for &mark in marks {
            if matches!(mark.paragraph, Some(ParagraphRevision::Deleted(_))) {
                entries.push((index, Some(mark)));
            }
        }
        if index < count {
            let inserted = marks
                .iter()
                .copied()
                .find(|r| matches!(r.paragraph, Some(ParagraphRevision::Inserted)));
            entries.push((index, inserted));
        }
    }
    entries
}

// The separator belongs to the paragraph on its left. For trailing revisions
// use the preceding separator so acceptance/rejection leaves no extra line.
fn with_paragraph_breaks<T>(
    entries: Vec<(T, Option<&DocumentRevision>)>,
) -> impl Iterator<Item = (T, Option<&DocumentRevision>, Option<&DocumentRevision>)> {
    let trailing_start = entries.last().and_then(|(_, m)| *m).map(|last| {
        entries
            .iter()
            .rposition(|(_, m)| m.is_none_or(|m| m.kind != last.kind))
            .map_or(0, |i| i + 1)
    });
    let mut entries = entries.into_iter().enumerate().peekable();
    std::iter::from_fn(move || {
        let (index, (entry, mark)) = entries.next()?;
        let end_mark = entries.peek().and_then(|(_, (_, next))| {
            if trailing_start.is_some_and(|start| index + 1 >= start) {
                *next
            } else {
                mark
            }
        });
        Some((entry, mark, end_mark))
    })
}

struct BlockWriter<'a> {
    links: &'a Resources,
    formats: &'a HashMap<Uuid, &'a ParagraphFormat>,
    list_series: &'a [Vec<ListLevel>],
    revision_id: u64,
    comments: comments::Ranges,
}

impl BlockWriter<'_> {
    fn write_blocks<'a>(
        &mut self,
        blocks: &[Block],
        node_at: impl Fn(usize) -> Option<&'a RevisionNode<'a>>,
        after_block: impl Fn(usize, &mut String),
        xml: &mut String,
    ) -> Result<(), String> {
        let mut foldable = None;
        for (index, mark, end_mark) in
            with_paragraph_breaks(paragraph_order(blocks.len(), &node_at))
        {
            let preceding = foldable.take();
            if let Some(mark) = mark
                && let Some(ParagraphRevision::Deleted(original)) = &mark.paragraph
            {
                if let Ok(block) = serde_json::from_value(original.clone()) {
                    deleted_paragraph_to_xml(
                        &block,
                        mark,
                        end_mark,
                        self.links,
                        &mut self.revision_id,
                        &mut self.comments,
                        xml,
                    );
                }
            } else {
                let block = &blocks[index];
                self.write_block(block, node_at(index), preceding, end_mark, xml)?;
                foldable = match block {
                    Block::ColumnBreak { standalone: false } => Some(COLUMN_PARAGRAPH),
                    Block::PageBreak => Some(PAGE_PARAGRAPH),
                    _ => None,
                };
                after_block(index, xml);
            }
        }
        Ok(())
    }

    fn write_block(
        &mut self,
        block: &Block,
        node: Option<&RevisionNode>,
        preceding: Option<&'static str>,
        end_mark: Option<&DocumentRevision>,
        xml: &mut String,
    ) -> Result<(), String> {
        let boundary = ParagraphBoundary {
            preceding,
            end_mark: separator_at(node).or(end_mark),
        };
        match block {
            Block::Paragraph(p) => paragraph_to_xml(
                p,
                self.links,
                self.formats.get(&p.id).copied(),
                (marks_at(node), self.comments.at(Some(p.id))),
                boundary,
                &mut self.revision_id,
                xml,
            ),
            Block::Heading(h) => heading_to_xml(
                h,
                self.links,
                self.formats.get(&h.id).copied(),
                (marks_at(node), self.comments.at(Some(h.id))),
                boundary,
                &mut self.revision_id,
                xml,
            ),
            Block::List(list) => self.write_list(list, node, xml),
            Block::Table(table) => self.write_table(table, node, xml)?,
            Block::CodeBlock(cb) => code_block_to_xml(cb, xml),
            Block::Blockquote(bq) => self.write_blocks(
                &bq.blocks,
                |block| node?.children.get(&RevisionPathStep::Blockquote { block }),
                |_, _| {},
                xml,
            )?,
            Block::HorizontalRule => {
                xml.push_str("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:color=\"auto\"/></w:pBdr></w:pPr></w:p>");
            }
            Block::ColumnBreak { .. } => xml.push_str(COLUMN_PARAGRAPH),
            Block::PageBreak => xml.push_str(PAGE_PARAGRAPH),
            Block::Image(img) => image_to_xml(img, self.links.images.get(&img.id), xml),
        }
        Ok(())
    }
}

fn keep_next_xml(format: Option<&ParagraphFormat>) -> &'static str {
    match format.and_then(|f| f.keep_next) {
        Some(true) => "<w:keepNext/>",
        Some(false) => r#"<w:keepNext w:val="0"/>"#,
        None => "",
    }
}

fn bidi_xml(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "<w:bidi/>",
        Some(false) => r#"<w:bidi w:val="0"/>"#,
        None => "",
    }
}

fn tabs_xml(tabs: &[TabStop]) -> String {
    if tabs.is_empty() {
        return String::new();
    }
    let mut xml = String::from("<w:tabs>");
    for stop in tabs {
        let pos = stop.position;
        xml.push_str(&format!(
            r#"<w:tab w:val="{}" w:pos="{pos}""#,
            escape_xml(&stop.kind)
        ));
        if let Some(leader) = &stop.leader {
            xml.push_str(&format!(r#" w:leader="{}""#, escape_xml(leader)));
        }
        xml.push_str("/>");
    }
    xml.push_str("</w:tabs>");
    xml
}

fn paragraph_properties_xml(
    alignment: Alignment,
    spacing: Spacing,
    format: Option<&ParagraphFormat>,
) -> String {
    let spacing = format.and_then(|format| format.spacing).unwrap_or(spacing);
    let alignment = match format
        .and_then(|format| format.alignment)
        .unwrap_or(alignment)
    {
        Alignment::Left => "left",
        Alignment::Center => "center",
        Alignment::Right => "right",
        Alignment::Justify => "both",
    };
    // Transitional left/right and leftChars/rightChars are logical aliases
    // for Strict start/end and startChars/endChars, even in a bidi paragraph.
    let mut ind = String::new();
    let start_chars = format.and_then(|f| f.start_indent_chars);
    let start_pt = format.and_then(|f| f.start_indent_pt);
    for (attr, value, scale) in [
        ("left", start_pt, 20.),
        ("right", format.and_then(|f| f.end_indent_pt), 20.),
        ("leftChars", start_chars, 100.),
        ("rightChars", format.and_then(|f| f.end_indent_chars), 100.),
    ] {
        if let Some(value) = value {
            ind.push_str(&format!(
                r#" w:{attr}="{}""#,
                (value * scale).round() as i32
            ));
        }
    }
    if let Some(value) = format.and_then(|f| f.first_line_indent_pt) {
        ind.push_str(&format!(
            " w:{}=\"{}\"",
            if value < 0.0 { "hanging" } else { "firstLine" },
            (value.abs() * 20.0).round() as u32
        ));
    }
    if let Some(value) = format.and_then(|f| f.first_line_indent_chars) {
        ind.push_str(&format!(
            " w:{}=\"{}\"",
            if value < 0.0 {
                "hangingChars"
            } else {
                "firstLineChars"
            },
            (value.abs() * 100.0).round() as u32
        ));
    }
    let snap = if format.is_some_and(|f| f.snap_to_grid == Some(false)) {
        r#"<w:snapToGrid w:val="0"/>"#
    } else {
        ""
    };
    let (line, rule) = match format
        .filter(|f| f.snap_to_grid != Some(true))
        .and_then(|f| f.line_height_pt)
    {
        Some(value) => {
            let rule = if format.is_some_and(|f| f.line_height_at_least) {
                "atLeast"
            } else {
                "exact"
            };
            ((value * 20.0).round() as u32, rule)
        }
        None => ((spacing.line_height * 240.0).round() as u32, "auto"),
    };
    let bidi = bidi_xml(
        format
            .and_then(|f| f.direction)
            .filter(|d| !d.inherited)
            .map(|d| d.rtl),
    );
    if !ind.is_empty() {
        ind = format!("<w:ind{ind}/>");
    }
    let contextual = match format.and_then(|f| f.contextual_spacing) {
        Some(true) => "<w:contextualSpacing/>",
        Some(false) => r#"<w:contextualSpacing w:val="0"/>"#,
        None => "",
    };
    let tabs = format.map(|f| tabs_xml(&f.tabs)).unwrap_or_default();
    format!(
        "{tabs}{bidi}{snap}<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"{line}\" w:lineRule=\"{rule}\"/>{ind}{contextual}<w:jc w:val=\"{alignment}\"/>",
        (spacing.before * 20.0).round() as u32,
        (spacing.after * 20.0).round() as u32
    )
}

fn revision_tag(mark: &DocumentRevision, revision_id: &mut u64, empty: bool) -> String {
    let tag = if mark.kind == RevisionKind::Insert {
        "ins"
    } else {
        "del"
    };
    let end = if empty { "/>" } else { ">" };
    *revision_id += 1;
    let mut tag = format!(
        "<w:{tag} w:id=\"{revision_id}\" w:author=\"{}\"",
        escape_xml(&mark.author)
    );
    if let Some(timestamp) = mark.timestamp {
        tag.push_str(&format!(" w:date=\"{}\"", timestamp.to_rfc3339()));
    }
    tag.push_str(end);
    tag
}

fn paragraph_revision_mark(
    mark: Option<&DocumentRevision>,
    revision_id: &mut u64,
    xml: &mut String,
) {
    if let Some(mark) = mark {
        xml.push_str("<w:rPr>");
        xml.push_str(&revision_tag(mark, revision_id, true));
        xml.push_str("</w:rPr>");
    }
}

fn deleted_paragraph_to_xml(
    block: &Block,
    mark: &DocumentRevision,
    end_mark: Option<&DocumentRevision>,
    links: &Resources,
    revision_id: &mut u64,
    ranges: &mut comments::Ranges,
    xml: &mut String,
) {
    let (id, runs) = match block {
        Block::Paragraph(p) => (p.id, &p.runs),
        Block::Heading(h) => (h.id, &h.runs),
        _ => return,
    };
    let markers = ranges.at(Some(id));

    xml.push_str("<w:p><w:pPr>");
    paragraph_revision_mark(end_mark, revision_id, xml);
    xml.push_str("</w:pPr>");
    markers.emit(xml);
    write_marked_runs(
        mark,
        runs.iter().map(|r| (r, r.text.as_str())),
        links.context(None),
        revision_id,
        markers,
        xml,
    );
    markers.emit(xml);
    xml.push_str("</w:p>");
}

const COLUMN_PARAGRAPH: &str = r#"<w:p><w:r><w:br w:type="column"/></w:r></w:p>"#;
const PAGE_PARAGRAPH: &str = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;

struct ParagraphBoundary<'a> {
    preceding: Option<&'static str>,
    end_mark: Option<&'a DocumentRevision>,
}

impl ParagraphBoundary<'_> {
    // Only fold adjacent inline breaks. Intervening section or revision
    // markup must remain between the break and the next paragraph.
    fn open(&self, xml: &mut String, runs: &[TextRun]) -> &'static str {
        let prefix = if !runs.is_empty()
            && let Some(p) = self.preceding
            && xml.ends_with(p)
        {
            xml.truncate(xml.len() - p.len());
            &p["<w:p>".len()..p.len() - "</w:p>".len()]
        } else {
            ""
        };
        xml.push_str("<w:p><w:pPr>");
        prefix
    }
}

fn paragraph_to_xml(
    p: &Paragraph,
    links: &Resources,
    format: Option<&ParagraphFormat>,
    annotations: (&[&DocumentRevision], &mut comments::Markers),
    boundary: ParagraphBoundary<'_>,
    revision_id: &mut u64,
    xml: &mut String,
) {
    let prefix = boundary.open(xml, &p.runs);
    let style = links.styles.paragraph(format);
    if let Some(id) = style {
        xml.push_str(&format!(r#"<w:pStyle w:val="{}"/>"#, escape_xml(id)));
    }
    xml.push_str(keep_next_xml(format));
    xml.push_str(&paragraph_properties_xml(p.alignment, p.spacing, format));
    paragraph_revision_mark(boundary.end_mark, revision_id, xml);
    xml.push_str("</w:pPr>");
    xml.push_str(prefix);
    revised_runs_to_xml(&p.runs, links.context(style), annotations, revision_id, xml);
    xml.push_str("</w:p>");
}

fn validate_paragraph_layout(blocks: &[Block]) -> Result<(), String> {
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                for (value, scale) in [
                    (p.spacing.before, 20.0),
                    (p.spacing.after, 20.0),
                    (p.spacing.line_height, 240.0),
                ] {
                    if !value.is_finite()
                        || value < 0.0
                        || f64::from(value) * scale > f64::from(u32::MAX)
                    {
                        return Err("Unsupported DOCX paragraph spacing".into());
                    }
                }
                if (f64::from(p.spacing.line_height) * 240.0).round() < 1.0 {
                    return Err("DOCX line-height multiplier must be positive".into());
                }
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        validate_paragraph_layout(&cell.blocks)?;
                    }
                }
            }
            Block::Blockquote(quote) => validate_paragraph_layout(&quote.blocks)?,
            _ => {}
        }
    }
    Ok(())
}

fn heading_to_xml(
    h: &Heading,
    links: &Resources,
    format: Option<&ParagraphFormat>,
    annotations: (&[&DocumentRevision], &mut comments::Markers),
    boundary: ParagraphBoundary<'_>,
    revision_id: &mut u64,
    xml: &mut String,
) {
    let style = links.styles.paragraph(format).unwrap_or(match h.level {
        1 => "Heading1",
        2 => "Heading2",
        3 => "Heading3",
        4 => "Heading4",
        5 => "Heading5",
        _ => "Heading6",
    });
    let prefix = boundary.open(xml, &h.runs);
    xml.push_str(&format!("<w:pStyle w:val=\"{}\"/>", escape_xml(style)));
    xml.push_str(keep_next_xml(format));
    if format.is_some() {
        xml.push_str(&paragraph_properties_xml(
            Alignment::Left,
            Spacing::default(),
            format,
        ));
    }
    paragraph_revision_mark(boundary.end_mark, revision_id, xml);
    xml.push_str("</w:pPr>");
    xml.push_str(prefix);
    revised_runs_to_xml(
        &h.runs,
        links.context(Some(style)),
        annotations,
        revision_id,
        xml,
    );
    xml.push_str("</w:p>");
}

struct ListParagraph<'a> {
    level: u32,
    item: std::borrow::Cow<'a, ListItem>,
    node: Option<&'a RevisionNode<'a>>,
}

fn deleted_list_paragraphs<'a>(
    mut item: ListItem,
    mark: &'a DocumentRevision,
    level: u32,
    out: &mut Vec<(ListParagraph<'a>, Option<&'a DocumentRevision>)>,
) {
    let children = std::mem::take(&mut item.children);
    out.push((
        ListParagraph {
            level,
            item: std::borrow::Cow::Owned(item),
            node: None,
        },
        Some(mark),
    ));
    for child in children {
        deleted_list_paragraphs(child, mark, level + 1, out);
    }
}

fn list_paragraphs<'a>(
    items: &'a [ListItem],
    node: Option<&'a RevisionNode<'a>>,
    level: u32,
    out: &mut Vec<(ListParagraph<'a>, Option<&'a DocumentRevision>)>,
) {
    let child = |index| node?.children.get(&RevisionPathStep::ListItem { index });
    for (index, mark) in paragraph_order(items.len(), child) {
        if let Some(mark) = mark
            && let Some(ParagraphRevision::Deleted(original)) = &mark.paragraph
        {
            if let Ok(item) = serde_json::from_value(original.clone()) {
                deleted_list_paragraphs(item, mark, level, out);
            }
        } else {
            let item = &items[index];
            let node = child(index);
            out.push((
                ListParagraph {
                    level,
                    item: std::borrow::Cow::Borrowed(item),
                    node,
                },
                mark,
            ));
            list_paragraphs(&item.children, node, level + 1, out);
        }
    }
}

impl BlockWriter<'_> {
    fn write_list(&mut self, list: &List, node: Option<&RevisionNode>, xml: &mut String) {
        let mut paragraphs = Vec::new();
        list_paragraphs(&list.items, node, 0, &mut paragraphs);
        let num_id = if list.ordered { 2 } else { 1 };
        for (paragraph, mark, end_mark) in with_paragraph_breaks(paragraphs) {
            self.list_item_paragraph(&paragraph, num_id, mark, end_mark, xml);
        }
    }

    fn list_item_paragraph(
        &mut self,
        paragraph: &ListParagraph,
        num_id: u32,
        mark: Option<&DocumentRevision>,
        end_mark: Option<&DocumentRevision>,
        xml: &mut String,
    ) {
        let end_mark = separator_at(paragraph.node).or(end_mark);
        let item = &paragraph.item;
        let (num_id, ilvl) = item
            .layout
            .as_ref()
            .and_then(|layout| layout.numbering)
            .filter(|pos| {
                self.list_series
                    .get(pos.series)
                    .is_some_and(|levels| levels.iter().any(|l| l.level == pos.level))
            })
            .map(|pos| (numbering::series_id(pos.series), pos.level))
            .unwrap_or((num_id, paragraph.level.min(8)));
        let style = self
            .links
            .styles
            .paragraph(item.layout.as_ref().map(|l| &l.format))
            .unwrap_or("ListParagraph");
        xml.push_str(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{}"/>"#,
            escape_xml(style)
        ));
        xml.push_str(keep_next_xml(
            item.layout.as_ref().map(|layout| &layout.format),
        ));
        xml.push_str(&format!(
            "<w:numPr><w:ilvl w:val=\"{ilvl}\"/><w:numId w:val=\"{num_id}\"/></w:numPr>"
        ));
        if let Some(layout) = &item.layout {
            xml.push_str(&paragraph_properties_xml(
                Alignment::Left,
                layout.spacing,
                Some(&layout.format),
            ));
        }
        // Numbering inherits the paragraph mark's run properties. Keeping these
        // separate from the first text run preserves Latin marker metrics in a
        // paragraph whose first visible character uses an East Asian font.
        let label = item.layout.as_ref().filter(|layout| {
            layout.label_font_family.is_some()
                || layout.label_font_size.is_some()
                || layout.label_bold.is_some()
                || layout.label_italic.is_some()
                || layout.label_language.is_some()
        });
        if label.is_some() || end_mark.is_some() {
            xml.push_str("<w:rPr>");
            // CT_ParaRPr places the paragraph revision before the run properties.
            if let Some(mark) = end_mark {
                xml.push_str(&revision_tag(mark, &mut self.revision_id, true));
            }
            if let Some(layout) = label {
                if let Some(font) = &layout.label_font_family {
                    xml.push_str(&format!(
                        "<w:rFonts w:ascii=\"{}\" w:hAnsi=\"{}\"/>",
                        escape_xml(font),
                        escape_xml(font)
                    ));
                }
                styles::flag(xml, "b", layout.label_bold);
                styles::flag(xml, "i", layout.label_italic);
                if let Some(size) = layout
                    .label_font_size
                    .filter(|size| size.is_finite() && *size > 0.)
                {
                    xml.push_str(&format!(
                        "<w:sz w:val=\"{}\"/>",
                        (size.clamp(1., 1000.) * 2.).round() as u32
                    ));
                }
                if let Some(lang) = &layout.label_language {
                    xml.push_str(&format!(r#"<w:lang w:val="{}"/>"#, escape_xml(lang)));
                }
            }
            xml.push_str("</w:rPr>");
        }
        xml.push_str("</w:pPr>");
        let markers = self
            .comments
            .at(item.layout.as_ref().map(|l| l.format.block_id));
        if let Some(mark) = mark.filter(|mark| mark.kind == RevisionKind::Delete) {
            markers.emit(xml);
            write_marked_runs(
                mark,
                item.runs.iter().map(|r| (r, r.text.as_str())),
                self.links.context(Some(style)),
                &mut self.revision_id,
                markers,
                xml,
            );
            markers.emit(xml);
        } else {
            revised_runs_to_xml(
                &item.runs,
                self.links.context(Some(style)),
                (marks_at(paragraph.node), markers),
                &mut self.revision_id,
                xml,
            );
        }
        xml.push_str("</w:p>");
    }

    fn write_table(
        &mut self,
        table: &Table,
        node: Option<&RevisionNode>,
        xml: &mut String,
    ) -> Result<(), String> {
        use std::fmt::Write;
        use syntra_doc_engine::writer::table::Slot;
        let grid = table.grid()?;
        // CT_Tbl requires tblPr even when no edge is specified.
        xml.push_str("<w:tbl><w:tblPr>");
        if let Some(width) = table.sizing.width {
            let (kind, value) = match width {
                TableWidth::Auto => ("auto", 0),
                TableWidth::Nil => ("nil", 0),
                TableWidth::Twips(n) => ("dxa", n),
                TableWidth::Percent50(n) => ("pct", n),
            };
            write!(xml, r#"<w:tblW w:type="{kind}" w:w="{value}"/>"#).unwrap();
        }
        borders::write(xml, &table.borders, false)?;
        if let Some(layout) = table.sizing.layout {
            let kind = match layout {
                TableLayout::Fixed => "fixed",
                TableLayout::Autofit => "autofit",
            };
            write!(xml, r#"<w:tblLayout w:type="{kind}"/>"#).unwrap();
        }
        // A vertical merge spans physical cells. Some readers use each
        // continuation's margins when laying out nested tables on a new page.
        let mut margins = table
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .map(|cell| cell.layout.as_ref().map(|layout| layout.padding));
        let shared = margins
            .next()
            .flatten()
            .filter(|padding| margins.all(|other| other.as_ref() == Some(padding)));
        if let Some(padding) = shared {
            write_margins(xml, "tblCellMar", padding);
        }
        xml.push_str("</w:tblPr><w:tblGrid>");
        for width in export_grid(&table.column_widths, grid.columns, table.sizing) {
            if width == 0 {
                xml.push_str("<w:gridCol/>");
            } else {
                write!(xml, r#"<w:gridCol w:w="{width}"/>"#).unwrap();
            }
        }
        xml.push_str("</w:tblGrid>");
        for (row_index, (row, slots)) in table.rows.iter().zip(grid.rows).enumerate() {
            xml.push_str("<w:tr>");
            if row.grid_before != 0
                || row.grid_after != 0
                || row.keep_together
                || row.repeat_header
                || row.height.is_some()
            {
                xml.push_str("<w:trPr>");
                for (field, n) in [
                    ("gridBefore", row.grid_before),
                    ("gridAfter", row.grid_after),
                ] {
                    if n != 0 {
                        write!(xml, r#"<w:{field} w:val="{n}"/>"#).unwrap();
                    }
                }
                if row.keep_together {
                    xml.push_str("<w:cantSplit/>");
                }
                if let Some(height) = row.height {
                    let rule = if height.exact { "exact" } else { "atLeast" };
                    write!(
                        xml,
                        r#"<w:trHeight w:val="{}" w:hRule="{rule}"/>"#,
                        height.twips
                    )
                    .unwrap();
                }
                if row.repeat_header {
                    xml.push_str("<w:tblHeader/>");
                }
                xml.push_str("</w:trPr>");
            }
            for slot in slots {
                let cell = match slot {
                    Slot::Owner(index) => &row.cells[index],
                    Slot::Continuation(owner, _) => owner,
                };
                xml.push_str("<w:tc><w:tcPr>");
                if cell.col_span > 1 {
                    write!(xml, r#"<w:gridSpan w:val="{}"/>"#, cell.col_span).unwrap();
                }
                let layout = cell.layout.as_ref();
                let borders = match slot {
                    Slot::Continuation(_, remaining) => {
                        xml.push_str("<w:vMerge/>");
                        layout
                            .and_then(|l| l.continuation_borders.get(&(cell.row_span - remaining)))
                    }
                    Slot::Owner(_) => {
                        if cell.row_span > 1 {
                            xml.push_str(r#"<w:vMerge w:val="restart"/>"#);
                        }
                        layout.map(|l| &l.borders)
                    }
                };
                if let Some(edges) = borders {
                    borders::write(xml, edges, true)?;
                }
                // A page may begin on a continuation. Readers paint that
                // physical cell without consulting the owner on the prior page.
                if let Some(fill) = word_color(cell.background_color.as_deref()) {
                    write!(xml, r#"<w:shd w:val="clear" w:fill="{fill}"/>"#).unwrap();
                }
                if shared.is_none()
                    && let Some(layout) = layout
                {
                    write_margins(xml, "tcMar", layout.padding);
                }
                let Slot::Owner(cell_index) = slot else {
                    xml.push_str("</w:tcPr><w:p/></w:tc>");
                    continue;
                };
                if let Some(layout) = layout {
                    let align = match layout.vertical_alignment {
                        CellVerticalAlignment::Top => "top",
                        CellVerticalAlignment::Center => "center",
                        CellVerticalAlignment::Bottom => "bottom",
                    };
                    write_text_flow(xml, layout.text_flow);
                    write!(xml, r#"<w:vAlign w:val="{align}"/>"#).unwrap();
                }
                xml.push_str("</w:tcPr>");
                let start = xml.len();
                self.write_blocks(
                    &cell.blocks,
                    |block| {
                        node?.children.get(&RevisionPathStep::TableCell {
                            row: row_index,
                            cell: cell_index,
                            block,
                        })
                    },
                    |_, _| {},
                    xml,
                )?;
                if xml.len() == start || xml.ends_with("</w:tbl>") {
                    // Every cell must end in a paragraph, even after a nested table.
                    xml.push_str("<w:p/>");
                }
                xml.push_str("</w:tc>");
            }
            xml.push_str("</w:tr>");
        }
        xml.push_str("</w:tbl>");
        Ok(())
    }
}

fn code_block_to_xml(cb: &CodeBlock, xml: &mut String) {
    xml.push_str("<w:p><w:pPr><w:shd w:val=\"clear\" w:fill=\"F0F0F0\"/></w:pPr>");
    xml.push_str(&format!(
        "<w:r><w:rPr><w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
        escape_xml(&cb.code)
    ));
    xml.push_str("</w:p>");
}

fn image_to_xml(img: &ImageBlock, embedded: Option<&EmbeddedImage>, xml: &mut String) {
    let alignment = match img.alignment {
        Alignment::Center => "center",
        Alignment::Right => "right",
        _ => "left",
    };
    xml.push_str(&format!(
        r#"<w:p><w:pPr><w:jc w:val="{alignment}"/></w:pPr>"#
    ));
    picture_xml(img, embedded, [0; 4], None, None, xml);
    xml.push_str("</w:p>");
}

fn picture_xml(
    img: &ImageBlock,
    embedded: Option<&EmbeddedImage>,
    crop: [i32; 4],
    anchor: Option<&PictureAnchor>,
    link: Option<&String>,
    xml: &mut String,
) {
    let Some(embedded) = embedded else {
        let label = if img.alt_text.is_empty() {
            &img.url
        } else {
            &img.alt_text
        };
        xml.push_str(&format!(
            "<w:r><w:t>[Image: {}]</w:t></w:r>",
            escape_xml(label)
        ));
        return;
    };
    let emu = |v: f32| (v.clamp(1. / 9525., 20000.) * 9525.).round() as i64;
    let (width_emu, height_emu) = (
        emu(img.width.unwrap_or(320.)),
        emu(img.height.unwrap_or(240.)),
    );
    let tag = if anchor.is_some() { "anchor" } else { "inline" };
    xml.push_str("<w:r><w:drawing>");
    if let Some(a) = anchor {
        let [l, t, r, b] = a.distances;
        let [sx, sy] = a.simple.unwrap_or_default();
        let simple = a.simple.is_some() as u8;
        xml.push_str(&format!(r#"<wp:anchor distL="{l}" distT="{t}" distR="{r}" distB="{b}" simplePos="{simple}" relativeHeight="{}" behindDoc="{}" locked="0" layoutInCell="{}" allowOverlap="{}"><wp:simplePos x="{sx}" y="{sy}"/>"#,a.layer,a.behind as u8,a.layout_in_cell as u8,a.allow_overlap as u8));
        for (axis, p) in [("H", &a.horizontal), ("V", &a.vertical)] {
            let position = match &p.position {
                PicturePosition::Align(v) => format!("<wp:align>{v}</wp:align>"),
                PicturePosition::Offset(v) => format!("<wp:posOffset>{v}</wp:posOffset>"),
            };
            xml.push_str(&format!(
                r#"<wp:position{axis} relativeFrom="{}">{position}</wp:position{axis}>"#,
                p.origin
            ));
        }
    } else {
        xml.push_str("<wp:inline>");
    }
    xml.push_str(&format!(
        r#"<wp:extent cx="{width_emu}" cy="{height_emu}"/>"#
    ));
    if let Some(a) = anchor {
        if !a.contour.is_empty() {
            xml.push_str(&format!(
                r#"<wp:{} wrapText="{}"><wp:wrapPolygon edited="{}">"#,
                a.wrap, a.wrap_side, a.contour_edited as u8
            ));
            for (index, [x, y]) in a.contour.iter().enumerate() {
                let tag = if index == 0 { "start" } else { "lineTo" };
                xml.push_str(&format!(r#"<wp:{tag} x="{x}" y="{y}"/>"#));
            }
            xml.push_str(&format!("</wp:wrapPolygon></wp:{}>", a.wrap));
        } else if a.wrap == "wrapSquare" {
            xml.push_str(&format!(r#"<wp:wrapSquare wrapText="{}"/>"#, a.wrap_side));
        } else {
            xml.push_str(&format!("<wp:{}/>", a.wrap));
        }
    }
    let name = &embedded.file_name;
    let rid = &embedded.relationship_id;
    let alt = escape_xml(&img.alt_text);
    let click = link
        .map(|id| format!(r#"<a:hlinkClick r:id="{id}"/>"#))
        .unwrap_or_default();
    let [l, t, r, b] = crop;
    let src = if crop == [0; 4] {
        String::new()
    } else {
        format!(r#"<a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/>"#)
    };
    xml.push_str(&format!(r#"<wp:docPr id="{}" name="{name}" descr="{alt}">{click}</wp:docPr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="{name}" descr="{alt}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/>{src}<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{width_emu}" cy="{height_emu}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:{tag}></w:drawing></w:r>"#,embedded.drawing_id));
}

#[derive(Clone, Copy)]
struct RunContext<'a> {
    links: &'a Resources,
    paragraph: Option<&'a str>,
}
impl std::ops::Deref for RunContext<'_> {
    type Target = Resources;
    fn deref(&self) -> &Resources {
        self.links
    }
}
impl Resources {
    fn context<'a>(&'a self, paragraph: Option<&'a str>) -> RunContext<'a> {
        RunContext {
            links: self,
            paragraph,
        }
    }
}

fn revised_runs_to_xml(
    runs: &[TextRun],
    links: RunContext<'_>,
    (revisions, markers): (&[&DocumentRevision], &mut comments::Markers),
    revision_id: &mut u64,
    xml: &mut String,
) {
    if revisions.is_empty() {
        for run in runs {
            markers.write(&run.text, xml, |s, x| write_run_text(run, s, "t", links, x));
        }
        markers.emit(xml);
        return;
    }
    let text = runs.iter().map(|run| run.text.as_str()).collect::<String>();
    let mut run_index = 0;
    let mut byte = 0;
    for (part, mark) in revision_text_parts(&text, revisions) {
        markers.emit(xml);
        if let Some(deletion) = mark.filter(|mark| mark.kind == RevisionKind::Delete) {
            if !deletion.deleted_runs.is_empty()
                && deletion
                    .deleted_runs
                    .iter()
                    .flat_map(|run| run.text.chars())
                    .eq(part.chars())
            {
                write_marked_runs(
                    deletion,
                    deletion.deleted_runs.iter().map(|r| (r, r.text.as_str())),
                    links,
                    revision_id,
                    markers,
                    xml,
                );
            } else {
                write_marked_runs(
                    deletion,
                    [(&TextRun::default(), part)],
                    links,
                    revision_id,
                    markers,
                    xml,
                );
            }
            continue;
        }
        let mut remaining = part.len();
        let pieces = std::iter::from_fn(|| {
            while remaining > 0 {
                let run = &runs[run_index];
                let start = byte;
                let take = remaining.min(run.text.len() - start);
                byte += take;
                remaining -= take;
                if byte == run.text.len() {
                    run_index += 1;
                    byte = 0;
                }
                if take > 0 {
                    return Some((run, &run.text[start..start + take]));
                }
            }
            None
        });
        if let Some(mark) = mark {
            write_marked_runs(mark, pieces, links, revision_id, markers, xml);
        } else {
            for (run, text) in pieces {
                markers.write(text, xml, |s, x| write_run_text(run, s, "t", links, x));
            }
        }
    }
    markers.emit(xml);
}

// A hyperlink can contain a tracked change, but the OOXML change element can
// contain only run-level content. Split wrappers at hyperlink boundaries.
fn write_marked_runs<'a>(
    mark: &DocumentRevision,
    runs: impl IntoIterator<Item = (&'a TextRun, &'a str)>,
    links: RunContext<'_>,
    revision_id: &mut u64,
    markers: &mut comments::Markers,
    xml: &mut String,
) {
    let (end_tag, text_tag) = match mark.kind {
        RevisionKind::Insert => ("</w:ins>", "t"),
        RevisionKind::Delete => ("</w:del>", "delText"),
    };
    let mut runs = runs.into_iter().peekable();
    let link_for = |run: &TextRun| {
        if run.picture.is_some() {
            None
        } else {
            links.link(run)
        }
    };
    while let Some((run, text)) = runs.next() {
        let link = link_for(run);
        if let Some(id) = link {
            xml.push_str(&format!("<w:hyperlink r:id=\"{}\">", escape_xml(id)));
        }
        xml.push_str(&revision_tag(mark, revision_id, false));
        markers.write(text, xml, |s, x| {
            write_run_content(run, s, text_tag, links, x)
        });
        while let Some((run, text)) = runs.next_if(|(run, _)| link_for(run) == link) {
            markers.write(text, xml, |s, x| {
                write_run_content(run, s, text_tag, links, x)
            });
        }
        xml.push_str(end_tag);
        if link.is_some() {
            xml.push_str("</w:hyperlink>");
        }
    }
}

fn write_run_text(
    run: &TextRun,
    text: &str,
    text_tag: &str,
    links: RunContext<'_>,
    xml: &mut String,
) {
    let hyperlink = if run.picture.is_some() {
        None
    } else {
        links.link(run)
    };
    if let Some(id) = hyperlink {
        xml.push_str(&format!("<w:hyperlink r:id=\"{}\">", escape_xml(id)));
    }
    write_run_content(run, text, text_tag, links, xml);
    if hyperlink.is_some() {
        xml.push_str("</w:hyperlink>");
    }
}

fn write_run_content(
    run: &TextRun,
    text: &str,
    text_tag: &str,
    links: RunContext<'_>,
    xml: &mut String,
) {
    if let Some(p) = &run.picture {
        if text == OBJECT {
            picture_xml(
                &p.image,
                links.images.get(&p.image.id),
                p.crop,
                p.anchor.as_ref(),
                links.link(run),
                xml,
            );
        }
        return;
    }
    if let Some(note) = &run.note {
        if text == OBJECT {
            xml.push_str(r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/>"#);
            if let Some(lang) = &note.language {
                xml.push_str(&format!(r#"<w:lang w:val="{}"/>"#, escape_xml(lang)));
            }
            xml.push_str(&format!(
                r#"</w:rPr><w:{}Reference w:id="{}"/></w:r>"#,
                notes::name(note.kind),
                links.notes[&note.kind].id(note)
            ));
        }
        return;
    }
    if let Some(field) = &run.field {
        if text == OBJECT {
            let mut result = String::new();
            write_text_run(
                run,
                "",
                text_tag,
                links.styles.attributes(links.paragraph, run),
                &mut result,
            );
            xml.push_str(
                &fields::inline_xml(field, links.symbols, &result).expect("validated field"),
            );
        }
        return;
    }
    write_text_run(
        run,
        text,
        text_tag,
        links.styles.attributes(links.paragraph, run),
        xml,
    );
}
fn write_text_run(
    run: &TextRun,
    text: &str,
    text_tag: &str,
    attrs: styles::Attributes,
    xml: &mut String,
) {
    xml.push_str("<w:r>");
    let color = word_color(run.color.as_deref());
    let fill = word_color(run.background_color.as_deref());
    if !attrs.empty()
        || run.rtl
        || run.complex_script
        || run.underline
        || run.strikethrough
        || color.is_some()
        || fill.is_some()
        || run.superscript
        || run.subscript
    {
        xml.push_str("<w:rPr>");
        attrs.faces(xml);
        if run.strikethrough {
            xml.push_str("<w:strike/>");
        }
        if let Some(color) = color {
            xml.push_str(&format!(r#"<w:color w:val="{color}"/>"#));
        }
        attrs.sizes(xml);
        if run.underline {
            xml.push_str("<w:u w:val=\"single\"/>");
        }
        if let Some(fill) = fill {
            xml.push_str(&format!(r#"<w:shd w:val="clear" w:fill="{fill}"/>"#));
        }
        if run.superscript || run.subscript {
            let align = if run.superscript {
                "superscript"
            } else {
                "subscript"
            };
            xml.push_str(&format!(r#"<w:vertAlign w:val="{align}"/>"#));
        }
        if run.rtl {
            xml.push_str("<w:rtl/>");
        }
        if run.complex_script {
            xml.push_str("<w:cs/>");
        }
        attrs.language(xml);
        xml.push_str("</w:rPr>");
    }

    write_text_nodes(text, text_tag, xml);
    xml.push_str("</w:r>");
}

fn write_text_nodes(text: &str, text_tag: &str, xml: &mut String) {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    for piece in normalized.split_inclusive(['\t', '\n', '\u{b}', '\u{c}']) {
        let (text, control) = match piece.as_bytes().last() {
            Some(b'\t') => (&piece[..piece.len() - 1], "<w:tab/>"),
            Some(b'\n') => (&piece[..piece.len() - 1], "<w:br/>"),
            Some(11) => (&piece[..piece.len() - 1], r#"<w:br w:type="column"/>"#),
            Some(12) => (&piece[..piece.len() - 1], r#"<w:br w:type="page"/>"#),
            _ => (piece, ""),
        };
        if !text.is_empty() {
            xml.push_str(&format!(
                "<w:{text_tag} xml:space=\"preserve\">{}</w:{text_tag}>",
                escape_xml(text)
            ));
        }
        xml.push_str(control);
    }
}

/// Escape characters that are special in XML.
fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

// ---------------------------------------------------------------------------
// DOCX import
#[path = "docx_import_revisions.rs"]
mod import_revisions;
// ---------------------------------------------------------------------------

#[path = "docx_import.rs"]
mod import;
type ImageLinks = HashMap<String, std::rc::Rc<str>>;
pub use import::{docx_to_writer, docx_to_writer_with_defaults};
use syntra_doc_engine::diagnostic::{Category, Diagnostic};

fn measure<T>(
    node: &BytesStart,
    key: &[u8],
    parse: fn(&str) -> Option<T>,
) -> Result<Option<T>, String> {
    attr_val(node, key)
        .map(|v| {
            parse(&v).ok_or_else(|| {
                format!(
                    "Invalid DOCX measure {}@{}",
                    String::from_utf8_lossy(node.local_name().as_ref()),
                    String::from_utf8_lossy(key)
                )
            })
        })
        .transpose()
}

#[derive(Clone, Default)]
struct RunProperties {
    typography: Typography,
    source: Option<Box<InlineStyle>>,
    style_id: Option<String>,
    underline: Option<bool>,
    strikethrough: Option<bool>,
    rtl: Option<bool>,
    complex_script: Option<bool>,
    color: Option<String>,
    background_color: Option<String>,
    vertical_align: Option<String>,
}

impl RunProperties {
    fn overlay(&mut self, other: &Self) {
        macro_rules! merge { ($($field:ident),*) => { $(if other.$field.is_some() { self.$field = other.$field.clone(); })* }; }
        self.typography.overlay(&other.typography);
        merge!(
            style_id,
            underline,
            strikethrough,
            rtl,
            complex_script,
            color,
            background_color,
            vertical_align
        );
    }
    fn apply(&self, run: &mut TextRun) {
        run.style = self.source.clone();
        run.rtl = self.rtl.unwrap_or(false);
        run.complex_script = self.complex_script.unwrap_or(false);
        let cs = run.complex_script || run.rtl;
        (run.bold, run.italic, run.font_size) = self.typography.metrics(cs);
        run.underline = self.underline.unwrap_or(false);
        run.strikethrough = self.strikethrough.unwrap_or(false);
        run.color = self
            .color
            .as_ref()
            .filter(|color| valid_hex_color(color))
            .map(|color| format!("#{color}"));
        run.background_color = self
            .background_color
            .as_ref()
            .filter(|color| valid_hex_color(color))
            .map(|color| format!("#{color}"));
        run.superscript = self.vertical_align.as_deref() == Some("superscript");
        run.subscript = self.vertical_align.as_deref() == Some("subscript");
    }
}

// CSSOM can serialize the same color as a name, hex or rgb(). Word accepts
// only six RGB digits here. Fully transparent paint contributes no override.
fn word_color(value: Option<&str>) -> Option<std::borrow::Cow<'_, str>> {
    let value = value?.trim();
    let hex = value.strip_prefix('#').unwrap_or(value);
    if valid_hex_color(hex) {
        return Some(hex.into());
    }
    let rgb = value.parse::<svgtypes::Color>().ok()?;
    if rgb.alpha == 0 {
        return None;
    }
    // Word run and cell shading lack alpha. Flatten partial coverage on white.
    let channel = |n: u8| 255 - ((255 - u32::from(n)) * u32::from(rgb.alpha) + 127) / 255;
    Some(
        format!(
            "{:02X}{:02X}{:02X}",
            channel(rgb.red),
            channel(rgb.green),
            channel(rgb.blue)
        )
        .into(),
    )
}

fn valid_hex_color(value: &str) -> bool {
    value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Clone, Default)]
struct ImportStyle {
    name: String,
    kind: Option<String>,
    based_on: Option<String>,
    paragraph: ParagraphProperties,
    run: RunProperties,
}

#[derive(Default)]
struct ImportStyles {
    tables: table_styles::Styles,
    defaults: ImportStyle,
    paragraph_default: Option<String>,
    definitions: HashMap<String, ImportStyle>,
    theme: DocumentFonts,
}

impl ImportStyles {
    fn parse(xml: &str, theme: DocumentFonts) -> Result<Self, String> {
        let mut result = Self {
            theme,
            ..Default::default()
        };
        let mut reader = Reader::from_str(xml);
        let mut current = None::<(String, ImportStyle)>;
        let mut in_defaults = false;
        loop {
            let start = reader.buffer_position() as usize;
            match reader.read_event() {
                Ok(Event::Start(e)) => match e.local_name().as_ref() {
                    b"docDefaults" => in_defaults = true,
                    b"style" => {
                        if let Some(id) = attr_val(&e, b"styleId") {
                            let kind = attr_val(&e, b"type");
                            if kind.as_deref() == Some("table") {
                                reader.read_to_end(e.name()).map_err(|e| e.to_string())?;
                                result
                                    .tables
                                    .insert(id, &xml[start..reader.buffer_position() as usize])?;
                                continue;
                            }
                            if kind.as_deref() == Some("paragraph")
                                && attr_val(&e, b"default").is_some_and(|value| {
                                    matches!(value.as_str(), "1" | "true" | "on")
                                })
                            {
                                result.paragraph_default = Some(id.clone());
                            }
                            current = Some((
                                id,
                                ImportStyle {
                                    kind,
                                    ..Default::default()
                                },
                            ));
                        }
                    }
                    b"pPr" => {
                        let properties = parse_p_pr(&mut reader)?;
                        if let Some((_, style)) = current.as_mut() {
                            style.paragraph = properties;
                        } else if in_defaults {
                            result.defaults.paragraph = properties;
                        }
                    }
                    b"rPr" => {
                        let properties = read_run_properties(&mut reader, &result.theme, None)?;
                        if let Some((_, style)) = current.as_mut() {
                            style.run = properties;
                        } else if in_defaults {
                            result.defaults.run = properties;
                        }
                    }
                    b"name" => {
                        if let Some((_, style)) = current.as_mut() {
                            style.name = attr_val(&e, b"val").unwrap_or_default();
                        }
                    }
                    b"basedOn" => {
                        if let Some((_, style)) = current.as_mut() {
                            style.based_on = attr_val(&e, b"val");
                        }
                    }
                    _ => {}
                },
                Ok(Event::Empty(e)) if e.local_name().as_ref() == b"name" => {
                    if let Some((_, style)) = current.as_mut() {
                        style.name = attr_val(&e, b"val").unwrap_or_default();
                    }
                }
                Ok(Event::Empty(e)) if e.local_name().as_ref() == b"basedOn" => {
                    if let Some((_, style)) = current.as_mut() {
                        style.based_on = attr_val(&e, b"val");
                    }
                }
                Ok(Event::End(e)) if e.local_name().as_ref() == b"style" => {
                    if let Some((id, style)) = current.take() {
                        result.definitions.insert(id, style);
                    }
                }
                Ok(Event::End(e)) if e.local_name().as_ref() == b"docDefaults" => {
                    in_defaults = false
                }
                Ok(Event::Eof) => break,
                Err(error) => return Err(format!("xml parse styles: {error}")),
                _ => {}
            }
        }
        if result.paragraph_default.is_none() && result.definitions.contains_key("Normal") {
            result.paragraph_default = Some("Normal".into());
        }
        Ok(result)
    }

    fn apply_chain(&self, id: &str, result: &mut ImportStyle, seen: &mut HashSet<String>) {
        if seen.len() >= 32 || !seen.insert(id.to_owned()) {
            return;
        }
        if let Some(style) = self.definitions.get(id) {
            if let Some(base) = &style.based_on {
                self.apply_chain(base, result, seen);
            }
            result.paragraph.overlay(&style.paragraph);
            result.run.overlay(&style.run);
        }
    }

    fn paragraph(&self, direct: &ParagraphProperties) -> ImportStyle {
        let mut result = self.defaults.clone();
        let mut seen = HashSet::new();
        if let Some(default) = &self.paragraph_default {
            self.apply_chain(default, &mut result, &mut seen);
        }
        if let Some(id) = &direct.style_id {
            self.apply_chain(id, &mut result, &mut HashSet::new());
        }
        if let Some(direction) = &mut result.paragraph.direction {
            direction.inherited = true;
        }
        result.paragraph.overlay(direct);
        result
    }

    fn run(&self, base: &RunProperties, direct: &RunProperties) -> RunProperties {
        let mut result = base.clone();
        if let Some(style) = &direct.style_id {
            let mut resolved = ImportStyle::default();
            self.apply_chain(style, &mut resolved, &mut HashSet::new());
            result.overlay(&resolved.run);
        }
        result.overlay(direct);
        if direct.style_id.is_some() || direct.typography != Typography::default() {
            result.source = Some(Box::new(InlineStyle {
                character: direct.style_id.clone(),
                direct: direct.typography.clone(),
            }));
        }
        result
    }
}

fn read_run_properties(
    reader: &mut Reader<&[u8]>,
    theme: &DocumentFonts,
    mut separator: Option<&mut Option<DocumentRevision>>,
) -> Result<RunProperties, String> {
    let mut properties = RunProperties::default();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"rPrChange" => {
                reader.read_to_end(e.name()).map_err(|e| e.to_string())?;
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                b"ins" | b"del" => {
                    if let Some(separator) = separator.as_deref_mut() {
                        *separator = Some(import_revisions::mark(&e));
                    }
                }
                b"lang" => {
                    properties.typography.language = attr_val(&e, b"val");
                    properties.typography.bidi_language = attr_val(&e, b"bidi");
                    properties.typography.east_asia_language = attr_val(&e, b"eastAsia");
                }
                b"rStyle" => properties.style_id = attr_val(&e, b"val"),
                b"b" => properties.typography.bold = Some(run_property_enabled(&e)),
                b"i" => properties.typography.italic = Some(run_property_enabled(&e)),
                b"u" => properties.underline = Some(run_property_enabled(&e)),
                b"strike" => properties.strikethrough = Some(run_property_enabled(&e)),
                b"rFonts" => properties.read_fonts(&e, theme),
                b"rtl" => properties.rtl = Some(run_property_enabled(&e)),
                b"cs" => properties.complex_script = Some(run_property_enabled(&e)),
                b"bCs" => properties.typography.complex_bold = Some(run_property_enabled(&e)),
                b"iCs" => properties.typography.complex_italic = Some(run_property_enabled(&e)),
                b"sz" | b"szCs" => {
                    let size = measure(&e, b"val", half_points)?
                        .filter(|value| *value > 0)
                        .map(|value| value as f32 / 2.);
                    if e.local_name().as_ref() == b"sz" {
                        properties.typography.size = size;
                    } else {
                        properties.typography.complex_size = size;
                    }
                }
                b"color" => properties.color = attr_val(&e, b"val"),
                b"shd" => properties.background_color = attr_val(&e, b"fill"),
                b"vertAlign" => properties.vertical_align = attr_val(&e, b"val"),
                _ => {}
            },
            Ok(Event::End(e)) if e.local_name().as_ref() == b"rPr" => break,
            Ok(Event::Eof) => break,
            Err(error) => return Err(format!("xml parse run properties: {error}")),
            _ => {}
        }
    }
    Ok(properties)
}

#[derive(Default)]
struct ImportContext {
    note_story: bool,
    note_approximation: bool,
    symbols: syntra_doc_engine::writer::FieldSymbols,
    unsupported_fields: std::collections::BTreeSet<&'static str>,
    unsupported_nested: bool,
    default_language: Option<String>,
    notes: notes::Notes,
    section_ends: Vec<(usize, String)>,
    revisions: import_revisions::ImportedRevisions,
    comments: comments::Anchors,
    styles: ImportStyles,
    used_styles: HashSet<String>,
    formats: Vec<ParagraphFormat>,
    numbering_state: HashMap<String, SeriesState>,
    list_series: Vec<Vec<ListLevel>>,
    unsupported_labels: std::collections::BTreeSet<(String, u32, String)>,
}

struct ParsedParagraph {
    blocks: Vec<Block>,
    numbering: Option<NumberingRef>,
    format: Option<ParagraphFormat>,
    numbering_language: Option<String>,
    numbering_font_family: Option<String>,
    numbering_font_size: Option<f32>,
    numbering_bold: Option<bool>,
    numbering_italic: Option<bool>,
}

struct PendingList {
    num_id: String,
    ordered: bool,
    entries: Vec<(u32, ListItem)>,
}

fn flush_pending_list(pending: &mut Option<PendingList>, blocks: &mut Vec<Block>) {
    if let Some(list) = pending.take() {
        blocks.push(Block::List(List {
            id: Uuid::new_v4(),
            ordered: list.ordered,
            items: build_list_items(&list.entries),
        }));
    }
}

fn build_list_items(entries: &[(u32, ListItem)]) -> Vec<ListItem> {
    let Some(base_level) = entries.iter().map(|(level, _)| *level).min() else {
        return Vec::new();
    };
    let mut index = 0;
    build_list_level(entries, &mut index, base_level)
}

fn build_list_level(entries: &[(u32, ListItem)], index: &mut usize, level: u32) -> Vec<ListItem> {
    let mut items: Vec<ListItem> = Vec::new();
    while *index < entries.len() {
        let (entry_level, item) = &entries[*index];
        if *entry_level < level {
            break;
        }
        if *entry_level > level
            && let Some(parent) = items.last_mut()
        {
            parent
                .children
                .extend(build_list_level(entries, index, *entry_level));
            continue;
        }

        items.push(item.clone());
        *index += 1;
    }
    items
}

fn append_paragraph(
    mut parsed: ParsedParagraph,
    numbering: &NumberingDefinitions,
    pending: &mut Option<PendingList>,
    blocks: &mut Vec<Block>,
    context: &mut ImportContext,
) {
    let Some(reference) = parsed.numbering.filter(|reference| reference.num_id != "0") else {
        flush_pending_list(pending, blocks);
        context.formats.extend(parsed.format);
        blocks.extend(parsed.blocks);
        return;
    };

    let mut parsed_blocks = parsed.blocks.into_iter();
    let (runs, spacing) = match parsed_blocks.next() {
        Some(Block::Paragraph(paragraph)) => (paragraph.runs, paragraph.spacing),
        Some(Block::Heading(heading)) => (heading.runs, Spacing::default()),
        Some(other) => {
            flush_pending_list(pending, blocks);
            blocks.push(other);
            blocks.extend(parsed_blocks);
            return;
        }
        None => return,
    };
    let mut format = parsed.format.take().unwrap_or_default();
    let mut position = None;
    let mut ordered = false;
    if let Some((definition, reference_id, label)) =
        numbering.resolve(&reference, context, parsed.numbering_language.as_deref())
    {
        position = Some(reference_id);
        format.numbering_label = label;
        let rule = &definition.rule;
        ordered = !matches!(rule.format.as_str(), "bullet" | "none");
        let p = &definition.paragraph;
        format.direction = format.direction.or(p.direction);
        format.alignment = format.alignment.or(p.alignment);
        format.start_indent_pt = format.start_indent_pt.or(p.start_indent_pt);
        format.end_indent_pt = format.end_indent_pt.or(p.end_indent_pt);
        format.start_indent_chars = format.start_indent_chars.or(p.start_indent_chars);
        format.end_indent_chars = format.end_indent_chars.or(p.end_indent_chars);
        if format.first_line_indent_pt.is_none() && format.first_line_indent_chars.is_none() {
            format.first_line_indent_pt = p.first_line_indent_pt;
            format.first_line_indent_chars = p.first_line_indent_chars;
        }
        if let Some(font) = &rule.font {
            parsed.numbering_font_family = Some(font.clone());
        }
        if let Some(half_points) = rule.half_points {
            parsed.numbering_font_size = Some(half_points as f32 / 2.);
        }
    }
    // A bullet child does not terminate an ordered parent in the same series.
    if pending
        .as_ref()
        .is_some_and(|list| list.num_id != reference.num_id)
    {
        flush_pending_list(pending, blocks);
    }
    let list = pending.get_or_insert_with(|| PendingList {
        num_id: reference.num_id,
        ordered,
        entries: Vec::new(),
    });
    list.entries.push((
        reference.level,
        ListItem {
            runs,
            children: Vec::new(),
            layout: Some(ListItemLayout {
                spacing,
                format,
                numbering: position,
                label_language: parsed
                    .numbering_language
                    .or_else(|| context.default_language.clone()),
                label_font_family: parsed.numbering_font_family,
                label_font_size: parsed.numbering_font_size,
                label_bold: parsed.numbering_bold,
                label_italic: parsed.numbering_italic,
            }),
        },
    ));
    let remaining: Vec<Block> = parsed_blocks.collect();
    if !remaining.is_empty() {
        flush_pending_list(pending, blocks);
        blocks.extend(remaining);
    }
}

fn parse_body(
    xml: &str,
    numbering: &NumberingDefinitions,
    images: &ImageLinks,
    links: &HashMap<String, String>,
    context: &mut ImportContext,
) -> Result<Vec<Block>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut blocks = Vec::new();
    let mut pending_list = None;
    let mut in_body = false;
    let mut final_props = None;
    loop {
        let before = reader.buffer_position() as usize;
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e))
                if in_body
                    && matches!(e.local_name().as_ref(), b"bookmarkStart" | b"bookmarkEnd") =>
            {
                context.comments.between(&e)?;
            }
            Ok(Event::Start(e)) => {
                let name = e.local_name();
                let n = name.as_ref();
                if n == b"body" {
                    in_body = true;
                } else if in_body && n == b"p" {
                    let pos = reader.buffer_position() as usize;
                    append_paragraph(
                        parse_paragraph(&mut reader, images, links, context, true)?,
                        numbering,
                        &mut pending_list,
                        &mut blocks,
                        context,
                    );
                    let end = reader.buffer_position() as usize;
                    if let Some(props) = sections::capture(
                        xml[pos..end].rsplit_once('<').map_or("", |(body, _)| body),
                    )? {
                        flush_pending_list(&mut pending_list, &mut blocks);
                        context.section_ends.push((blocks.len(), props));
                    }
                } else if in_body && n == b"sectPr" {
                    reader.read_to_end(e.name()).map_err(|e| e.to_string())?;
                    final_props = Some(xml[before..reader.buffer_position() as usize].to_owned());
                } else if in_body && n == b"tbl" {
                    flush_pending_list(&mut pending_list, &mut blocks);
                    blocks.push(parse_table(&mut reader, numbering, images, links, context)?);
                }
            }
            Ok(Event::Empty(e)) if in_body && e.local_name().as_ref() == b"sectPr" => {
                final_props = Some(xml[before..reader.buffer_position() as usize].to_owned());
            }
            Ok(Event::Empty(e)) if in_body && e.local_name().as_ref() == b"p" => {
                flush_pending_list(&mut pending_list, &mut blocks);
                blocks.push(Block::Paragraph(empty_paragraph(Some(
                    &mut context.comments,
                ))));
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"body" => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse: {e}")),
            _ => {}
        }
        buf.clear();
    }
    flush_pending_list(&mut pending_list, &mut blocks);
    if final_props.is_some() || !context.section_ends.is_empty() {
        context.section_ends.push((
            blocks.len(),
            final_props.unwrap_or_else(|| "<sectPr/>".into()),
        ));
    }
    Ok(blocks)
}

fn empty_paragraph(anchors: Option<&mut comments::Anchors>) -> Paragraph {
    let id = Uuid::new_v4();
    if let Some(anchors) = anchors {
        anchors.paragraph(id, id, 0);
    }
    Paragraph {
        id,
        runs: Vec::new(),
        alignment: Alignment::default(),
        spacing: Spacing::default(),
    }
}

fn parse_paragraph(
    reader: &mut Reader<&[u8]>,
    images: &ImageLinks,
    links: &HashMap<String, String>,
    context: &mut ImportContext,
    body: bool,
) -> Result<ParsedParagraph, String> {
    let mut buf = Vec::new();
    let mut runs: Vec<TextRun> = Vec::new();
    let mut style = context.styles.paragraph(&ParagraphProperties::default());
    let mut layout = style.paragraph.clone();
    let mut numbering = layout.numbering.clone();
    let mut hyperlink: Option<String> = None;
    let mut changes = import_revisions::Capture::default();
    let mut field = fields::BodyField::new(context.symbols);
    let mut pieces = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e) | Event::Start(e))
                if matches!(
                    e.local_name().as_ref(),
                    b"commentRangeStart" | b"commentRangeEnd"
                ) =>
            {
                let edge = if e.local_name().as_ref() == b"commentRangeStart" {
                    comments::Edge::Start
                } else {
                    comments::Edge::End
                };
                changes.comment(comments::id(&e)?, edge);
            }
            Ok(Event::Empty(e) | Event::Start(e))
                if body && matches!(e.local_name().as_ref(), b"bookmarkStart" | b"bookmarkEnd") =>
            {
                changes.comment(comments::id(&e)?, comments::bookmark(&e));
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"fldSimple" => field.simple(&e)?,
            Ok(Event::Empty(e)) if e.local_name().as_ref() == b"fldSimple" => {
                field.simple(&e)?;
                field.end(&mut pieces, &style.run, &context.styles.theme);
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"fldSimple" => {
                field.end(&mut pieces, &style.run, &context.styles.theme);
            }
            Ok(Event::Start(e)) => {
                let n = e.local_name().as_ref().to_vec();
                if n == b"pPr" {
                    let mut direct = parse_p_pr(reader)?;
                    changes.separator = direct.separator.take();
                    if let Some(id) = direct.style_id.as_ref() {
                        context.used_styles.insert(id.clone());
                    }
                    style = context.styles.paragraph(&direct);
                    layout = style.paragraph.clone();
                    numbering = layout.numbering.clone();
                } else if n == b"ins" || n == b"del" {
                    changes.open(&e);
                } else if n == b"hyperlink" {
                    hyperlink = attr_val(&e, b"r:id").and_then(|id| links.get(&id).cloned());
                } else if n == b"r" {
                    pieces = parse_run(
                        reader,
                        images,
                        links,
                        context,
                        &style.run,
                        &mut changes,
                        &mut field,
                    )?;
                }
            }
            Ok(Event::End(e)) if matches!(e.local_name().as_ref(), b"ins" | b"del") => {
                changes.close();
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"hyperlink" => hyperlink = None,
            Ok(Event::End(e)) if e.local_name().as_ref() == b"p" => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse paragraph: {e}")),
            _ => {}
        }
        for mut run in pieces.drain(..) {
            if let Some(p) = &mut run.picture {
                p.image.alignment = layout.alignment.unwrap_or_default();
                context.note_approximation |= context.note_story
                    && p.anchor.is_some()
                    && !p.note_on_paper()
                    && p.note_bounds().is_none();
            }
            if run.link.is_none() {
                run.link = hyperlink.clone();
            }
            changes.push_run(run, &mut runs);
        }
        buf.clear();
    }
    context.unsupported_fields.extend(&field.unsupported_fields);
    context.unsupported_nested |= field.unsupported_nested;
    context.note_approximation |= context.note_story && field.used_cache;
    if field.unclosed() {
        return Err("Unclosed inline field".into());
    }
    syntra_doc_engine::writer::join_run_graphemes(&mut runs);
    let mut blocks = Vec::new();
    if layout.page_break_before == Some(true) {
        blocks.push(Block::PageBreak);
    }
    let paragraph = |runs: Vec<TextRun>| {
        if let Some(level) = layout.heading_level {
            Block::Heading(Heading {
                id: Uuid::new_v4(),
                level,
                runs,
            })
        } else {
            Block::Paragraph(Paragraph {
                id: Uuid::new_v4(),
                runs,
                alignment: layout.alignment.unwrap_or_default(),
                spacing: layout.spacing(),
            })
        }
    };
    // Keep a tracked run atomic. Its break and adjacent text belong to the
    // same insertion or deletion and share one set of Unicode offsets.
    if changes.has_run_break() {
        blocks.push(paragraph(runs));
    } else {
        blocks.extend(syntra_doc_engine::writer::split_run_breaks(runs, paragraph));
    }
    if blocks.is_empty()
        || (changes.has_text_changes()
            && !blocks
                .iter()
                .any(|b| matches!(b, Block::Paragraph(_) | Block::Heading(_))))
    {
        blocks.push(paragraph(Vec::new()));
    }
    context.revisions.record(
        &blocks,
        changes,
        layout.page_break_before == Some(true),
        &mut context.comments,
    );
    let format = blocks.first().and_then(|block| match block {
        Block::Paragraph(p) => Some(layout.format(p.id)),
        Block::Heading(h) => Some(layout.format(h.id)),
        _ => None,
    });
    for block in blocks.iter().skip(1) {
        match block {
            Block::Paragraph(p) => context.formats.push(layout.format(p.id)),
            Block::Heading(h) => context.formats.push(layout.format(h.id)),
            _ => {}
        }
    }
    Ok(ParsedParagraph {
        blocks,
        numbering,
        format,
        numbering_language: layout
            .numbering_language
            .clone()
            .or_else(|| style.run.typography.language.clone())
            .or_else(|| style.run.typography.east_asia_language.clone()),
        numbering_font_family: layout
            .numbering_font_family
            .clone()
            .or_else(|| context.styles.theme.latin(&style.run.typography)),
        numbering_font_size: layout.numbering_font_size.or(style.run.typography.size),
        numbering_bold: layout.numbering_bold.or(style.run.typography.bold),
        numbering_italic: layout.numbering_italic.or(style.run.typography.italic),
    })
}

#[derive(Clone, Default)]
struct ParagraphProperties {
    tabs: BTreeMap<i32, TabStop>,
    direction: Option<ParagraphDirection>,
    separator: Option<DocumentRevision>,
    style_id: Option<String>,
    heading_level: Option<u8>,
    numbering: Option<NumberingRef>,
    alignment: Option<Alignment>,
    first_line_indent_pt: Option<f32>,
    first_line_indent_chars: Option<f32>,
    start_indent_pt: Option<f32>,
    end_indent_pt: Option<f32>,
    start_indent_chars: Option<f32>,
    end_indent_chars: Option<f32>,
    before: Option<f32>,
    after: Option<f32>,
    line: Option<f32>,
    line_rule: Option<String>,
    snap_to_grid: Option<bool>,
    page_break_before: Option<bool>,
    keep_next: Option<bool>,
    contextual_spacing: Option<bool>,
    numbering_language: Option<String>,
    numbering_font_family: Option<String>,
    numbering_font_size: Option<f32>,
    numbering_bold: Option<bool>,
    numbering_italic: Option<bool>,
}

impl ParagraphProperties {
    fn overlay(&mut self, other: &Self) {
        macro_rules! merge { ($($field:ident),*) => { $(if other.$field.is_some() { self.$field = other.$field.clone(); })* }; }
        merge!(
            direction,
            style_id,
            heading_level,
            numbering,
            alignment,
            first_line_indent_pt,
            first_line_indent_chars,
            start_indent_pt,
            end_indent_pt,
            start_indent_chars,
            end_indent_chars,
            before,
            after,
            line,
            line_rule,
            snap_to_grid,
            page_break_before,
            keep_next,
            contextual_spacing,
            numbering_language,
            numbering_font_family,
            numbering_font_size,
            numbering_bold,
            numbering_italic
        );
        self.tabs.extend(other.tabs.clone());
    }
    fn spacing(&self) -> Spacing {
        Spacing {
            before: self.before.unwrap_or(0.0),
            after: self.after.unwrap_or(0.0),
            line_height: if self.line_rule.as_deref().is_none_or(|rule| rule == "auto") {
                self.line.unwrap_or(240.0) / 240.0
            } else {
                1.0
            },
        }
    }
    fn format(&self, block_id: Uuid) -> ParagraphFormat {
        ParagraphFormat {
            block_id,
            direction: self.direction,
            tabs: self.tabs.values().cloned().collect(),
            style_id: self.style_id.clone(),
            first_line_indent_pt: self.first_line_indent_pt,
            first_line_indent_chars: self.first_line_indent_chars,
            start_indent_pt: self.start_indent_pt,
            end_indent_pt: self.end_indent_pt,
            start_indent_chars: self.start_indent_chars,
            end_indent_chars: self.end_indent_chars,
            line_height_at_least: self.line.is_some()
                && self.line_rule.as_deref() == Some("atLeast"),
            line_height_pt: self
                .line
                .filter(|_| self.line_rule.as_deref().is_some_and(|rule| rule != "auto"))
                .map(|value| value / 20.0),
            snap_to_grid: self.snap_to_grid.filter(|enabled| !enabled),
            numbering_label: None,
            alignment: self.alignment,
            contextual_spacing: self.contextual_spacing,
            keep_next: self.keep_next,
            spacing: self.heading_level.map(|_| self.spacing()),
        }
    }
}

fn parse_p_pr(reader: &mut Reader<&[u8]>) -> Result<ParagraphProperties, String> {
    let mut buf = Vec::new();
    let mut properties = ParagraphProperties::default();
    let mut num_id = None;
    let mut list_level = 0;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if matches!(e.local_name().as_ref(), b"pPrChange" | b"sectPr") => {
                reader.read_to_end(e.name()).map_err(|e| e.to_string())?;
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"rPr" => {
                // The paragraph mark supplies the list marker's language and
                // font. Its character snapToGrid must not alter line pitch.
                let mark = read_run_properties(
                    reader,
                    &DocumentFonts::default(),
                    Some(&mut properties.separator),
                )?;
                properties.numbering_font_family = DocumentFonts::default().latin(&mark.typography);
                properties.numbering_language = mark
                    .typography
                    .language
                    .or(mark.typography.east_asia_language);
                properties.numbering_font_size = mark.typography.size;
                properties.numbering_bold = mark.typography.bold;
                properties.numbering_italic = mark.typography.italic;
            }
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) => {
                if e.local_name().as_ref() == b"pStyle" {
                    properties.style_id = attr_val(&e, b"val");
                    if let Some(val) = properties.style_id.as_ref()
                        && let Some(rest) = val.to_ascii_lowercase().strip_prefix("heading")
                        && let Ok(n) = rest.parse::<u8>()
                    {
                        properties.heading_level = Some(n.clamp(1, 6));
                    }
                } else if e.local_name().as_ref() == b"tab" {
                    if let (Some(kind), Some(pos)) =
                        (attr_val(&e, b"val"), measure(&e, b"pos", signed_twips)?)
                    {
                        properties.tabs.insert(
                            pos,
                            TabStop {
                                position: pos,
                                kind,
                                leader: attr_val(&e, b"leader"),
                            },
                        );
                    }
                } else if e.local_name().as_ref() == b"bidi" {
                    properties.direction = Some(ParagraphDirection {
                        rtl: run_property_enabled(&e),
                        inherited: false,
                    });
                } else if e.local_name().as_ref() == b"snapToGrid" {
                    properties.snap_to_grid = Some(run_property_enabled(&e));
                } else if e.local_name().as_ref() == b"pageBreakBefore" {
                    properties.page_break_before = Some(run_property_enabled(&e));
                } else if e.local_name().as_ref() == b"keepNext" {
                    properties.keep_next = Some(run_property_enabled(&e));
                } else if e.local_name().as_ref() == b"contextualSpacing" {
                    properties.contextual_spacing = Some(run_property_enabled(&e));
                } else if e.local_name().as_ref() == b"numId" {
                    num_id = attr_val(&e, b"val");
                } else if e.local_name().as_ref() == b"ilvl" {
                    list_level = attr_val(&e, b"val")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                } else if e.local_name().as_ref() == b"jc" {
                    properties.alignment = Some(match attr_val(&e, b"val").as_deref() {
                        Some("center") => Alignment::Center,
                        Some("right" | "end") => Alignment::Right,
                        Some("both" | "justify" | "distribute") => Alignment::Justify,
                        _ => Alignment::Left,
                    });
                } else if e.local_name().as_ref() == b"ind" {
                    let indent = |key| measure(&e, key, signed_twips);
                    properties.start_indent_pt = indent(b"start")?
                        .or(indent(b"left")?)
                        .map(|v| v as f32 / 20.);
                    properties.end_indent_pt = indent(b"end")?
                        .or(indent(b"right")?)
                        .map(|v| v as f32 / 20.);
                    properties.first_line_indent_pt = measure(&e, b"firstLine", twips)?
                        .map(|v| v as f32 / 20.)
                        .or(measure(&e, b"hanging", twips)?.map(|v| -(v as f32) / 20.));
                    let chars = |key| {
                        measure(&e, key, |v| {
                            v.trim().parse::<i32>().ok().map(|v| v as f32 / 100.)
                        })
                    };
                    properties.start_indent_chars = chars(b"startChars")?.or(chars(b"leftChars")?);
                    properties.end_indent_chars = chars(b"endChars")?.or(chars(b"rightChars")?);
                    properties.first_line_indent_chars =
                        chars(b"firstLineChars")?.or(chars(b"hangingChars")?.map(|value| -value));
                } else if e.local_name().as_ref() == b"spacing" {
                    properties.before = measure(&e, b"before", twips)?.map(|v| v as f32 / 20.);
                    properties.after = measure(&e, b"after", twips)?.map(|v| v as f32 / 20.);
                    properties.line = measure(&e, b"line", signed_twips)?
                        .filter(|v| *v > 0)
                        .map(|v| v as f32);
                    properties.line_rule = attr_val(&e, b"lineRule");
                } else if e.local_name().as_ref() == b"outlineLvl" {
                    properties.heading_level = attr_val(&e, b"val")
                        .and_then(|value| value.parse::<u8>().ok())
                        .filter(|value| *value < 6)
                        .map(|value| value + 1);
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"pPr" => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse pPr: {e}")),
            _ => {}
        }
        buf.clear();
    }
    properties.numbering = num_id.map(|num_id| NumberingRef {
        num_id,
        level: list_level,
    });
    Ok(properties)
}

fn parse_run(
    reader: &mut Reader<&[u8]>,
    images: &ImageLinks,
    links: &HashMap<String, String>,
    context: &mut ImportContext,
    base: &RunProperties,
    changes: &mut import_revisions::Capture,
    field: &mut fields::BodyField,
) -> Result<Vec<TextRun>, String> {
    let styles = &context.styles;
    let deleted = changes.deleted();
    let mut buf = Vec::new();
    let mut content = String::new();
    let mut properties = base.clone();
    let mut pieces = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == b"fldChar" => {
                properties.append_text(&mut pieces, &mut content, &styles.theme);
                match attr_val(&e, b"fldCharType").as_deref() {
                    Some("begin") => field.begin()?,
                    Some("separate") => field.separate(),
                    Some("end") => field.end(&mut pieces, &properties, &styles.theme),
                    _ => {}
                }
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"instrText" => {
                field.instruction(&read_text_content(reader, b"instrText")?);
            }
            Ok(Event::Start(e)) if field.in_result() && e.local_name().as_ref() == b"rPr" => {
                let direct = read_run_properties(reader, &styles.theme, None)?;
                properties = styles.run(base, &direct);
                field.emit(&mut pieces, &properties, &styles.theme);
            }
            Ok(Event::Start(_) | Event::Empty(_)) if field.in_result() => {
                field.emit(&mut pieces, &properties, &styles.theme);
            }
            Ok(Event::Empty(e) | Event::Start(e))
                if matches!(
                    e.local_name().as_ref(),
                    b"footnoteReference" | b"endnoteReference"
                ) =>
            {
                properties.append_text(&mut pieces, &mut content, &styles.theme);
                pieces.push(notes::take(
                    &mut context.notes,
                    &e,
                    properties
                        .typography
                        .language
                        .as_deref()
                        .or(properties.typography.east_asia_language.as_deref()),
                )?);
            }
            Ok(Event::Empty(e) | Event::Start(e))
                if e.local_name().as_ref() == b"commentReference" =>
            {
                changes.comment(comments::id(&e)?, comments::Edge::Reference);
            }
            Ok(Event::Start(e)) => {
                let n = e.local_name().as_ref().to_vec();
                if n == b"rPr" {
                    let direct = read_run_properties(reader, &styles.theme, None)?;
                    if let Some(id) = direct.style_id.as_ref() {
                        context.used_styles.insert(id.clone());
                    }
                    properties = styles.run(base, &direct);
                } else if n == b"t" || (deleted && n == b"delText") {
                    let text = read_text_content(reader, &n)?;
                    content.push_str(&text);
                } else if n == b"tab" {
                    content.push('\t');
                } else if n == b"br" || n == b"cr" {
                    content.push(match attr_val(&e, b"type").as_deref() {
                        Some("page") => '\u{000c}',
                        Some("column") => '\u{000b}',
                        _ => '\n',
                    });
                } else if n == b"drawing"
                    && let Some(picture) = parse_drawing(reader, images, links)?
                {
                    properties.append_text(&mut pieces, &mut content, &styles.theme);
                    pieces.push(picture);
                }
            }
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                b"tab" => content.push('\t'),
                b"br" | b"cr" => content.push(match attr_val(&e, b"type").as_deref() {
                    Some("page") => '\u{000c}',
                    Some("column") => '\u{000b}',
                    _ => '\n',
                }),
                _ => {}
            },
            Ok(Event::End(e)) if e.local_name().as_ref() == b"r" => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse run: {e}")),
            _ => {}
        }
        buf.clear();
    }
    properties.append_text(&mut pieces, &mut content, &styles.theme);
    Ok(pieces)
}

fn drawing_axis(reader: &mut Reader<&[u8]>, element: &BytesStart) -> Result<PictureAxis, String> {
    let origin = attr_val(element, b"relativeFrom").ok_or("Missing picture anchor origin")?;
    let mut position = None;
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) if e.local_name().as_ref() == b"posOffset" => {
                position = Some(PicturePosition::Offset(
                    read_text_content(reader, b"posOffset")?
                        .trim()
                        .parse()
                        .map_err(|_| "Invalid picture offset")?,
                ));
            }
            Event::Start(e) if e.local_name().as_ref() == b"align" => {
                position = Some(PicturePosition::Align(
                    read_text_content(reader, b"align")?.trim().to_owned(),
                ));
            }
            Event::End(e) if e.name() == element.name() => break,
            Event::Eof => return Err("Incomplete picture position".into()),
            _ => {}
        }
    }
    Ok(PictureAxis {
        origin,
        position: position.ok_or("Missing picture position")?,
    })
}

fn parse_drawing(
    reader: &mut Reader<&[u8]>,
    images: &ImageLinks,
    links: &HashMap<String, String>,
) -> Result<Option<TextRun>, String> {
    let mut relationship_id = None;
    let mut link = None;
    let mut crop = [0; 4];
    let mut size = [320., 240.];
    let mut alt_text = String::new();
    let mut anchor = None;
    let mut horizontal = None;
    let mut vertical = None;
    let mut simple = None;
    let mut contour = Vec::new();
    let mut contour_edited = false;
    let mut polygon = false;
    let point = |e: &BytesStart| -> Result<[i32; 2], String> {
        let coord = |key: &[u8]| {
            attr_val(e, key)
                .as_deref()
                .and_then(crate::ooxml_units::coordinate32)
                .map(|v| v as i32)
                .ok_or("Invalid picture coordinate")
        };
        Ok([coord(b"x")?, coord(b"y")?])
    };
    let mut wrap = String::from("wrapNone");
    let mut wrap_side = String::from("bothSides");
    let sides: [&[u8]; 4] = [b"l", b"t", b"r", b"b"];
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Empty(e) | Event::Start(e) => match e.local_name().as_ref() {
                b"anchor" => anchor = Some(e),
                b"simplePos" => simple = Some(point(&e)?),
                b"wrapPolygon" => {
                    if polygon || !contour.is_empty() {
                        return Err("Duplicate picture contour".into());
                    }
                    polygon = true;
                    contour_edited = matches!(
                        attr_val(&e, b"edited").as_deref(),
                        Some("true" | "1" | "on")
                    );
                }
                b"start" | b"lineTo" if polygon => {
                    if (e.local_name().as_ref() == b"start") != contour.is_empty()
                        || contour.len() >= 4096
                    {
                        return Err("Invalid picture contour".into());
                    }
                    contour.push(point(&e)?);
                }
                b"positionH" => horizontal = Some(drawing_axis(reader, &e)?),
                b"positionV" => vertical = Some(drawing_axis(reader, &e)?),
                b"wrapNone" | b"wrapSquare" | b"wrapTopAndBottom" | b"wrapThrough"
                | b"wrapTight" => {
                    wrap = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                    if let Some(s) = attr_val(&e, b"wrapText") {
                        wrap_side = s;
                    }
                }
                b"srcRect" => {
                    for (field, key) in crop.iter_mut().zip(sides) {
                        if let Some(v) = attr_val(&e, key) {
                            *field = crate::ooxml_units::percent_units(&v)
                                .ok_or("Invalid picture crop")?;
                        }
                    }
                }
                b"blip" => relationship_id = attr_val(&e, b"r:embed"),
                b"hlinkClick" => link = attr_val(&e, b"r:id").and_then(|k| links.get(&k).cloned()),
                b"extent" => {
                    for (v, key) in size.iter_mut().zip([b"cx", b"cy"]) {
                        *v = attr_val(&e, key)
                            .ok_or("Missing picture extent")?
                            .parse::<u64>()
                            .map_err(|_| "Invalid picture extent")?
                            as f32
                            / 9525.;
                    }
                }
                b"docPr" | b"cNvPr" if alt_text.is_empty() => {
                    alt_text = attr_val(&e, b"descr")
                        .or_else(|| attr_val(&e, b"name"))
                        .unwrap_or_default()
                }
                _ => {}
            },
            Event::End(e) if e.local_name().as_ref() == b"wrapPolygon" => polygon = false,
            Event::End(e) if e.local_name().as_ref() == b"drawing" => break,
            Event::Eof => return Err("Incomplete drawing".into()),
            _ => {}
        }
    }
    let Some(url) = relationship_id.and_then(|k| images.get(&k)) else {
        return Ok(None);
    };
    let anchor = if let Some(e) = anchor {
        let flag = |key: &[u8], default| {
            attr_val(&e, key).map_or(default, |v| matches!(v.as_str(), "1" | "true" | "on"))
        };
        let value = |key: &[u8]| {
            attr_val(&e, key).map_or(Ok(0), |s| {
                s.parse::<u32>().map_err(|_| "Invalid picture anchor value")
            })
        };
        let simple = if flag(b"simplePos", false) {
            Some(simple.ok_or("Missing simple picture position")?)
        } else {
            None
        };
        Some(PictureAnchor {
            simple,
            contour,
            contour_edited,
            horizontal: horizontal.ok_or("Missing horizontal picture anchor")?,
            vertical: vertical.ok_or("Missing vertical picture anchor")?,
            wrap,
            wrap_side,
            layer: value(b"relativeHeight")?,
            behind: flag(b"behindDoc", false),
            allow_overlap: flag(b"allowOverlap", true),
            layout_in_cell: flag(b"layoutInCell", true),
            distances: [
                value(b"distL")?,
                value(b"distT")?,
                value(b"distR")?,
                value(b"distB")?,
            ],
        })
    } else {
        None
    };
    let picture = Picture {
        image: ImageBlock {
            id: Uuid::new_v4(),
            url: url.to_string(),
            alt_text,
            width: Some(size[0]),
            height: Some(size[1]),
            alignment: Default::default(),
        },
        crop,
        anchor,
    };
    picture.validate()?;
    Ok(Some(TextRun {
        picture: Some(Box::new(picture)),
        link,
        ..TextRun::plain(OBJECT)
    }))
}

fn read_text_content(reader: &mut Reader<&[u8]>, end: &[u8]) -> Result<String, String> {
    let mut buf = Vec::new();
    let mut out = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Text(t)) => {
                out.push_str(&t.decode().map_err(|e| e.to_string())?);
            }
            Ok(Event::CData(t)) => out.push_str(&t.decode().map_err(|e| e.to_string())?),
            Ok(Event::GeneralRef(reference)) => {
                let encoded = format!("&{};", reference.decode().map_err(|e| e.to_string())?);
                out.push_str(&quick_xml::escape::unescape(&encoded).map_err(|e| e.to_string())?);
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == end => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml text: {e}")),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn run_property_enabled(element: &BytesStart) -> bool {
    !attr_val(element, b"val").is_some_and(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "none"
        )
    })
}

// Fixed layout distributes the unused width among the unspecified tracks.
// Materialize these widths only in the exported grid. Some readers collapse
// a missing gridCol width even when the cell itself has a preferred width.
fn export_grid(widths: &[f32], columns: usize, sizing: Sizing) -> Vec<u32> {
    let mut grid: Vec<_> = widths
        .iter()
        .take(columns)
        .map(|&w| {
            if w.is_finite() {
                (w * 15.).round() as u32
            } else {
                0
            }
        })
        .collect();
    grid.resize(columns, 0);
    if let Sizing {
        width: Some(TableWidth::Twips(total)),
        layout: Some(TableLayout::Fixed),
    } = sizing
    {
        let mut room = grid.iter().fold(total, |n, &w| n.saturating_sub(w));
        let mut missing = grid.iter().filter(|&&w| w == 0).count() as u32;
        if room >= missing {
            for width in grid.iter_mut().filter(|w| **w == 0) {
                *width = room / missing;
                room -= *width;
                missing -= 1;
            }
        }
    }
    grid
}

fn parse_table(
    reader: &mut Reader<&[u8]>,
    numbering: &NumberingDefinitions,
    images: &ImageLinks,
    links: &HashMap<String, String>,
    context: &mut ImportContext,
) -> Result<Block, String> {
    let mut buf = Vec::new();
    let mut rows: Vec<TableRow> = Vec::new();
    let mut column_widths = Vec::new();
    let mut sizing = Sizing::default();
    let mut merges: HashMap<usize, (usize, usize, u32)> = HashMap::new();
    let mut look = table_styles::Look::default();
    let mut borders = Default::default();
    let mut table_padding = [Some(0.), Some(5.4), Some(0.), Some(5.4)];
    let mut in_grid = false;
    let mut columns = 0;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e))
                if matches!(
                    e.local_name().as_ref(),
                    b"tblStyle" | b"tblLook" | b"tblStyleRowBandSize" | b"tblStyleColBandSize"
                ) =>
            {
                look.read(&e)
            }
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == b"tblW" => {
                sizing.width = Some(match attr_val(&e, b"type").as_deref() {
                    Some("auto") => TableWidth::Auto,
                    Some("nil") => TableWidth::Nil,
                    Some("pct") => {
                        TableWidth::Percent50(measure(&e, b"w", table_percent)?.unwrap_or(0))
                    }
                    Some("dxa") | None => TableWidth::Twips(measure(&e, b"w", twips)?.unwrap_or(0)),
                    Some(other) => return Err(format!("Invalid DOCX table width type {other}")),
                });
            }
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == b"tblLayout" => {
                sizing.layout = Some(match attr_val(&e, b"type").as_deref() {
                    Some("fixed") => TableLayout::Fixed,
                    Some("autofit") | None => TableLayout::Autofit,
                    Some(other) => return Err(format!("Invalid DOCX table layout {other}")),
                });
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"tblBorders" => {
                borders = borders::read(reader, e.name())?;
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"tblCellMar" => {
                table_padding = read_cell_padding(reader, b"tblCellMar", table_padding)?;
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"tr" => {
                let (mut row, parsed) = parse_row(reader, numbering, images, links, context)?;
                let row_index = rows.len();
                let mut next_merges = HashMap::new();
                let mut column = row.grid_before as usize;
                for mut parsed_cell in parsed {
                    if let Some(layout) = &mut parsed_cell.cell.layout {
                        for (side, inherited) in layout.padding.iter_mut().zip(table_padding) {
                            *side = side.or(inherited);
                        }
                    }
                    let span = parsed_cell.cell.col_span;
                    if parsed_cell.vertical_merge.as_deref() == Some("continue") {
                        let Some(&(anchor_row, anchor_cell, anchor_span)) = merges.get(&column)
                        else {
                            return Err(format!(
                                "DOCX row {} column {}: orphan vertical merge",
                                row_index + 1,
                                column + 1
                            ));
                        };
                        if anchor_span != span {
                            return Err(format!(
                                "DOCX row {} column {}: inconsistent vertical merge span",
                                row_index + 1,
                                column + 1
                            ));
                        }
                        if parsed_cell.cell.blocks.iter().any(|b| !matches!(b, Block::Paragraph(p) if p.runs.iter().all(|r|r.text.is_empty()))) {
                            return Err(format!("DOCX row {} column {}: vertical continuation contains content",row_index+1,column+1));
                        }
                        let owner = &mut rows[anchor_row].cells[anchor_cell];
                        if let Some(layout) = parsed_cell.cell.layout
                            && !layout.borders.is_empty()
                        {
                            owner
                                .layout
                                .get_or_insert_default()
                                .continuation_borders
                                .insert(owner.row_span, layout.borders);
                        }
                        owner.row_span += 1;
                        next_merges.insert(column, (anchor_row, anchor_cell, span));
                    } else {
                        if parsed_cell.vertical_merge.as_deref() == Some("restart") {
                            next_merges.insert(column, (row_index, row.cells.len(), span));
                        }
                        row.cells.push(parsed_cell.cell);
                    }
                    column += span as usize;
                    if column > syntra_doc_engine::writer::table::MAX_COLUMNS {
                        return Err("DOCX table has too many grid columns".into());
                    }
                }
                columns = columns.max(column + row.grid_after as usize);
                merges = next_merges;
                rows.push(row);
            }
            // Historical grids and margins do not describe the current table.
            Ok(Event::Start(e))
                if matches!(e.local_name().as_ref(), b"tblGridChange" | b"tblPrChange") =>
            {
                reader
                    .read_to_end(e.name())
                    .map_err(|e| format!("xml parse table grid change: {e}"))?;
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"tblGrid" => in_grid = true,
            Ok(Event::End(e)) if e.local_name().as_ref() == b"tblGrid" => in_grid = false,
            Ok(Event::Start(e) | Event::Empty(e))
                if in_grid && e.local_name().as_ref() == b"gridCol" =>
            {
                if column_widths.len() >= syntra_doc_engine::writer::table::MAX_COLUMNS {
                    return Err("DOCX table has too many grid columns".into());
                }
                let width = measure(&e, b"w", twips)?.unwrap_or(0);
                column_widths.push(width as f32 / 15.);
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"tbl" => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse table: {e}")),
            _ => {}
        }
        buf.clear();
    }
    column_widths.resize(column_widths.len().max(columns), 0.);
    let mut table = Table {
        id: Uuid::new_v4(),
        rows,
        column_widths,
        sizing,
        borders,
    };
    look.apply(&mut table, &context.styles.tables)?;
    Ok(Block::Table(table))
}

fn parse_row(
    reader: &mut Reader<&[u8]>,
    numbering: &NumberingDefinitions,
    images: &ImageLinks,
    links: &HashMap<String, String>,
    context: &mut ImportContext,
) -> Result<(TableRow, Vec<ImportedCell>), String> {
    let mut row = TableRow::default();
    let mut buf = Vec::new();
    let mut cells = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                b"tc" => cells.push(parse_cell(reader, numbering, images, links, context)?),
                b"trPr" => row_properties(reader, &mut row)?,
                _ => {}
            },
            Ok(Event::End(e)) if e.local_name().as_ref() == b"tr" => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse row: {e}")),
            _ => {}
        }
        buf.clear();
    }
    Ok((row, cells))
}

fn grid_number(e: &BytesStart, minimum: u32) -> Result<u32, String> {
    attr_val(e, b"val")
        .and_then(|n| n.parse().ok())
        .filter(|n| (minimum..=syntra_doc_engine::writer::table::MAX_SPAN).contains(n))
        .ok_or_else(|| {
            format!(
                "Invalid DOCX {}",
                String::from_utf8_lossy(e.local_name().as_ref())
            )
        })
}

fn text_flow(value: Option<&str>) -> Result<TextFlow, String> {
    Ok(match value {
        Some("lrTb" | "tb") => TextFlow::Horizontal,
        Some("tbRl" | "rl") => TextFlow::VerticalRl,
        Some("btLr" | "lr") => TextFlow::BottomUp,
        Some("lrTbV" | "tbV") => TextFlow::HorizontalRotated,
        Some("tbRlV" | "rlV") => TextFlow::VerticalRlRotated,
        Some("tbLrV" | "lrV") => TextFlow::VerticalLrRotated,
        _ => return Err("Missing or invalid DOCX textDirection".into()),
    })
}

fn write_margins(xml: &mut String, tag: &str, padding: [Option<f32>; 4]) {
    use std::fmt::Write;
    write!(xml, "<w:{tag}>").unwrap();
    let [top, right, bottom, left] = padding;
    for (name, value) in ["top", "left", "bottom", "right"]
        .into_iter()
        .zip([top, left, bottom, right])
    {
        if let Some(value) = value.filter(|v| v.is_finite()) {
            xml.push_str(&format!(
                "<w:{name} w:w=\"{}\" w:type=\"dxa\"/>",
                (value.clamp(0., 1000.) * 20.).round() as u32
            ));
        }
    }
    write!(xml, "</w:{tag}>").unwrap();
}

fn write_text_flow(xml: &mut String, flow: Option<TextFlow>) {
    use std::fmt::Write;
    let Some(flow) = flow else { return };
    let value = match flow {
        TextFlow::Horizontal => "lrTb",
        TextFlow::VerticalRl => "tbRl",
        TextFlow::BottomUp => "btLr",
        TextFlow::HorizontalRotated => "lrTbV",
        TextFlow::VerticalRlRotated => "tbRlV",
        TextFlow::VerticalLrRotated => "tbLrV",
    };
    write!(xml, r#"<w:textDirection w:val="{value}"/>"#).unwrap();
}

fn row_properties(reader: &mut Reader<&[u8]>, row: &mut TableRow) -> Result<(), String> {
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) if e.local_name().as_ref() == b"trPrChange" => {
                reader.read_to_end(e.name()).map_err(|e| e.to_string())?;
            }
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                b"gridBefore" => row.grid_before = grid_number(&e, 0)?,
                b"gridAfter" => row.grid_after = grid_number(&e, 0)?,
                b"cantSplit" => row.keep_together = run_property_enabled(&e),
                b"trHeight" => {
                    let rule = attr_val(&e, b"hRule");
                    row.height = match rule.as_deref() {
                        Some("auto") => None,
                        Some("exact" | "atLeast") | None => {
                            measure(&e, b"val", twips)?.map(|twips| RowHeight {
                                twips,
                                exact: rule.as_deref() == Some("exact"),
                            })
                        }
                        _ => return Err("Invalid DOCX row height rule".into()),
                    };
                }
                b"tblHeader" => row.repeat_header = run_property_enabled(&e),
                _ => {}
            },
            Event::End(e) if e.local_name().as_ref() == b"trPr" => return Ok(()),
            Event::Eof => return Err("Incomplete DOCX row properties".into()),
            _ => {}
        }
    }
}

struct ImportedCell {
    cell: TableCell,
    vertical_merge: Option<String>,
}

fn read_cell_padding(
    reader: &mut Reader<&[u8]>,
    end: &[u8],
    mut padding: [Option<f32>; 4],
) -> Result<[Option<f32>; 4], String> {
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) => {
                let index = match e.local_name().as_ref() {
                    b"top" => Some(0),
                    b"right" | b"end" => Some(1),
                    b"bottom" => Some(2),
                    b"left" | b"start" => Some(3),
                    _ => None,
                };
                if let Some(index) = index
                    && attr_val(&e, b"type").as_deref().unwrap_or("dxa") == "dxa"
                    && let Some(value) = measure(&e, b"w", twips)?.filter(|v| *v <= 20000)
                {
                    padding[index] = Some(value as f32 / 20.);
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == end => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(padding)
}

fn parse_cell(
    reader: &mut Reader<&[u8]>,
    numbering: &NumberingDefinitions,
    images: &ImageLinks,
    links: &HashMap<String, String>,
    context: &mut ImportContext,
) -> Result<ImportedCell, String> {
    let mut buf = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let mut pending_list = None;
    let mut col_span = 1;
    let mut vertical_merge = None;
    let mut background_color = None;
    let mut layout = TableCellLayout::default();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e))
                if matches!(e.local_name().as_ref(), b"bookmarkStart" | b"bookmarkEnd") =>
            {
                context.comments.between(&e)?;
            }
            Ok(Event::Start(e)) => {
                let n = e.local_name().as_ref().to_vec();
                if n == b"tcPr" {
                    loop {
                        match reader.read_event() {
                            Ok(Event::Start(property))
                                if property.local_name().as_ref() == b"tcBorders" =>
                            {
                                layout.borders = borders::read(reader, property.name())?;
                            }
                            Ok(Event::Empty(property))
                                if property.local_name().as_ref() == b"tcMar" => {}
                            Ok(Event::Start(property))
                                if property.local_name().as_ref() == b"tcPrChange" =>
                            {
                                reader
                                    .read_to_end(property.name())
                                    .map_err(|e| e.to_string())?;
                            }
                            Ok(Event::Start(property)) | Ok(Event::Empty(property)) => {
                                match property.local_name().as_ref() {
                                    b"tcMar" => {
                                        layout.padding =
                                            read_cell_padding(reader, b"tcMar", layout.padding)?;
                                    }
                                    b"textDirection" => {
                                        layout.text_flow = Some(text_flow(
                                            attr_val(&property, b"val").as_deref(),
                                        )?);
                                    }
                                    b"vAlign" => {
                                        layout.vertical_alignment =
                                            match attr_val(&property, b"val").as_deref() {
                                                Some("center") => CellVerticalAlignment::Center,
                                                Some("bottom") => CellVerticalAlignment::Bottom,
                                                _ => CellVerticalAlignment::Top,
                                            };
                                    }
                                    b"gridSpan" => {
                                        col_span = grid_number(&property, 1)?;
                                    }
                                    b"vMerge" => {
                                        let merge = attr_val(&property, b"val")
                                            .unwrap_or_else(|| "continue".into());
                                        if !matches!(merge.as_str(), "continue" | "restart") {
                                            return Err("Invalid DOCX vertical merge".into());
                                        }
                                        vertical_merge = Some(merge);
                                    }
                                    b"shd" => {
                                        background_color = attr_val(&property, b"fill")
                                            .filter(|value| valid_hex_color(value))
                                            .map(|value| format!("#{value}"))
                                    }
                                    _ => {}
                                }
                            }
                            Ok(Event::End(property))
                                if property.local_name().as_ref() == b"tcPr" =>
                            {
                                break;
                            }
                            Ok(Event::Eof) => break,
                            Err(error) => {
                                return Err(format!("xml parse cell properties: {error}"));
                            }
                            _ => {}
                        }
                    }
                } else if n == b"p" && context.note_story {
                    notes::paragraph(reader, images, links, context, &mut blocks)?;
                } else if n == b"p" {
                    append_paragraph(
                        parse_paragraph(reader, images, links, context, true)?,
                        numbering,
                        &mut pending_list,
                        &mut blocks,
                        context,
                    );
                } else if n == b"tbl" {
                    flush_pending_list(&mut pending_list, &mut blocks);
                    blocks.push(parse_table(reader, numbering, images, links, context)?);
                }
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == b"p" => {
                flush_pending_list(&mut pending_list, &mut blocks);
                blocks.push(Block::Paragraph(empty_paragraph(Some(
                    &mut context.comments,
                ))));
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"tc" => break,
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("xml parse cell: {e}")),
            _ => {}
        }
        buf.clear();
    }
    flush_pending_list(&mut pending_list, &mut blocks);
    Ok(ImportedCell {
        cell: TableCell {
            blocks,
            col_span,
            row_span: 1,
            background_color,
            layout: Some(layout),
        },
        vertical_merge,
    })
}

fn attr_val(e: &BytesStart, key: &[u8]) -> Option<String> {
    for a in e.attributes().with_checks(false).flatten() {
        let local = key.rsplit(|byte| *byte == b':').next().unwrap_or(key);
        if a.key.local_name().as_ref() == local {
            return quick_xml::escape::unescape(std::str::from_utf8(&a.value).ok()?)
                .ok()
                .map(|value| value.into_owned());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_fills_only_resolvable_fixed_grid_tracks() {
        let fixed = Sizing {
            width: Some(TableWidth::Twips(4201)),
            layout: Some(TableLayout::Fixed),
        };
        assert_eq!(export_grid(&[80., 0.], 3, fixed), [1200, 1500, 1501]);
        assert_eq!(export_grid(&[300.], 2, fixed), [4500, 0]);
        assert_eq!(
            export_grid(
                &[80.],
                2,
                Sizing {
                    layout: Some(TableLayout::Autofit),
                    ..fixed
                }
            ),
            [1200, 0]
        );
        assert_eq!(
            export_grid(
                &[80.],
                2,
                Sizing {
                    width: Some(TableWidth::Percent50(4201)),
                    ..fixed
                }
            ),
            [1200, 0]
        );
        assert_eq!(export_grid(&[80., 40.], 2, fixed), [1200, 600]);
    }
    use syntra_doc_engine::writer::{List, ListItem, Paragraph, TextRun, WriterDocument};

    #[test]
    fn test_docx_generation() {
        let mut doc = WriterDocument::new("Test".into());
        doc.add_paragraph("Hello World");
        let bytes = writer_to_docx(&doc).unwrap();
        assert!(bytes.len() > 100);
        // Verify it starts with the ZIP magic bytes
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_docx_with_formatting() {
        let mut doc = WriterDocument::new("Formatted".into());
        doc.add_heading("Title", 1);
        doc.add_paragraph("Normal paragraph");
        let bytes = writer_to_docx(&doc).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn embedded_image_is_packaged_and_round_trips() {
        const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        let data_url = format!("data:image/png;base64,{PNG}");
        let mut doc = WriterDocument::new("Image document".into());
        doc.body.push(Block::Image(ImageBlock {
            id: Uuid::new_v4(),
            url: data_url.clone(),
            alt_text: "A tiny pixel".into(),
            width: Some(32.0),
            height: Some(16.0),
            alignment: Default::default(),
        }));

        let bytes = writer_to_docx(&doc).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut media = Vec::new();
        archive
            .by_name("word/media/image1.png")
            .unwrap()
            .read_to_end(&mut media)
            .unwrap();
        assert_eq!(media, BASE64.decode(PNG).unwrap());
        let mut relationships = String::new();
        archive
            .by_name("word/_rels/document.xml.rels")
            .unwrap()
            .read_to_string(&mut relationships)
            .unwrap();
        assert!(relationships.contains("relationships/image"));
        drop(archive);

        let imported = docx_to_writer(&bytes).unwrap();
        let image = imported
            .body
            .iter()
            .find_map(|block| match block {
                Block::Paragraph(p) => p
                    .runs
                    .iter()
                    .find_map(|r| r.picture.as_ref().map(|p| &p.image)),
                _ => None,
            })
            .expect("embedded image should be restored");
        assert_eq!(image.url, data_url);
        assert_eq!(image.alt_text, "A tiny pixel");
        assert_eq!(image.width, Some(32.0));
        assert_eq!(image.height, Some(16.0));
    }

    #[test]
    fn tracked_writer_changes_use_inline_standard_revisions_without_duplicating_text() {
        use syntra_doc_engine::writer::track_text_changes;
        let mut doc = WriterDocument::new("Two paragraphs".into());
        doc.add_heading("Alpha", 1).add_paragraph("Beta");
        let initial = serde_json::to_value(doc).unwrap();
        let mut edited = initial.clone();
        edited["body"][0]["runs"][0]["text"] = serde_json::json!("Al中pha");
        edited["body"][1]["runs"][0]["text"] = serde_json::json!("Bet");
        track_text_changes(&initial, &mut edited, Some("A & B"));
        let bytes = writer_to_docx(&serde_json::from_value(edited).unwrap()).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        let paragraphs = xml
            .split("<w:p>")
            .skip(1)
            .map(|p| p.split("</w:p>").next().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(paragraphs.len(), 2);
        assert!(paragraphs[0].contains(">Al</w:t></w:r><w:ins "));
        assert!(paragraphs[0].contains("w:author=\"A &amp; B\""));
        assert!(
            paragraphs[0]
                .contains(">中</w:t></w:r></w:ins><w:r><w:t xml:space=\"preserve\">pha</w:t>")
        );
        assert!(paragraphs[1].contains(">Bet</w:t></w:r><w:del "));
        assert!(paragraphs[1].ends_with(">a</w:delText></w:r></w:del>"));
    }

    #[test]
    fn professional_layout_parts_are_packaged_and_imported() {
        let mut doc = WriterDocument::new("Professional".into());
        doc.add_heading("Overview", 1).add_paragraph("Body");
        doc.professional.first_section.header = Some("Confidential".into());
        doc.professional.first_section.footer = Some(
            syntra_doc_engine::writer::RunningText::with_page_number("Quarterly report  "),
        );

        doc.professional.table_of_contents = true;
        let Block::Paragraph(body) = &mut doc.body[1] else {
            panic!()
        };
        body.runs.push(
            syntra_doc_engine::writer::DocumentNote::plain(
                syntra_doc_engine::writer::NoteKind::Footnote,
                1,
                "Supporting detail",
            )
            .into_run(),
        );
        doc.professional
            .mail_merge_fields
            .push(syntra_doc_engine::writer::MailMergeField {
                name: "CustomerName".into(),
                block_index: 1,
                default_value: Some("Customer".into()),
            });

        let bytes = writer_to_docx(&doc).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).unwrap();
        for part in ["word/header1.xml", "word/footer1.xml", "word/footnotes.xml"] {
            assert!(archive.by_name(part).is_ok(), "missing {part}");
        }
        let mut document_xml = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut document_xml)
            .unwrap();
        assert!(document_xml.contains("MERGEFIELD CustomerName"));
        assert!(document_xml.contains("TOC"));
        drop(archive);

        let imported = docx_to_writer(&bytes).unwrap();
        let first = &imported.professional.first_section;
        assert_eq!(
            first.header.as_ref().unwrap().paragraphs[0].runs,
            doc.professional
                .first_section
                .header
                .as_ref()
                .unwrap()
                .paragraphs[0]
                .runs
        );
        assert_eq!(
            first.footer.as_ref().unwrap().paragraphs[0].runs,
            doc.professional
                .first_section
                .footer
                .as_ref()
                .unwrap()
                .paragraphs[0]
                .runs
        );

        assert!(imported.professional.table_of_contents);
        assert_eq!(imported.notes()[0].text(), "Supporting detail");
    }

    #[test]
    fn test_docx_bold_text() {
        let mut doc = WriterDocument::new("Bold Test".into());
        doc.body
            .push(Block::Paragraph(syntra_doc_engine::writer::Paragraph {
                id: uuid::Uuid::new_v4(),
                runs: vec![TextRun {
                    text: "Bold text".into(),
                    bold: true,
                    ..Default::default()
                }],
                alignment: Default::default(),
                spacing: Default::default(),
            }));
        let bytes = writer_to_docx(&doc).unwrap();
        assert!(bytes.len() > 100);
        assert_eq!(&bytes[0..2], b"PK");
    }

    #[test]
    fn test_docx_contains_document_xml() {
        let mut doc = WriterDocument::new("Content Check".into());
        doc.add_paragraph("Some text content");
        let bytes = writer_to_docx(&doc).unwrap();

        // Read the ZIP and verify it contains the expected files
        let reader = std::io::Cursor::new(&bytes);
        let mut archive = zip::ZipArchive::new(reader).unwrap();
        let expected_files = [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
        ];
        for name in expected_files {
            assert!(
                archive.by_name(name).is_ok(),
                "Missing expected file: {}",
                name
            );
        }

        // Verify document.xml contains our text
        let mut doc_xml = String::new();
        std::io::Read::read_to_string(
            &mut archive.by_name("word/document.xml").unwrap(),
            &mut doc_xml,
        )
        .unwrap();
        assert!(doc_xml.contains("Some text content"));
    }

    #[test]
    fn test_escape_xml() {
        assert_eq!(escape_xml("<script>"), "&lt;script&gt;");
        assert_eq!(escape_xml("a & b"), "a &amp; b");
        assert_eq!(escape_xml("\"hello\""), "&quot;hello&quot;");
    }

    #[test]
    fn test_docx_round_trip() {
        let mut doc = WriterDocument::new("Round Trip".into());
        doc.add_heading("Hello", 1);
        doc.add_paragraph("World text content");
        let bytes = writer_to_docx(&doc).unwrap();

        let imported = docx_to_writer(&bytes).unwrap();
        assert_eq!(imported.body.len(), doc.body.len());

        match &imported.body[0] {
            Block::Heading(h) => {
                assert_eq!(h.level, 1);
                assert_eq!(h.runs[0].text, "Hello");
            }
            _ => panic!("expected heading"),
        }
        match &imported.body[1] {
            Block::Paragraph(p) => {
                assert_eq!(p.runs[0].text, "World text content");
            }
            _ => panic!("expected paragraph"),
        }
    }

    #[test]
    fn test_docx_import_from_export() {
        let mut doc = WriterDocument::new("Fixture".into());
        doc.add_paragraph("First paragraph");
        doc.add_paragraph("Second paragraph");
        let bytes = writer_to_docx(&doc).unwrap();

        let imported = docx_to_writer(&bytes).unwrap();
        assert_eq!(imported.body.len(), 2);
        let text = imported.to_plain_text();
        assert!(text.contains("First paragraph"));
        assert!(text.contains("Second paragraph"));
    }

    #[test]
    fn test_docx_bold_round_trip() {
        let mut doc = WriterDocument::new("Bold Round Trip".into());
        doc.body.push(Block::Paragraph(Paragraph {
            id: uuid::Uuid::new_v4(),
            runs: vec![TextRun {
                text: "Bold text".into(),
                bold: true,
                ..Default::default()
            }],
            alignment: Default::default(),
            spacing: Default::default(),
        }));
        let bytes = writer_to_docx(&doc).unwrap();
        let imported = docx_to_writer(&bytes).unwrap();

        match &imported.body[0] {
            Block::Paragraph(p) => {
                assert_eq!(p.runs[0].text, "Bold text");
                assert!(p.runs[0].bold);
            }
            _ => panic!("expected paragraph"),
        }
    }

    #[test]
    fn test_docx_ordered_and_unordered_lists_round_trip() {
        let mut doc = WriterDocument::new("Lists".into());
        doc.body.push(Block::List(List {
            id: Uuid::new_v4(),
            ordered: false,
            items: vec![
                ListItem {
                    layout: None,
                    runs: vec![TextRun::plain("Bullet one")],
                    children: vec![ListItem {
                        layout: None,
                        runs: vec![TextRun::plain("Nested bullet")],
                        children: vec![ListItem {
                            layout: None,
                            runs: vec![TextRun::plain("Deep bullet")],
                            children: Vec::new(),
                        }],
                    }],
                },
                ListItem {
                    layout: None,
                    runs: vec![TextRun::plain("Bullet two")],
                    children: Vec::new(),
                },
            ],
        }));
        doc.add_paragraph("Between lists");
        doc.body.push(Block::List(List {
            id: Uuid::new_v4(),
            ordered: true,
            items: vec![
                ListItem {
                    layout: None,
                    runs: vec![TextRun::plain("First")],
                    children: Vec::new(),
                },
                ListItem {
                    layout: None,
                    runs: vec![TextRun::plain("Second")],
                    children: Vec::new(),
                },
            ],
        }));

        let bytes = writer_to_docx(&doc).unwrap();
        let imported = docx_to_writer(&bytes).unwrap();
        assert_eq!(imported.body.len(), 3);

        let Block::List(bullets) = &imported.body[0] else {
            panic!("expected unordered list");
        };
        assert!(!bullets.ordered);
        assert_eq!(bullets.items.len(), 2);
        assert_eq!(bullets.items[0].runs[0].text, "Bullet one");
        assert_eq!(bullets.items[0].children.len(), 1);
        assert_eq!(bullets.items[0].children[0].runs[0].text, "Nested bullet");
        assert_eq!(
            bullets.items[0].children[0].children[0].runs[0].text,
            "Deep bullet"
        );

        let Block::List(numbers) = &imported.body[2] else {
            panic!("expected ordered list");
        };
        assert!(numbers.ordered);
        assert_eq!(numbers.items.len(), 2);
        assert_eq!(numbers.items[1].runs[0].text, "Second");
    }

    #[test]
    fn numbering_defines_every_ooxml_list_level() {
        let xml = numbering_xml(&[]);
        for level in 0..=8 {
            assert!(xml.contains(&format!(r#"w:ilvl="{level}""#)));
        }
    }
}
