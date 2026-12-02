use super::{
    DocumentRevision, ParagraphRevision, RevisionKind, extract_run_text, replace_writer_runs,
};
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

/// Interleave the accepted text with its deletions and insertions. A legacy
/// insertion without a character offset can only be placed when its text
/// occurs exactly once in this paragraph.
pub fn revision_text_parts<'a>(
    text: &'a str,
    revisions: &[&'a DocumentRevision],
) -> Vec<(&'a str, Option<&'a DocumentRevision>)> {
    let boundaries = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect::<Vec<_>>();
    let mut positioned = Vec::new();
    for &revision in revisions {
        if revision.paragraph.is_some() || revision.text.is_empty() {
            continue;
        }
        let offset = match revision.offset {
            Some(offset) => offset,
            None if revision.kind == RevisionKind::Delete => boundaries.len() - 1,
            None => {
                let mut matches = text.match_indices(&revision.text);
                let Some((byte, _)) = matches.next() else {
                    continue;
                };
                if matches.next().is_some() {
                    continue;
                }
                text[..byte].chars().count()
            }
        };
        if let Some(&byte) = boundaries.get(offset) {
            positioned.push((byte, revision));
        }
    }
    positioned.sort_by_key(|(byte, revision)| (*byte, revision.kind == RevisionKind::Insert));
    let mut parts = Vec::new();
    let mut cursor = 0;
    for (byte, revision) in positioned {
        if byte < cursor {
            continue;
        }
        if revision.kind == RevisionKind::Insert && !text[byte..].starts_with(&revision.text) {
            continue;
        }
        if cursor < byte {
            parts.push((&text[cursor..byte], None));
        }
        parts.push((revision.text.as_str(), Some(revision)));
        cursor = byte
            + if revision.kind == RevisionKind::Insert {
                revision.text.len()
            } else {
                0
            };
    }
    if cursor < text.len() {
        parts.push((&text[cursor..], None));
    }
    parts
}

#[derive(Default)]
struct MarkedText {
    pieces: Vec<DocumentRevision>,
    next_offset: usize,
}

impl MarkedText {
    fn append(&mut self, mark: &DocumentRevision, offset: usize, ch: char) {
        let contiguous = self.next_offset == offset;
        self.next_offset = offset + usize::from(mark.kind == RevisionKind::Insert);
        if let Some(last) = self.pieces.last_mut()
            && contiguous
            && last.id == mark.id
            && last.kind == mark.kind
        {
            last.text.push(ch);
            return;
        }
        let mut piece = mark.clone();
        piece.offset = Some(offset);
        piece.text = ch.to_string();
        self.pieces.push(piece);
    }
}

fn new_mark(kind: RevisionKind, block_index: usize, author: &str) -> DocumentRevision {
    DocumentRevision {
        id: Uuid::new_v4(),
        author: author.into(),
        timestamp: chrono::Utc::now(),
        block_index,
        offset: None,
        paragraph: None,
        kind,
        text: String::new(),
    }
}

fn changed_paragraph(
    before: &str,
    after: &str,
    parts: Vec<(&str, Option<&DocumentRevision>)>,
    author: Option<&str>,
    block_index: usize,
) -> Vec<DocumentRevision> {
    let old: Vec<_> = before.chars().collect();
    let new: Vec<_> = after.chars().collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let end = old.len() - suffix;
    let insert = new_mark(
        RevisionKind::Insert,
        block_index,
        author.unwrap_or_default(),
    );
    let delete = DocumentRevision {
        id: Uuid::new_v4(),
        kind: RevisionKind::Delete,
        ..insert.clone()
    };
    let mut out = MarkedText::default();
    let mut old_i = 0;
    let mut new_i = 0;
    let mut inserted = false;
    let add_new = |out: &mut MarkedText, new_i: &mut usize| {
        for &ch in &new[start..new.len() - suffix] {
            if author.is_some() {
                out.append(&insert, *new_i, ch);
            }
            *new_i += 1;
        }
    };
    for (part, mark) in parts {
        for ch in part.chars() {
            if let Some(deletion) = mark.filter(|r| r.kind == RevisionKind::Delete) {
                out.append(deletion, new_i, ch);
                continue;
            }
            if old_i == end && !inserted {
                add_new(&mut out, &mut new_i);
                inserted = true;
            }
            if (start..end).contains(&old_i) {
                // Removing a pending insertion cancels that part of the insertion.
                if mark.is_none() && author.is_some() {
                    out.append(&delete, new_i, ch);
                }
            } else {
                if let Some(mark) = mark {
                    out.append(mark, new_i, ch);
                }
                new_i += 1;
            }
            old_i += 1;
        }
    }
    if !inserted {
        add_new(&mut out, &mut new_i);
    }
    for mark in &mut out.pieces {
        mark.block_index = block_index;
    }
    out.pieces
}

/// Track edits to text-bearing body blocks by their stable identities. Even
/// with tracking switched off, previously recorded ranges follow later edits.
pub fn track_text_changes(base: &Value, next: &mut Value, author: Option<&str>) {
    let previous = base
        .pointer("/professional/revisions")
        .and_then(Value::as_array);
    if author.is_none() && previous.is_none_or(Vec::is_empty) {
        return;
    }
    let (Some(old), Some(new)) = (base["body"].as_array(), next["body"].as_array()) else {
        return;
    };
    let old_ids: HashMap<_, _> = old
        .iter()
        .enumerate()
        .filter_map(|(i, b)| Some((b["id"].as_str()?, i)))
        .collect();
    let new_ids: std::collections::HashSet<_> =
        new.iter().filter_map(|b| b["id"].as_str()).collect();
    let mut by_block = HashMap::<usize, Vec<DocumentRevision>>::new();
    let mut removed_at = HashMap::<usize, Vec<DocumentRevision>>::new();
    for value in previous.into_iter().flatten() {
        let Ok(mark) = serde_json::from_value::<DocumentRevision>(value.clone()) else {
            return;
        };
        if matches!(mark.paragraph, Some(ParagraphRevision::Deleted(_))) {
            removed_at.entry(mark.block_index).or_default().push(mark);
        } else {
            by_block.entry(mark.block_index).or_default().push(mark);
        }
    }
    let mut output = Vec::new();
    let mut positions = vec![None; old.len()];
    for (index, block) in new.iter().enumerate() {
        let old_index = match block["id"].as_str() {
            Some(id) => old_ids.get(id).copied().or_else(|| {
                // A whole-surface replacement can generate a fresh identity
                // for an existing paragraph at the same position.
                old.get(index)
                    .filter(|old| {
                        old["runs"].is_array()
                            && block["runs"].is_array()
                            && old["id"].as_str().is_some_and(|key| !new_ids.contains(key))
                    })
                    .map(|_| index)
            }),
            None => (index < old.len()).then_some(index),
        };
        if let Some(position) = old_index.and_then(|i| positions.get_mut(i)) {
            *position = Some(index);
        }
        let mut prior = old_index
            .and_then(|i| by_block.remove(&i))
            .unwrap_or_default();
        let previous_runs = old_index
            .and_then(|i| old.get(i))
            .and_then(|b| b["runs"].as_array());
        let next_runs = block["runs"].as_array();
        if old_index.is_none()
            && next_runs.is_some()
            && let Some(author) = author
        {
            let mut paragraph = new_mark(RevisionKind::Insert, index, author);
            paragraph.paragraph = Some(ParagraphRevision::Inserted);
            prior.push(paragraph);
        }
        for mark in &mut prior {
            mark.block_index = index;
        }
        if next_runs != previous_runs
            && let Some(runs) = next_runs
        {
            let before = previous_runs
                .map(|runs| extract_run_text(runs))
                .unwrap_or_default();
            let after = extract_run_text(runs);
            if before != after {
                let parts = revision_text_parts(&before, &prior.iter().collect::<Vec<_>>());
                // Some legacy records contain an entire former document with
                // no usable character address. Preserve their native metadata
                // without inventing a location or duplicating visible text.
                let placed = parts
                    .iter()
                    .filter_map(|(_, mark)| mark.map(|mark| mark.id))
                    .collect::<std::collections::HashSet<_>>();
                output.extend(changed_paragraph(&before, &after, parts, author, index));
                prior.retain(|mark| {
                    mark.paragraph.is_some()
                        || (mark.offset.is_none() && !placed.contains(&mark.id))
                });
            }
        }
        output.extend(prior);
    }
    // Keep removed paragraphs in their original relative order at the next
    // surviving block, including after the final paragraph.
    let mut destination = new.len();
    let mut destinations = vec![new.len(); old.len()];
    for (i, &position) in positions.iter().enumerate().rev() {
        destination = position.unwrap_or(destination);
        destinations[i] = destination;
    }
    for (old_i, block) in old.iter().enumerate() {
        let index = destinations[old_i];
        output.extend(
            removed_at
                .remove(&old_i)
                .into_iter()
                .flatten()
                .map(|mut mark| {
                    mark.block_index = index;
                    mark
                }),
        );
        if positions[old_i].is_none()
            && let Some(author) = author
            && let Some(runs) = block["runs"].as_array()
        {
            let prior = by_block.remove(&old_i).unwrap_or_default();
            if prior
                .iter()
                .any(|mark| matches!(mark.paragraph, Some(ParagraphRevision::Inserted)))
            {
                continue;
            }
            let text = extract_run_text(runs);
            let original = revision_text_parts(&text, &prior.iter().collect::<Vec<_>>())
                .into_iter()
                .filter(|(_, mark)| mark.is_none_or(|mark| mark.kind == RevisionKind::Delete))
                .map(|(part, _)| part)
                .collect::<String>();
            let mut removed = block.clone();
            if original != text {
                removed["runs"] = Value::Array(replace_writer_runs(runs, &original));
            }
            let mut mark = new_mark(RevisionKind::Delete, index, author);
            mark.paragraph = Some(ParagraphRevision::Deleted(removed));
            output.push(mark);
        }
    }
    output.extend(
        removed_at
            .remove(&old.len())
            .into_iter()
            .flatten()
            .map(|mut mark| {
                mark.block_index = new.len();
                mark
            }),
    );
    if (!output.is_empty() || previous.is_some_and(|values| !values.is_empty()))
        && let Some(object) = next.as_object_mut()
    {
        let properties = object
            .entry("professional")
            .or_insert_with(|| serde_json::json!({}));
        if let Some(properties) = properties.as_object_mut() {
            properties.insert("revisions".into(), serde_json::json!(output));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edit(base: &Value, text: &str, author: Option<&str>) -> Value {
        let mut next = base.clone();
        next["body"][0]["runs"][0]["text"] = json!(text);
        track_text_changes(base, &mut next, author);
        next
    }

    fn reviewed(doc: &Value, accept: bool) -> String {
        let marks: Vec<DocumentRevision> =
            serde_json::from_value(doc["professional"]["revisions"].clone()).unwrap();
        let current = doc["body"][0]["runs"][0]["text"].as_str().unwrap();
        revision_text_parts(current, &marks.iter().collect::<Vec<_>>())
            .into_iter()
            .filter(|(_, mark)| mark.is_none_or(|r| accept == (r.kind == RevisionKind::Insert)))
            .map(|(text, _)| text)
            .collect()
    }

    #[test]
    fn repeated_insert_delete_and_replace_preserve_both_review_views() {
        let initial = json!({"body":[{"id":"block","runs":[{"text":"甲🙂树abc"}]}]});
        let mut doc = initial;
        for text in [
            "甲🙂树ab",
            "甲🙂树a",
            "甲🙂Z树a",
            "甲🙂Z1树a",
            "甲🙂1树a",
            "甲木1树a",
            "K",
        ] {
            doc = edit(&doc, text, Some("editor"));
            assert_eq!(reviewed(&doc, true), text);
            assert_eq!(reviewed(&doc, false), "甲🙂树abc");
        }
    }

    #[test]
    fn editing_without_tracking_rebases_an_existing_insert_and_keeps_the_untracked_edit() {
        let initial = json!({"body":[{"id":"block","runs":[{"text":"a"}]}]});
        let doc = edit(&initial, "aXY", Some("editor"));
        let doc = edit(&doc, "aX_Y", None);
        assert_eq!(reviewed(&doc, true), "aX_Y");
        assert_eq!(reviewed(&doc, false), "a_");
    }

    #[test]
    fn legacy_revisions_read_without_offsets_and_never_duplicate_body_text() {
        let mut raw = json!({"id":Uuid::new_v4(),"author":"old","timestamp":"2026-10-01T10:00:00Z",
            "block_index":0,"kind":"Insert","text":"whole\nold document"});
        let malformed_history: DocumentRevision = serde_json::from_value(raw.clone()).unwrap();
        let parts = revision_text_parts("whole", &[&malformed_history]);
        assert_eq!(
            parts.iter().map(|(piece, _)| *piece).collect::<String>(),
            "whole"
        );
        assert!(parts[0].1.is_none());
        raw["text"] = json!("o");
        let placeable: DocumentRevision = serde_json::from_value(raw).unwrap();
        assert_eq!(
            revision_text_parts("whole", &[&placeable])[1]
                .1
                .unwrap()
                .kind,
            RevisionKind::Insert
        );
    }

    #[test]
    fn removed_paragraphs_keep_their_original_text_and_follow_the_next_surviving_block() {
        let para =
            |id: &str, text: &str| json!({"id":id,"type":"Paragraph","runs":[{"text":text}]});
        let initial = json!({"body":[para("a","Al"),para("b","Beta"),para("c","End")]});
        let edited = edit(&initial, "Alpha", Some("A"));
        let mut replaced = edited.clone();
        replaced["body"] = json!([para("new", "Start"), para("b", "Beta"), para("c", "End")]);
        track_text_changes(&edited, &mut replaced, Some("B"));
        let mut moved = replaced.clone();
        moved["body"].as_array_mut().unwrap().remove(0);
        track_text_changes(&replaced, &mut moved, Some("B"));
        let marks: Vec<DocumentRevision> =
            serde_json::from_value(moved["professional"]["revisions"].clone()).unwrap();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].block_index, 0);
        let Some(ParagraphRevision::Deleted(original)) = &marks[0].paragraph else {
            panic!("expected removed paragraph")
        };
        assert_eq!(original["runs"][0]["text"], "Al");
    }
}
