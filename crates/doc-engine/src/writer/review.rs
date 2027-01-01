//! Resolve revisions against a single immutable set of paragraph addresses.
//! A review is one editor mutation and must never track its own changes.
use super::*;
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    Accept,
    Reject,
}

/// Resolve all changes, or all fragments with the given revision identity.
/// A stale selection or an invalid range leaves the caller's document intact.
pub fn review_changes(
    base: &Value,
    selected: Option<Uuid>,
    decision: ReviewDecision,
) -> Result<Value, String> {
    review_owned(base.clone(), selected, decision)
}

fn review_owned(
    mut next: Value,
    selected: Option<Uuid>,
    decision: ReviewDecision,
) -> Result<Value, String> {
    let Some(raw) = next.pointer_mut("/professional/revisions") else {
        return if selected.is_none() {
            Ok(next)
        } else {
            Err(STALE.into())
        };
    };
    if raw.as_array().is_some_and(Vec::is_empty) && selected.is_none() {
        return Ok(next);
    }
    let marks: Vec<DocumentRevision> =
        serde_json::from_value(raw.take()).map_err(|e| e.to_string())?;
    if selected.is_some_and(|id| !marks.iter().any(|m| m.id == id)) {
        return Err(STALE.into());
    }
    let structural = marks
        .iter()
        .any(|m| m.paragraph.is_some() && selected.is_none_or(|id| m.id == id));
    let comments = AnchoredRanges::read(&next)?;
    let body = next
        .get_mut("body")
        .and_then(Value::as_array_mut)
        .ok_or(STALE)?;
    let (review, positions) = apply_body(body, marks, selected, decision, comments)?;
    let size = body.len();
    let properties = &mut next["professional"];
    for (group, field) in [
        ("sections", "start_block"),
        ("mail_merge_fields", "block_index"),
    ] {
        if let Some(items) = properties.get_mut(group).and_then(Value::as_array_mut) {
            for item in items {
                let index = item[field].as_u64().ok_or(STALE)? as usize;
                let to = *positions.get(index).ok_or(STALE)?;
                if to >= size {
                    return Err("Review would detach a document reference".into());
                }
                item[field] = json!(to);
            }
        }
    }
    if !review.split_formats.is_empty()
        && let Some(formats) = properties
            .get_mut("paragraph_formats")
            .and_then(Value::as_array_mut)
    {
        for i in 0..formats.len() {
            let Some(id) = formats[i]["block_id"]
                .as_str()
                .and_then(|s| s.parse::<Uuid>().ok())
            else {
                continue;
            };
            if let Some(ids) = review.split_formats.get(&id) {
                for next_id in ids {
                    let mut format = formats[i].clone();
                    format["block_id"] = json!(next_id);
                    formats.push(format);
                }
            }
        }
    }
    properties["revisions"] = json!(review.pending);
    if structural {
        refresh_numbering(&mut next)?;
    }
    review.comments.write(&mut next);
    Ok(next)
}

/// Apply the same block and section relocation to every text exporter.
/// Move only the body and its addressing metadata through the review engine.
pub fn reviewed_document(
    mut doc: crate::writer::WriterDocument,
    decision: ReviewDecision,
) -> Result<crate::writer::WriterDocument, String> {
    if !doc.professional.revisions.is_empty() {
        let mut view = review_owned(
            json!({"body":doc.body, "professional":doc.professional}),
            None,
            decision,
        )?;
        doc.body = serde_json::from_value(view["body"].take()).map_err(|e| e.to_string())?;
        doc.professional =
            serde_json::from_value(view["professional"].take()).map_err(|e| e.to_string())?;
    }
    Ok(doc)
}

fn apply_body(
    body: &mut Vec<Value>,
    marks: Vec<DocumentRevision>,
    selected: Option<Uuid>,
    decision: ReviewDecision,
    comments: AnchoredRanges,
) -> Result<(Review, Vec<usize>), String> {
    let mut review = Review {
        selected,
        decision,
        groups: HashMap::new(),
        pending: Vec::new(),
        joins: Vec::new(),
        split_formats: HashMap::new(),
        comments,
    };
    for mark in marks {
        let key = Address {
            block: mark.block_index,
            path: mark.path.clone(),
        };
        review.groups.entry(key).or_default().push(mark);
    }
    let positions = review.sequence(body, Container::Body, Container::Body)?;
    if !review.groups.is_empty() {
        return Err(STALE.into());
    }
    Ok((review, positions))
}

const STALE: &str = "The tracked change no longer matches the document";

struct Review {
    selected: Option<Uuid>,
    decision: ReviewDecision,
    groups: HashMap<Address, Vec<DocumentRevision>>,
    pending: Vec<DocumentRevision>,
    joins: Vec<(Address, usize)>,
    split_formats: HashMap<Uuid, Vec<Uuid>>,
    comments: AnchoredRanges,
}

impl Review {
    fn selected(&self, m: &DocumentRevision) -> bool {
        self.selected.is_none_or(|id| id == m.id)
    }

    fn keep(&mut self, m: &DocumentRevision, at: &Address, offset: Option<usize>) {
        let mut mark = m.clone();
        at.place(&mut mark);
        mark.offset = offset;
        self.pending.push(mark);
    }

    fn sequence(
        &mut self,
        nodes: &mut Vec<Value>,
        from: Container<'_>,
        to: Container<'_>,
    ) -> Result<Vec<usize>, String> {
        let len = nodes.len();
        let mut positions = Vec::with_capacity(len);
        let start = self.joins.len();
        let pending = self.pending.len();
        for (i, node) in std::mem::take(nodes)
            .into_iter()
            .map(Some)
            .chain([None])
            .enumerate()
        {
            let before = from.at(i);
            let marks = self.groups.remove(&before).unwrap_or_default();
            for m in &marks {
                if let Some(ParagraphRevision::Deleted(original)) = &m.paragraph {
                    if !self.selected(m) {
                        self.keep(m, &to.at(nodes.len()), m.offset);
                    } else if self.decision == ReviewDecision::Reject {
                        if !original["runs"].is_array() {
                            return Err(STALE.into());
                        }
                        nodes.push(original.clone());
                    }
                }
            }
            let Some(mut node) = node else {
                if marks
                    .iter()
                    .any(|m| !matches!(m.paragraph, Some(ParagraphRevision::Deleted(_))))
                {
                    return Err(STALE.into());
                }
                break;
            };
            let removed = self.decision == ReviewDecision::Reject
                && marks.iter().any(|m| {
                    self.selected(m) && matches!(m.paragraph, Some(ParagraphRevision::Inserted))
                });
            let index = nodes.len();
            positions.push(index);
            let after = to.at(index);
            let checkpoint = self.pending.len();
            let joins = self.joins.len();
            self.descend(&mut node, &before, &after)?;
            if removed {
                // Rejecting a whole inserted list item removes its descendants too.
                self.pending.truncate(checkpoint);
                self.joins.truncate(joins);
                continue;
            }
            let inline: Vec<_> = marks.iter().filter(|m| m.paragraph.is_none()).collect();
            let selected = inline.iter().any(|m| self.selected(m));
            if !inline.is_empty() && (selected || !self.comments.is_empty()) {
                let runs = node["runs"].as_array().ok_or(STALE)?;
                let text = extract_run_text(runs);
                let parts = revision_text_parts(&text, &inline);
                if parts.iter().filter(|(_, m)| m.is_some()).count() != inline.len() {
                    return Err(STALE.into());
                }
                self.comments.review(&node, &parts, |m| {
                    self.selected.is_none_or(|id| id == m.id).then_some(
                        (m.kind == RevisionKind::Delete)
                            == (self.decision == ReviewDecision::Accept),
                    )
                });
                let restored = rebuild_runs(runs, parts, |m, offset| {
                    if self.selected(m) {
                        return self.decision == ReviewDecision::Reject;
                    }
                    self.keep(m, &after, Some(offset));
                    false
                });
                if selected && self.decision == ReviewDecision::Reject {
                    node["runs"] = Value::Array(restored);
                }
            } else {
                for mark in inline {
                    self.keep(mark, &after, mark.offset);
                }
            }
            // While another change in this paragraph is pending its offsets
            // still refer to the single stream, including embedded run breaks.
            if self.pending.len() == checkpoint
                && matches!(node["type"].as_str(), Some("Paragraph" | "Heading"))
                && !marks
                    .iter()
                    .any(|m| matches!(m.paragraph, Some(ParagraphRevision::Separator)))
                && array(&node, "runs").iter().any(|r| {
                    r["text"]
                        .as_str()
                        .is_some_and(|s| s.contains(['\u{b}', '\u{c}']))
                })
            {
                self.expand_breaks(node, nodes)?;
                continue;
            }
            nodes.push(node);
            for m in &marks {
                match m.paragraph {
                    Some(ParagraphRevision::Separator) => {
                        let n = extract_run_text(array(nodes.last().unwrap(), "runs"))
                            .chars()
                            .count();
                        if !self.selected(m) {
                            self.keep(m, &after, Some(n));
                        } else if (m.kind == RevisionKind::Delete)
                            == (self.decision == ReviewDecision::Accept)
                        {
                            self.joins.push((after.clone(), n));
                        }
                    }
                    Some(ParagraphRevision::Inserted) if !self.selected(m) => {
                        self.keep(m, &after, m.offset)
                    }
                    _ => {}
                }
            }
        }
        if !matches!(from, Container::List(_)) && self.joins.len() > start {
            reflow(
                nodes,
                to,
                self.joins.drain(start..).collect(),
                &mut self.pending[pending..],
                &mut self.comments,
                &mut positions,
            )?;
        }
        Ok(positions)
    }

    fn expand_breaks(&mut self, node: Value, nodes: &mut Vec<Value>) -> Result<(), String> {
        use crate::writer::{Block, split_run_breaks};
        let mut template: Block = serde_json::from_value(node).map_err(|_| STALE)?;
        let (original, runs) = match &mut template {
            Block::Paragraph(p) => (p.id, std::mem::take(&mut p.runs)),
            Block::Heading(h) => (h.id, std::mem::take(&mut h.runs)),
            _ => return Err(STALE.into()),
        };
        let mut first = true;
        let blocks = split_run_breaks(runs, |runs| {
            let id = if std::mem::take(&mut first) {
                original
            } else {
                let id = Uuid::new_v4();
                self.split_formats.entry(original).or_default().push(id);
                id
            };
            let mut next = template.clone();
            match &mut next {
                Block::Paragraph(p) => {
                    p.id = id;
                    p.runs = runs;
                }
                Block::Heading(h) => {
                    h.id = id;
                    h.runs = runs;
                }
                _ => unreachable!(),
            }
            next
        });
        let mut ranges = Vec::new();
        let mut position = 0;
        for block in blocks {
            if !self.comments.is_empty() {
                let fragment = match &block {
                    Block::Paragraph(p) => Some((p.id, &p.runs)),
                    Block::Heading(h) => Some((h.id, &h.runs)),
                    _ => None,
                };
                if let Some((id, runs)) = fragment {
                    let end = position + runs.iter().map(|r| r.text.chars().count()).sum::<usize>();
                    ranges.push((id, position, end));
                    position = end;
                } else {
                    position += 1;
                }
            }
            nodes.push(json!(block));
        }
        self.comments.split(original, &ranges);
        Ok(())
    }

    fn descend(&mut self, node: &mut Value, from: &Address, to: &Address) -> Result<(), String> {
        if let Some(runs) = node.get_mut("runs").and_then(Value::as_array_mut) {
            for run in runs {
                if let Some((kind, id)) = note_key(&run["note"]) {
                    let story = Container::Note(kind, id);
                    self.sequence(
                        run["note"]["blocks"].as_array_mut().ok_or(STALE)?,
                        story,
                        story,
                    )?;
                }
            }
        }
        for field in ["items", "children"] {
            if let Some(items) = node.get_mut(field).and_then(Value::as_array_mut) {
                self.sequence(items, Container::List(from), Container::List(to))?;
            }
        }
        if node["type"] == "Blockquote" {
            self.sequence(
                node["blocks"].as_array_mut().ok_or(STALE)?,
                Container::Quote(from),
                Container::Quote(to),
            )?;
        }
        if node["type"] == "Table" {
            for (row, tr) in node["rows"]
                .as_array_mut()
                .ok_or(STALE)?
                .iter_mut()
                .enumerate()
            {
                for (cell, tc) in tr["cells"]
                    .as_array_mut()
                    .ok_or(STALE)?
                    .iter_mut()
                    .enumerate()
                {
                    self.sequence(
                        tc["blocks"].as_array_mut().ok_or(STALE)?,
                        Container::Cell(from, row, cell),
                        Container::Cell(to, row, cell),
                    )?;
                }
            }
        }
        Ok(())
    }
}

// A chain of paragraph deletions can produce one very long run stream.
// Segment it once, after the last join. Nested cells and quotes reflow separately.
fn join_graphemes(nodes: &mut [Value]) {
    for node in nodes {
        if let Some(runs) = node.get_mut("runs").and_then(Value::as_array_mut) {
            crate::writer::graphemes::join_json_runs(runs);
        }
        for field in ["items", "children"] {
            if let Some(items) = node.get_mut(field).and_then(Value::as_array_mut) {
                join_graphemes(items);
            }
        }
    }
}

// Word attaches a break to the paragraph on its left. Body paragraphs and
// numbered items share a physical sequence. Each cell and quote has its own.
fn reflow(
    blocks: &mut Vec<Value>,
    container: Container<'_>,
    joins: HashMap<Address, usize>,
    pending: &mut [DocumentRevision],
    comments: &mut AnchoredRanges,
    positions: &mut [usize],
) -> Result<(), String> {
    let list_roots = joins
        .keys()
        .filter_map(|address| {
            let mut root = address.clone();
            while matches!(root.path.last(), Some(RevisionPathStep::ListItem { .. })) {
                root.path.pop();
            }
            (root != *address).then_some(root)
        })
        .collect::<HashSet<_>>();
    let mut targets = HashMap::new();
    let mut shifts = Vec::with_capacity(blocks.len() + 1);
    let mut join = None;
    for (index, mut block) in std::mem::take(blocks).into_iter().enumerate() {
        let before = container.at(index);
        // A table owns its cell terminators and cannot absorb or be absorbed
        // by a neighboring text paragraph, even if its mark is tracked.
        if block["type"] == "Table" {
            join = None;
        }
        let first = blocks.len() - usize::from(join.is_some());
        shifts.push(first);
        if block["type"] != "List" || (join.is_none() && !list_roots.contains(&before)) {
            let (after, prefix) = if let Some(left) = join.take() {
                merge_into_last(blocks, left, &mut block, comments)?
            } else {
                blocks.push(block);
                (container.at(first), 0)
            };
            join = joins.get(&before).map(|n| (after.clone(), prefix + n));
            targets.insert(before, (after, prefix));
            continue;
        }

        let items = block["items"].as_array_mut().ok_or(STALE)?;
        let mut flat = Vec::new();
        flatten_list(std::mem::take(items), &before, &mut flat)?;
        let root = container.at(blocks.len());
        let mut last = root.clone();
        let mut shell = Some(block);
        for (address, mut item) in flat {
            let (after, prefix) = if let Some(left) = join.take() {
                merge_into_last(blocks, left, &mut item, comments)?
            } else {
                // The first item can join the preceding plain paragraph. Only
                // emit the list wrapper if a numbered paragraph survives.
                if let Some(list) = shell.take() {
                    blocks.push(list);
                }
                let depth = address.path.len().min(last.path.len() + 1);
                last.path.truncate(depth - 1);
                let list = blocks.last_mut().ok_or(STALE)?;
                let mut target = list["items"].as_array_mut().ok_or(STALE)?;
                for _ in root.path.len()..last.path.len() {
                    target = target.last_mut().ok_or(STALE)?["children"]
                        .as_array_mut()
                        .ok_or(STALE)?;
                }
                let index = target.len();
                last.path.push(RevisionPathStep::ListItem { index });
                target.push(item);
                (last.clone(), 0)
            };
            join = joins.get(&address).map(|n| (after.clone(), prefix + n));
            targets.insert(address, (after, prefix));
        }
        targets.insert(before, (root, 0));
    }
    if join.is_some() && !matches!(container, Container::Cell(..)) {
        return Err("Cannot join without a following paragraph".into());
    }
    join_graphemes(blocks);
    // A trailing whole-paragraph deletion is anchored one past the end.
    targets.insert(container.at(shifts.len()), (container.at(blocks.len()), 0));
    shifts.push(blocks.len());
    for pos in positions {
        *pos = shifts[*pos];
    }
    for mark in pending {
        let mut src = Address {
            block: mark.block_index,
            path: mark.path.clone(),
        };
        // Table and quote descendants have already been reviewed locally.
        // Rebase the outer block while keeping their resolved path suffix.
        let (dest, prefix) = loop {
            if let Some(dest) = targets.get(&src) {
                break dest;
            }
            src.path.pop().ok_or(STALE)?;
        };
        if mark.path.len() == src.path.len() {
            dest.place(mark);
            if let Some(offset) = &mut mark.offset {
                *offset = offset.checked_add(*prefix).ok_or(STALE)?;
            }
        } else {
            mark.block_index = dest.block;
            mark.path
                .splice(..src.path.len(), dest.path.iter().cloned());
        }
    }
    Ok(())
}

fn merge_into_last(
    blocks: &mut [Value],
    (dest, prefix): (Address, usize),
    right: &mut Value,
    comments: &mut AnchoredRanges,
) -> Result<(Address, usize), String> {
    let mut left = blocks.last_mut().ok_or(STALE)?;
    if left["type"] == "List" {
        left = left["items"]
            .as_array_mut()
            .and_then(|v| v.last_mut())
            .ok_or(STALE)?;
        while !array(left, "children").is_empty() {
            left = left["children"]
                .as_array_mut()
                .and_then(|v| v.last_mut())
                .ok_or(STALE)?;
        }
    }
    comments.join(left, right, prefix);
    let runs = right
        .get_mut("runs")
        .and_then(Value::as_array_mut)
        .ok_or(STALE)?;
    left.get_mut("runs")
        .and_then(Value::as_array_mut)
        .ok_or(STALE)?
        .append(runs);
    Ok((dest, prefix))
}

fn flatten_list(
    items: Vec<Value>,
    parent: &Address,
    out: &mut Vec<(Address, Value)>,
) -> Result<(), String> {
    for (index, mut item) in items.into_iter().enumerate() {
        let address = parent.child(RevisionPathStep::ListItem { index });
        let children = std::mem::take(item["children"].as_array_mut().ok_or(STALE)?);
        out.push((address.clone(), item));
        flatten_list(children, &address, out)?;
    }
    Ok(())
}

// Recount only after all joins and restorations have settled. Never infer
// a counter from a rendered label or reset it at a list wrapper boundary.
fn refresh_numbering(doc: &mut Value) -> Result<(), String> {
    use crate::writer::{ListCounters, ListLevel, ListPosition};
    use serde::Deserialize;
    let Some(series) = doc.pointer("/professional/list_series") else {
        return Ok(());
    };
    let series = Vec::<Vec<ListLevel>>::deserialize(series).map_err(|e| e.to_string())?;
    let mut counters = HashMap::<usize, ListCounters>::new();
    let mut advance = |layout: &mut Value| -> Result<(), String> {
        let Some(position) = layout.get("numbering") else {
            return Ok(());
        };
        let pos = ListPosition::deserialize(position).map_err(|e| e.to_string())?;
        let levels = series.get(pos.series).ok_or(STALE)?;
        let label = counters.entry(pos.series).or_default().advance(
            levels,
            pos.level,
            layout["label_language"].as_str(),
            |_, _| {},
        );
        let format = layout
            .get_mut("format")
            .and_then(Value::as_object_mut)
            .ok_or(STALE)?;
        format.insert("numbering_label".into(), json!(label));
        Ok(())
    };
    fn visit(
        node: &mut Value,
        advance: &mut impl FnMut(&mut Value) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Some(layout) = node.get_mut("layout") {
            advance(layout)?;
        }
        for field in ["items", "children", "rows", "cells", "blocks"] {
            if let Some(children) = node.get_mut(field).and_then(Value::as_array_mut) {
                for child in children {
                    visit(child, advance)?;
                }
            }
        }
        Ok(())
    }
    for block in doc["body"].as_array_mut().ok_or(STALE)? {
        visit(block, &mut advance)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ReviewDecision::{Accept, Reject};

    fn paragraph(text: &str) -> Value {
        json!({"type":"Paragraph", "id":Uuid::new_v4(),"runs":[{"text":text}]})
    }

    fn revisions(value: &Value) -> Vec<DocumentRevision> {
        serde_json::from_value(value["professional"]["revisions"].clone()).unwrap()
    }

    #[test]
    fn single_review_rebases_unicode_replacement_and_preserves_deleted_style() {
        let old = json!({"body":[{"type":"Paragraph","id":"x",
            "runs":[{"text":"🙂"},{"text":"旧词","bold":true},{"text":"!"}]}]});
        let mut draft = old.clone();
        draft["body"][0]["runs"][1] = json!({"text":"新","italic":true});
        track_text_changes(&old, &mut draft, Some("Alex"));
        let changes = revisions(&draft);
        assert_eq!(changes.len(), 2);
        let del = changes
            .iter()
            .find(|m| m.kind == RevisionKind::Delete)
            .unwrap()
            .id;
        let partial = review_changes(&draft, Some(del), Reject).unwrap();
        let original = review_changes(&partial, None, Reject).unwrap();
        let runs = array(&original["body"][0], "runs");
        assert_eq!(extract_run_text(runs), "🙂旧词!");
        assert!(
            runs.iter()
                .any(|r| r["text"] == "旧词" && r["bold"] == true)
        );
        let inserts = revisions(&partial);
        assert_eq!(inserts.len(), 1);
        assert_eq!(inserts[0].offset, Some(3));
        let final_doc = review_changes(&partial, Some(inserts[0].id), Accept).unwrap();
        assert_eq!(
            extract_run_text(array(&final_doc["body"][0], "runs")),
            "🙂旧词新!"
        );
        assert!(revisions(&final_doc).is_empty());
        assert!(review_changes(&partial, Some(del), Accept).is_err());
        draft["professional"]["revisions"][0]["offset"] = json!(99);
        assert!(review_changes(&draft, None, Reject).is_err());
    }

    #[test]
    fn whole_paragraph_review_moves_nested_marks_and_body_anchors() {
        let table = json!({"type":"Table","id":"t","rows":[{"cells":[{"blocks":[{
            "type":"Blockquote","id":"q","blocks":[{"type":"List","id":"list",
                "items":[{"runs":[{"text":"A"}],"children":[{"runs":[{"text":"B"}],"children":[]}]}]}]
        }]}]}]});
        let old = json!({"body":[paragraph("first"),table]});
        let mut draft = old.clone();
        draft["body"].as_array_mut().unwrap().remove(0);
        let child = "/body/0/rows/0/cells/0/blocks/0/blocks/0/items/0/children/0/runs/0/text";
        *draft.pointer_mut(child).unwrap() = json!("B+");
        track_text_changes(&old, &mut draft, Some("Alex"));
        draft["professional"]["mail_merge_fields"] = json!([{"block_index":0}]);
        let deletion = revisions(&draft)
            .into_iter()
            .find(|m| m.kind == RevisionKind::Delete)
            .unwrap();
        let partial = review_changes(&draft, Some(deletion.id), Reject).unwrap();
        let pending = revisions(&partial);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].block_index, 1);
        assert_eq!(
            partial["professional"]["mail_merge_fields"][0]["block_index"],
            1
        );
        let original = review_changes(&partial, None, Reject).unwrap();
        assert_eq!(original["body"], old["body"]);
        let mut added = old.clone();
        added["body"]
            .as_array_mut()
            .unwrap()
            .insert(1, paragraph("added"));
        track_text_changes(&old, &mut added, Some("Blair"));
        assert_eq!(
            review_changes(&added, None, Reject).unwrap()["body"],
            old["body"]
        );
    }

    #[test]
    fn paragraph_mark_decisions_rebase_changes_across_a_join() {
        for (kind, decision) in [("Delete", Accept), ("Insert", Reject)] {
            let split = Uuid::new_v4();
            let doc = json!({"body":[paragraph("甲🙂"),paragraph("Beta"),paragraph("End")],
                "professional":{"revisions":[
                {"id":split,"block_index":0,"offset":2,"paragraph":"Separator","kind":kind,"text":"","author":"A"},
                {"id":Uuid::new_v4(),"block_index":1,"offset":1,"text":"e","kind":"Insert","author":"B"}],
                "sections":[{"start_block":2}]}});
            let mut orphan = doc.clone();
            orphan["body"].as_array_mut().unwrap().truncate(1);
            orphan["professional"]["revisions"]
                .as_array_mut()
                .unwrap()
                .truncate(1);
            orphan["professional"]["sections"] = json!([]);
            assert!(review_changes(&orphan, Some(split), decision).is_err());
            let joined = review_changes(&doc, Some(split), decision).unwrap();
            assert_eq!(joined["professional"]["sections"][0]["start_block"], 1);
            let pending = revisions(&joined);
            assert_eq!((pending[0].block_index, pending[0].offset), (0, Some(3)));
            let final_doc = review_changes(&joined, None, Reject).unwrap();
            assert_eq!(
                extract_run_text(array(&final_doc["body"][0], "runs")),
                "甲🙂Bta"
            );
        }
    }
}
