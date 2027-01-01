//! Editor projection for offline hosts. The source model, object payloads and
//! run attributes remain in Rust. Clients send only changed paragraph windows.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glory_render::{
    RichBlock, RichBlockKind, RichDocument, RichMarks, RichRun, RichSnapshot, RichWindow,
};
use serde::Deserialize;
use syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;
use syntra_doc_engine::writer::*;
use uuid::Uuid;

use crate::{MAX_HTML_BYTES, PrintDocument, writer};

/// Render the editable source without accepting tracked changes or running
/// any external scripts. Identifiers are emitted only by this entry point.
pub fn render(model: &str) -> Result<PrintDocument, String> {
    let doc = parse(model)?;
    let page = writer::render_document(&doc, true)?;
    if page.html.len() > MAX_HTML_BYTES {
        return Err("Writer editor layout is too large".into());
    }
    Ok(page)
}

fn parse(model: &str) -> Result<WriterDocument, String> {
    if model.len() > MAX_DOCUMENT_CONTENT_BYTES {
        return Err("Writer model is too large".into());
    }
    serde_json::from_str(model).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    before: Vec<Uuid>,
    after: Vec<Line>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    id: Option<Uuid>,
    level: u8,
    runs: Vec<Span>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Span {
    owner: Option<Uuid>,
    index: Option<usize>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    object: bool,
    bold: Option<bool>,
    italic: Option<bool>,
}

fn paragraph(b: &Block) -> Option<(Uuid, u8, &[TextRun])> {
    match b {
        Block::Paragraph(p) => Some((p.id, 0, &p.runs)),
        Block::Heading(h) => Some((h.id, h.level, &h.runs)),
        _ => None,
    }
}

fn project(level: u8, runs: &[TextRun]) -> RichBlock {
    let kind = if level == 0 {
        RichBlockKind::Paragraph
    } else {
        RichBlockKind::Heading(level)
    };
    let mut text = Vec::new();
    for run in runs {
        let value = if run.is_object() {
            "\u{fffc}".into()
        } else {
            run.text.replace(['\n', '\r'], "\u{2028}")
        };
        text.push(RichRun {
            text: value,
            marks: RichMarks {
                bold: run.bold,
                italic: run.italic,
                ..Default::default()
            },
        });
    }
    if text.is_empty() {
        text.push(RichRun::default());
    }
    RichBlock { kind, runs: text }
}

fn document(blocks: &[Block]) -> Result<Arc<RichDocument>, String> {
    let mut text = Vec::new();
    for b in blocks {
        let (_, level, runs) = paragraph(b).ok_or("Selection crosses a protected block")?;
        text.push(project(level, runs));
    }
    RichDocument::new(text)
        .map(Arc::new)
        .map_err(|e| format!("Invalid Writer window: {e:?}"))
}

fn replace(old: &[Block], patch: Patch) -> Result<Vec<Block>, String> {
    if patch.after.is_empty() || patch.after.len() > glory_render::MAX_RICH_BLOCKS {
        return Err("Invalid replacement size".into());
    }
    let mut origins = HashMap::new();
    let mut objects = Vec::new();
    for (b, &expected) in old.iter().zip(&patch.before) {
        let (id, _, runs) = paragraph(b).ok_or("Selection crosses an object")?;
        if id != expected || origins.insert(id, (b, runs)).is_some() {
            return Err("Stale Writer selection".into());
        }
        for (i, r) in runs.iter().enumerate() {
            if r.is_object() {
                objects.push((id, i));
            }
        }
    }
    let mut objects = objects.into_iter();
    let mut seen = HashSet::new();
    let mut updated = Vec::new();
    let mut count = 0;
    let mut bytes = 0usize;
    for line in patch.after {
        let source = line.id.unwrap_or(patch.before[0]);
        let (base, _) = origins.get(&source).ok_or("Unknown paragraph")?;
        let id = if line.id.is_some() && seen.insert(source) {
            source
        } else {
            Uuid::new_v4()
        };
        let mut runs = Vec::new();
        for span in line.runs {
            count += 1;
            if count > glory_render::MAX_RICH_RUNS {
                return Err("Too many Writer runs".into());
            }
            let owner = span.owner.unwrap_or(source);
            let mut run = if let Some(i) = span.index {
                let template = origins
                    .get(&owner)
                    .and_then(|(_, runs)| runs.get(i))
                    .ok_or("Missing source run")?;
                if span.object != template.is_object() {
                    return Err("Invalid object token".into());
                }
                if span.object {
                    if objects.next() != Some((owner, i)) {
                        return Err("Objects cannot be duplicated or reordered".into());
                    }
                    runs.push(template.clone());
                    continue;
                }
                bytes += serde_json::to_vec(template)
                    .map_err(|e| e.to_string())?
                    .len();
                if bytes > MAX_DOCUMENT_CONTENT_BYTES {
                    return Err("Writer style budget exceeded".into());
                }
                let mut r = template.clone();
                r.text = span.text;
                r
            } else if span.object {
                return Err("Missing object token".into());
            } else {
                TextRun::plain(span.text)
            };
            if let Some(b) = span.bold {
                run.bold = b;
            }
            if let Some(i) = span.italic {
                run.italic = i;
            }
            runs.push(run);
        }
        if runs.is_empty() {
            runs.push(TextRun::default());
        }
        updated.push(if line.level == 0 {
            let (alignment, spacing) = match base {
                Block::Paragraph(p) => (p.alignment, p.spacing),
                _ => (Alignment::default(), Spacing::default()),
            };
            Block::Paragraph(Paragraph {
                id,
                alignment,
                spacing,
                runs,
            })
        } else {
            Block::Heading(Heading {
                id,
                level: line.level,
                runs,
            })
        });
    }
    if objects.next().is_some() {
        return Err("Selection would remove an embedded object".into());
    }
    let before = RichWindow::new(0, document(old)?).map_err(|e| format!("{e:?}"))?;
    let after = RichSnapshot {
        document: document(&updated)?,
        revision: 0,
        selection: Default::default(),
        composing: false,
    };
    // Use the canonical text diff to retain untouched Writer blocks by
    // identity, including attributes outside the editor's mark vocabulary.
    let Some(change) = before.edit(&after).map_err(|e| format!("{e:?}"))? else {
        return Ok(old.to_vec());
    };
    let range = change.removed();
    // An insertion next to identical text can shift the inferred boundary.
    // Never preserve a neighbor at the expense of an explicit source ID.
    if old[..range.start]
        .iter()
        .zip(&updated)
        .chain(
            old[range.end..]
                .iter()
                .zip(&updated[range.start + change.inserted().len()..]),
        )
        .any(|(left, right)| paragraph(left).unwrap().0 != paragraph(right).unwrap().0)
    {
        return Ok(updated);
    }
    let mut result = old[..range.start].to_vec();
    result.extend(
        updated
            .into_iter()
            .skip(range.start)
            .take(change.inserted().len()),
    );
    result.extend_from_slice(&old[range.end..]);
    let mut ids = HashSet::new();
    for block in &result {
        if !ids.insert(paragraph(block).unwrap().0) {
            return Err("Duplicate paragraph identity".into());
        }
    }
    Ok(result)
}

fn lists(items: &mut [ListItem], patches: &mut HashMap<Uuid, Patch>) -> Result<(), String> {
    for item in items {
        if let Some(layout) = &item.layout {
            let id = layout.format.block_id;
            if let Some(patch) = patches.remove(&id) {
                if patch.before.len() != 1 || patch.after.len() != 1 {
                    return Err("List structure changed".into());
                }
                let p = Paragraph {
                    id,
                    runs: std::mem::take(&mut item.runs),
                    alignment: Alignment::default(),
                    spacing: layout.spacing,
                };
                let changed = replace(&[Block::Paragraph(p)], patch)?;
                let Some(Block::Paragraph(p)) = changed.into_iter().next() else {
                    return Err("Invalid list edit".into());
                };
                item.runs = p.runs;
            }
        }
        lists(&mut item.children, patches)?;
    }
    Ok(())
}

fn visit(body: &mut Vec<Block>, patches: &mut HashMap<Uuid, Patch>) -> Result<(), String> {
    let mut index = 0;
    while index < body.len() && !patches.is_empty() {
        if let Some((id, _, _)) = paragraph(&body[index])
            && let Some(patch) = patches.remove(&id)
        {
            let end = index + patch.before.len();
            let updated = replace(body.get(index..end).ok_or("Missing Writer blocks")?, patch)?;
            let len = updated.len();
            body.splice(index..end, updated);
            index += len;
            continue;
        }
        match &mut body[index] {
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        visit(&mut cell.blocks, patches)?;
                    }
                }
            }
            Block::Blockquote(q) => visit(&mut q.blocks, patches)?,
            Block::List(l) => lists(&mut l.items, patches)?,
            _ => {}
        }
        index += 1;
    }
    Ok(())
}

/// Apply a batch of disjoint edits relative to the model used to render the
/// page. No partially edited document is returned on validation failure.
pub fn apply(model: &str, changes: &str) -> Result<String, String> {
    if changes.len() > MAX_DOCUMENT_CONTENT_BYTES {
        return Err("Writer changes are too large".into());
    }
    let mut doc = parse(model)?;
    let changes: Vec<Patch> = serde_json::from_str(changes).map_err(|e| e.to_string())?;
    let mut patches = HashMap::new();
    let mut ids = HashSet::new();
    for patch in changes {
        if patch.before.is_empty()
            || patch.before.len() > glory_render::MAX_RICH_BLOCKS
            || patch.before.iter().any(|id| !ids.insert(*id))
        {
            return Err("Invalid or overlapping Writer windows".into());
        }
        patches.insert(patch.before[0], patch);
    }
    visit(&mut doc.body, &mut patches)?;
    if !patches.is_empty() {
        return Err("Unknown Writer window".into());
    }
    let raw = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
    if raw.len() > MAX_DOCUMENT_CONTENT_BYTES {
        return Err("Document exceeds editing limit".into());
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn windows_preserve_runs_table_cells_and_page_breaks() {
        let mut doc = WriterDocument::new("Notes".into());
        doc.add_heading("Heading", 1).add_paragraph("Sample");
        let Block::Paragraph(p) = &mut doc.body[1] else {
            panic!()
        };
        p.runs[0].underline = true;
        p.runs[0].color = Some("ff0000".into());
        let id = p.id;
        doc.body.push(Block::PageBreak);
        let mut cell = WriterDocument::default();
        cell.add_paragraph("cell");
        let cell_id = paragraph(&cell.body[0]).unwrap().0;
        doc.body.push(Block::Table(Table {
            id: Uuid::new_v4(),
            rows: vec![TableRow {
                cells: vec![TableCell {
                    blocks: cell.body,
                    col_span: 1,
                    row_span: 1,
                    background_color: None,
                    layout: None,
                }],
                ..Default::default()
            }],
            column_widths: vec![90.],
            sizing: Default::default(),
            borders: Default::default(),
        }));
        let base = serde_json::to_string(&doc).unwrap();
        let page = render(&base).unwrap();
        assert!(page.html.contains(&format!("data-writer-id=\"{cell_id}\"")));
        assert!(page.html.contains("writer-surface-run"));
        let reader =
            crate::document_to_reader_html(&serde_json::to_value(&doc).unwrap(), "writer").unwrap();
        assert!(!reader.html.contains("data-writer-id="));
        let input = json!([
            {"before":[id],"after":[{"id":id,"level":2,"runs":[{"index":0,"text":"changed","bold":true}]}]},
            {"before":[cell_id],"after":[{"id":cell_id,"level":0,"runs":[{"index":0,"text":"单元格"}]}]}
        ]);
        let edited = parse(&apply(&base, &input.to_string()).unwrap()).unwrap();
        let Block::Heading(h) = &edited.body[1] else {
            panic!()
        };
        assert_eq!(h.level, 2);
        assert_eq!(h.id, id);
        assert!(h.runs[0].bold && h.runs[0].underline);
        assert_eq!(h.runs[0].color.as_deref(), Some("ff0000"));
        assert!(matches!(edited.body[2], Block::PageBreak));
        let Block::Table(table) = &edited.body[3] else {
            panic!()
        };
        assert_eq!(
            paragraph(&table.rows[0].cells[0].blocks[0]).unwrap().2[0].text,
            "单元格"
        );
        assert!(apply(&base, &json!([input[0], input[0]]).to_string()).is_err());
        assert!(
            apply(
                &base,
                &json!([{"before":[id,cell_id],"after":input[0]["after"]}]).to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn object_tokens_are_bound_to_the_original_run_and_can_only_appear_once() {
        let mut doc = WriterDocument::default();
        doc.add_paragraph("photo");
        let Block::Paragraph(p) = &mut doc.body[0] else {
            panic!()
        };
        let id = p.id;
        p.runs.push(TextRun {
            picture: Some(Box::new(Picture {
                image: ImageBlock {
                    id: Uuid::new_v4(),
                    url: "data:image/png;base64,AA==".into(),
                    alt_text: "photo".into(),
                    width: None,
                    height: None,
                    alignment: Alignment::Left,
                },
                anchor: None,
                crop: [0; 4],
            })),
            ..Default::default()
        });
        let base = serde_json::to_string(&doc).unwrap();
        let edit = |runs: serde_json::Value| {
            apply(
                &base,
                &json!([{"before":[id],"after":[{"id":id,"level":0,"runs":runs}]}]).to_string(),
            )
        };
        let token = json!({"object":true,"index":1});
        assert!(edit(json!([])).is_err());
        assert!(edit(json!([token, token])).is_err());
        assert!(edit(json!([{"object":true,"index":0}])).is_err());
        let edited = parse(&edit(json!([{"text":"new caption"},token])).unwrap()).unwrap();
        let (_, _, runs) = paragraph(&edited.body[0]).unwrap();
        assert_eq!(runs[1].picture.as_ref().unwrap().image.alt_text, "photo");
    }
}
