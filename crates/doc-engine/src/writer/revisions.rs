use super::{
    DocumentRevision, NoteKind, ParagraphRevision, RevisionKind, RevisionPathStep, TextRun,
    extract_run_text,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use uuid::Uuid;

#[path = "comments.rs"]
mod comments;
use comments::AnchoredRanges;

#[path = "review.rs"]
mod review;
pub use review::{ReviewDecision, review_changes, reviewed_document};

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
    fn append(
        &mut self,
        mark: &DocumentRevision,
        offset: usize,
        ch: char,
    ) -> &mut DocumentRevision {
        let contiguous = self.next_offset == offset;
        self.next_offset = offset + usize::from(mark.kind == RevisionKind::Insert);
        if !contiguous
            || self
                .pieces
                .last()
                .is_none_or(|last| last.id != mark.id || last.kind != mark.kind)
        {
            let mut piece = mark.clone();
            piece.offset = Some(offset);
            piece.text.clear();
            self.pieces.push(piece);
        }
        let piece = self.pieces.last_mut().expect("piece inserted above");
        piece.text.push(ch);
        piece
    }
}

fn new_mark(kind: RevisionKind, address: &Address, author: &str) -> DocumentRevision {
    DocumentRevision {
        id: Uuid::new_v4(),
        author: author.into(),
        timestamp: Some(chrono::Utc::now()),
        block_index: address.block,
        path: address.path.clone(),
        offset: None,
        paragraph: None,
        kind,
        text: String::new(),
        deleted_runs: Vec::new(),
    }
}

fn changed_paragraph(
    before: &str,
    before_runs: &[Value],
    after: &str,
    parts: &[(&str, Option<&DocumentRevision>)],
    author: Option<&str>,
    address: &Address,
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
    let insert = new_mark(RevisionKind::Insert, address, author.unwrap_or_default());
    let delete = DocumentRevision {
        id: Uuid::new_v4(),
        kind: RevisionKind::Delete,
        ..insert.clone()
    };
    let mut out = MarkedText::default();
    let mut old_i = 0;
    let mut new_i = 0;
    let mut inserted = false;
    let mut styles = before_runs.iter().enumerate().flat_map(|(index, run)| {
        run["text"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .map(move |_| index)
    });
    let mut last_deleted_style = None;
    let add_new = |out: &mut MarkedText, new_i: &mut usize| {
        for &ch in &new[start..new.len() - suffix] {
            if author.is_some() {
                out.append(&insert, *new_i, ch);
            }
            *new_i += 1;
        }
    };
    for (part, mark) in parts {
        if let Some(deletion) = mark.filter(|r| r.kind == RevisionKind::Delete) {
            let mut saved = deletion.clone();
            saved.offset = Some(new_i);
            out.pieces.push(saved);
            out.next_offset = new_i;
            continue;
        }
        for ch in part.chars() {
            let style = styles.next();
            if old_i == end && !inserted {
                add_new(&mut out, &mut new_i);
                inserted = true;
            }
            if (start..end).contains(&old_i) {
                // Removing a pending insertion cancels that part of the insertion.
                if mark.is_none() && author.is_some() {
                    let piece = out.append(&delete, new_i, ch);
                    if let Some(i) = style {
                        if last_deleted_style != style || piece.deleted_runs.is_empty() {
                            let mut run = serde_json::from_value::<TextRun>(before_runs[i].clone())
                                .unwrap_or_default();
                            run.text.clear();
                            piece.deleted_runs.push(run);
                        }
                        piece
                            .deleted_runs
                            .last_mut()
                            .expect("style created above")
                            .text
                            .push(ch);
                        last_deleted_style = style;
                    }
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
        address.place(mark);
    }
    out.pieces
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Address {
    block: usize,
    path: Vec<RevisionPathStep>,
}

impl Address {
    fn place(&self, mark: &mut DocumentRevision) {
        mark.block_index = self.block;
        mark.path.clone_from(&self.path);
    }

    fn child(&self, step: RevisionPathStep) -> Self {
        let mut address = self.clone();
        address.path.push(step);
        address
    }
}

#[derive(Clone, Copy)]
enum Container<'a> {
    Body,
    Note(NoteKind, u32),
    Cell(&'a Address, usize, usize),
    List(&'a Address),
    Quote(&'a Address),
}

impl Container<'_> {
    fn at(self, index: usize) -> Address {
        match self {
            Self::Note(kind, id) => Address {
                block: index,
                path: vec![RevisionPathStep::Note { kind, id }],
            },
            Self::Body => Address {
                block: index,
                path: Vec::new(),
            },
            Self::Cell(parent, row, cell) => parent.child(RevisionPathStep::TableCell {
                row,
                cell,
                block: index,
            }),
            Self::List(parent) => parent.child(RevisionPathStep::ListItem { index }),
            Self::Quote(parent) => parent.child(RevisionPathStep::Blockquote { block: index }),
        }
    }
}

fn array<'a>(node: &'a Value, field: &str) -> &'a [Value] {
    node[field].as_array().map_or(&[], Vec::as_slice)
}

#[derive(Clone, Copy)]
enum Siblings {
    Blocks,
    Items,
    Rows,
    Cells,
}

impl Siblings {
    fn ids(self, node: &Value) -> Vec<&str> {
        let mut ids = Vec::new();
        if let Some(id) = node["id"].as_str() {
            ids.push(id);
        }
        // Rows and cells have no IDs, but their surviving native blocks do.
        match self {
            Self::Rows => {
                for cell in array(node, "cells") {
                    ids.extend(
                        array(cell, "blocks")
                            .iter()
                            .filter_map(|block| block["id"].as_str()),
                    );
                }
            }
            Self::Cells => ids.extend(
                array(node, "blocks")
                    .iter()
                    .filter_map(|block| block["id"].as_str()),
            ),
            _ => {}
        }
        ids
    }

    fn compatible(self, old: &Value, new: &Value) -> bool {
        !matches!(self, Self::Blocks)
            || old["type"] == new["type"]
            || (old["runs"].is_array() && new["runs"].is_array())
    }
}

/// Stable block IDs survive editing and moving. Native list items have no ID:
/// match unchanged runs first, then align edits only between surviving anchors.
fn pair_siblings(old: &[Value], new: &[Value], kind: Siblings) -> Vec<Option<usize>> {
    let mut used = vec![false; old.len()];
    let mut paired = vec![None; new.len()];
    let mut by_id = HashMap::new();
    for (i, node) in old.iter().enumerate() {
        for id in kind.ids(node) {
            by_id.entry(id).or_insert(i);
        }
    }
    for (j, node) in new.iter().enumerate() {
        if let Some(i) = kind
            .ids(node)
            .into_iter()
            .filter_map(|id| by_id.get(id).copied())
            .find(|&i| !used[i] && kind.compatible(&old[i], node))
        {
            paired[j] = Some(i);
            used[i] = true;
        }
    }
    if matches!(kind, Siblings::Items | Siblings::Blocks) {
        // Equal text can appear repeatedly in a list. Preserve same-position
        // survivors before using text anchors for moved items.
        if old.len() == new.len() {
            for (i, node) in new.iter().enumerate() {
                if paired[i].is_none()
                    && !used[i]
                    && node["runs"].is_array()
                    && old[i]["runs"] == node["runs"]
                {
                    paired[i] = Some(i);
                    used[i] = true;
                }
            }
        }
        let mut texts: HashMap<String, VecDeque<usize>> = HashMap::new();
        for (i, node) in old.iter().enumerate() {
            if !used[i]
                && let Some(runs) = node["runs"].as_array()
            {
                texts
                    .entry(extract_run_text(runs))
                    .or_default()
                    .push_back(i);
            }
        }
        for (j, node) in new.iter().enumerate() {
            if paired[j].is_none()
                && let Some(runs) = node["runs"].as_array()
                && let Some(i) = texts
                    .get_mut(&extract_run_text(runs))
                    .and_then(VecDeque::pop_front)
            {
                paired[j] = Some(i);
                used[i] = true;
            }
        }
    }
    let mut j = 0;
    let mut lower = 0;
    while j < new.len() {
        if let Some(i) = paired[j] {
            lower = i + 1;
            j += 1;
            continue;
        }
        let start = j;
        while j < new.len() && paired[j].is_none() {
            j += 1;
        }
        let upper = paired.get(j).copied().flatten().unwrap_or(old.len());
        let mut i = lower;
        for k in start..j {
            while i < upper && used[i] {
                i += 1;
            }
            if i < upper && kind.compatible(&old[i], &new[k]) {
                paired[k] = Some(i);
                used[i] = true;
                i += 1;
            }
        }
    }
    paired
}

struct Tracker<'a> {
    comments: AnchoredRanges,
    author: Option<&'a str>,
    marks: HashMap<Address, Vec<DocumentRevision>>,
    removed: HashMap<Address, Vec<DocumentRevision>>,
    output: Vec<DocumentRevision>,
}

/// Rebuild the original run stream for a removed paragraph. Accepted run
/// properties stay attached to their text; deleted spans contribute their own
/// stored properties. Legacy deletions inherit the neighbouring run.
fn original_runs(runs: &[Value], prior: &[DocumentRevision]) -> Vec<Value> {
    let text = extract_run_text(runs);
    let parts = revision_text_parts(&text, &prior.iter().collect::<Vec<_>>());
    rebuild_runs(runs, parts, |_, _| true)
}

// Consume accepted text exactly once, including rejected insertions that
// advance the source cursor but produce no output.
fn rebuild_runs(
    runs: &[Value],
    parts: Vec<(&str, Option<&DocumentRevision>)>,
    mut reject: impl FnMut(&DocumentRevision, usize) -> bool,
) -> Vec<Value> {
    let mut restored = Vec::new();
    let (mut index, mut offset, mut produced) = (0, 0, 0);
    for (part, mark) in parts {
        let rejected = mark.is_some_and(|m| reject(m, produced));
        if let Some(deletion) = mark.filter(|mark| mark.kind == RevisionKind::Delete) {
            if !rejected {
                continue;
            }
            produced += part.chars().count();
            if !deletion.deleted_runs.is_empty()
                && deletion
                    .deleted_runs
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
                    == part
            {
                restored.extend(deletion.deleted_runs.iter().map(|r| serde_json::json!(r)));
            } else {
                let mut run = runs
                    .get(index)
                    .or_else(|| runs.last())
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({}));
                run["text"] = part.into();
                restored.push(run);
            }
            continue;
        }
        if !rejected {
            produced += part.chars().count();
        }
        let mut remaining = part.len();
        while remaining > 0 && index < runs.len() {
            let content = runs[index]["text"].as_str().unwrap_or_default();
            let take = remaining.min(content.len() - offset);
            if take != 0 && !rejected {
                let mut run = runs[index].clone();
                run["text"] = content[offset..offset + take].into();
                restored.push(run);
            }
            offset += take;
            remaining -= take;
            if offset == content.len() {
                index += 1;
                offset = 0;
            }
        }
    }
    super::graphemes::join_json_runs(&mut restored);
    restored
}

impl Tracker<'_> {
    fn sequence(
        &mut self,
        old: &[Value],
        from: Option<Container<'_>>,
        new: &[Value],
        to: Container<'_>,
    ) {
        let kind = if matches!(to, Container::List(_)) {
            Siblings::Items
        } else {
            Siblings::Blocks
        };
        let pairs = pair_siblings(old, new, kind);
        let mut positions = vec![None; old.len()];
        for (j, (node, pair)) in new.iter().zip(pairs).enumerate() {
            let prior = pair.zip(from).map(|(i, container)| {
                positions[i] = Some(j);
                (&old[i], container.at(i))
            });
            self.node(prior, node, &to.at(j));
        }
        let Some(from) = from else { return };
        // Reanchor deleted paragraphs immediately before their next survivor,
        // including the boundary after the last element of a nested container.
        let mut next = new.len();
        let mut destinations = vec![next; old.len()];
        for (i, position) in positions.iter().enumerate().rev() {
            next = position.unwrap_or(next);
            destinations[i] = next;
        }
        for (i, node) in old.iter().enumerate() {
            let before = from.at(i);
            let after = to.at(destinations[i]);
            self.move_boundary(&before, &after);
            if positions[i].is_none()
                && let Some(author) = self.author
                && node["runs"].is_array()
                && let Some(original) = self.original(node, &before)
            {
                let mut mark = new_mark(RevisionKind::Delete, &after, author);
                mark.paragraph = Some(ParagraphRevision::Deleted(original));
                self.output.push(mark);
            }
        }
        self.move_boundary(&from.at(old.len()), &to.at(new.len()));
    }

    fn move_boundary(&mut self, before: &Address, after: &Address) {
        if let Some(mut marks) = self.removed.remove(before) {
            for mark in &mut marks {
                after.place(mark);
            }
            self.output.extend(marks);
        }
    }

    fn original(&mut self, node: &Value, address: &Address) -> Option<Value> {
        let prior = self.marks.remove(address).unwrap_or_default();
        if prior
            .iter()
            .any(|m| matches!(m.paragraph, Some(ParagraphRevision::Inserted)))
        {
            return None;
        }
        let mut original = node.clone();
        let runs = node["runs"].as_array()?;
        if prior.iter().any(|mark| mark.paragraph.is_none()) {
            original["runs"] = Value::Array(original_runs(runs, &prior));
        }
        if node["children"].is_array() {
            let mut children = Vec::new();
            let items = array(node, "children");
            for i in 0..=items.len() {
                let child = Container::List(address).at(i);
                for mark in self.removed.remove(&child).into_iter().flatten() {
                    if let Some(ParagraphRevision::Deleted(snapshot)) = mark.paragraph {
                        children.push(snapshot);
                    }
                }
                if let Some(item) = items.get(i)
                    && let Some(item) = self.original(item, &child)
                {
                    children.push(item);
                }
            }
            original["children"] = children.into();
        }
        Some(original)
    }

    fn node(&mut self, prior: Option<(&Value, Address)>, node: &Value, address: &Address) {
        let old = prior.as_ref().map_or(&Value::Null, |(old, _)| *old);
        let from = prior.as_ref().map(|(_, addr)| addr);
        let mut marks = from
            .and_then(|addr| self.marks.remove(addr))
            .unwrap_or_default();
        for mark in &mut marks {
            address.place(mark);
        }
        if let Some(runs) = node["runs"].as_array() {
            if from.is_none()
                && let Some(author) = self.author
            {
                let mut mark = new_mark(RevisionKind::Insert, address, author);
                mark.paragraph = Some(ParagraphRevision::Inserted);
                marks.push(mark);
            }
            if old["runs"].as_array() != Some(runs) {
                let before = extract_run_text(array(old, "runs"));
                let after = extract_run_text(runs);
                if before != after {
                    let parts = revision_text_parts(&before, &marks.iter().collect::<Vec<_>>());
                    let placed: HashSet<_> =
                        parts.iter().filter_map(|(_, m)| m.map(|m| m.id)).collect();
                    let changed = changed_paragraph(
                        &before,
                        array(old, "runs"),
                        &after,
                        &parts,
                        self.author,
                        address,
                    );
                    self.comments.edit(node, &parts, &after, &changed);
                    self.output.extend(changed);
                    // Old records with no usable offset still retain their metadata.
                    marks.retain(|m| {
                        m.paragraph.is_some() || (m.offset.is_none() && !placed.contains(&m.id))
                    });
                    for separator in marks
                        .iter_mut()
                        .filter(|m| matches!(m.paragraph, Some(ParagraphRevision::Separator)))
                    {
                        separator.offset = Some(after.chars().count());
                    }
                }
            }
        }
        self.output.extend(marks);
        for field in ["items", "children"] {
            if node[field].is_array() {
                self.sequence(
                    array(old, field),
                    from.map(Container::List),
                    array(node, field),
                    Container::List(address),
                );
            }
        }
        if node["type"] == "Blockquote" {
            self.sequence(
                array(old, "blocks"),
                from.map(Container::Quote),
                array(node, "blocks"),
                Container::Quote(address),
            );
        }
        if node["type"] == "Table" {
            self.table(old, from, node, address);
        }
    }

    fn table(&mut self, old: &Value, from: Option<&Address>, new: &Value, to: &Address) {
        let rows = array(new, "rows");
        let old_rows = array(old, "rows");
        for (row, old_row) in pair_siblings(old_rows, rows, Siblings::Rows)
            .into_iter()
            .enumerate()
        {
            let cells = array(&rows[row], "cells");
            let old_cells = old_row.map_or(&[][..], |r| array(&old_rows[r], "cells"));
            for (cell, old_cell) in pair_siblings(old_cells, cells, Siblings::Cells)
                .into_iter()
                .enumerate()
            {
                let before = old_cell.map_or(&[][..], |c| array(&old_cells[c], "blocks"));
                let origin = from
                    .zip(old_row)
                    .zip(old_cell)
                    .map(|((p, r), c)| Container::Cell(p, r, c));
                self.sequence(
                    before,
                    origin,
                    array(&cells[cell], "blocks"),
                    Container::Cell(to, row, cell),
                );
            }
        }
    }
}

fn note_key(note: &Value) -> Option<(NoteKind, u32)> {
    let kind = serde_json::from_value(note.get("kind")?.clone()).ok()?;
    Some((kind, note["id"].as_u64()?.try_into().ok()?))
}

// References can move between body paragraphs. Paragraph IDs inside a note
// survive row insertion and cell merges, even across two nested tables.
fn visit_note_text<'a>(
    nodes: &'a [Value],
    visit: &mut impl FnMut((NoteKind, u32, &'a str), &'a Value, Address),
) {
    fn blocks<'a>(
        nodes: &'a [Value],
        owner: (NoteKind, u32),
        parent: Container<'_>,
        visit: &mut impl FnMut((NoteKind, u32, &'a str), &'a Value, Address),
    ) {
        for (i, node) in nodes.iter().enumerate() {
            let address = parent.at(i);
            if node["runs"].is_array()
                && let Some(id) = node["id"].as_str()
            {
                visit((owner.0, owner.1, id), node, address);
                continue;
            }
            for (r, row) in array(node, "rows").iter().enumerate() {
                for (c, cell) in array(row, "cells").iter().enumerate() {
                    blocks(
                        array(cell, "blocks"),
                        owner,
                        Container::Cell(&address, r, c),
                        visit,
                    );
                }
            }
        }
    }
    for node in nodes {
        for run in array(node, "runs") {
            let note = &run["note"];
            if let Some(owner) = note_key(note) {
                blocks(
                    array(note, "blocks"),
                    owner,
                    Container::Note(owner.0, owner.1),
                    visit,
                );
            }
        }
        for field in ["rows", "cells", "blocks", "items", "children"] {
            if let Some(children) = node.get(field).and_then(Value::as_array) {
                visit_note_text(children, visit);
            }
        }
    }
}

/// Track changes within native Writer paragraphs. Previous ranges follow
/// surviving blocks and list items even while tracking is switched off.
pub fn track_text_changes(base: &Value, next: &mut Value, author: Option<&str>) {
    let previous = base
        .pointer("/professional/revisions")
        .and_then(Value::as_array);
    let comments = AnchoredRanges::read(base).unwrap_or_default();
    if author.is_none() && previous.is_none_or(Vec::is_empty) && comments.is_empty() {
        return;
    }
    let (Some(old), Some(new)) = (base["body"].as_array(), next["body"].as_array()) else {
        return;
    };
    let mut tracker = Tracker {
        comments,
        author,
        marks: HashMap::new(),
        removed: HashMap::new(),
        output: Vec::new(),
    };
    for raw in previous.into_iter().flatten() {
        let Ok(mark) = serde_json::from_value::<DocumentRevision>(raw.clone()) else {
            return;
        };
        let address = Address {
            block: mark.block_index,
            path: mark.path.clone(),
        };
        let index = if matches!(mark.paragraph, Some(ParagraphRevision::Deleted(_))) {
            &mut tracker.removed
        } else {
            &mut tracker.marks
        };
        index.entry(address).or_default().push(mark);
    }
    tracker.sequence(old, Some(Container::Body), new, Container::Body);
    let mut prior = HashMap::new();
    visit_note_text(old, &mut |key, p, address| {
        prior.insert(key, (p, address));
    });
    if !prior.is_empty() {
        visit_note_text(new, &mut |key, p, address| {
            if let Some(before) = prior.remove(&key) {
                tracker.node(Some(before), p, &address);
            }
        });
    }
    if !tracker.output.is_empty() || previous.is_some_and(|p| !p.is_empty()) {
        let Some(object) = next.as_object_mut() else {
            return;
        };
        let properties = object
            .entry("professional")
            .or_insert_with(|| serde_json::json!({}));
        if let Some(properties) = properties.as_object_mut() {
            properties.insert("revisions".into(), serde_json::json!(tracker.output));
        }
    }
    tracker.comments.write(next);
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
    fn note_tracking_follows_relocated_references_and_merged_paragraphs() {
        let note = json!({"kind":"footnote","id":9,"blocks":[{"type":"Table","rows":[{"cells":[
            {"blocks":[{"id":"first","type":"Paragraph","runs":[{"text":"same"}]}]},
            {"blocks":[{"id":"other","type":"Paragraph","runs":[{"text":"α🙂xyz"}]}]}
        ]}]}]});
        let mut base = json!({"body":[{"id":"a","type":"Paragraph","runs":[{"text":"\u{fffc}","note":note}]},{"id":"b","type":"Paragraph","runs":[]}]});
        let mut edited = base.clone();
        edited["body"][0]["runs"][0]["note"]["blocks"][0]["rows"][0]["cells"][1]["blocks"][0]["runs"]
            [0]["text"] = json!("α🙂new");
        track_text_changes(&base, &mut edited, Some("Lin"));
        let changes = edited["professional"]["revisions"].as_array().unwrap();
        assert_eq!(changes.len(), 2);
        assert!(
            changes
                .iter()
                .all(|c| c["offset"] == 2 && c["path"][1]["TableCell"]["cell"] == 1)
        );
        base = edited.clone();
        let mut moved = edited["body"][0]["runs"].as_array_mut().unwrap().remove(0);
        let cells = moved["note"]["blocks"][0]["rows"][0]["cells"]
            .as_array_mut()
            .unwrap();
        let second = cells.remove(1)["blocks"][0].clone();
        cells[0]["blocks"].as_array_mut().unwrap().push(second);
        edited["body"][1]["runs"] = json!([moved]);
        track_text_changes(&base, &mut edited, None);
        assert_eq!(
            edited["professional"]["revisions"][0]["id"],
            base["professional"]["revisions"][0]["id"]
        );
        let step = &edited["professional"]["revisions"][0]["path"][1]["TableCell"];
        assert_eq!(step["cell"], 0);
        assert_eq!(step["block"], 1);
        let result = review_changes(&edited, None, ReviewDecision::Reject).unwrap();
        let blocks =
            &result["body"][1]["runs"][0]["note"]["blocks"][0]["rows"][0]["cells"][0]["blocks"];
        assert_eq!(extract_run_text(array(&blocks[1], "runs")), "α🙂xyz");
        assert_eq!(extract_run_text(array(&blocks[0], "runs")), "same");
        edited["professional"]["revisions"][1]["path"][0]["Note"]["id"] = json!(7);
        assert!(review_changes(&edited, None, ReviewDecision::Accept).is_err());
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
        assert!(malformed_history.timestamp.is_some());
        let mut undated = raw.clone();
        undated.as_object_mut().unwrap().remove("timestamp");
        let undated: DocumentRevision = serde_json::from_value(undated).unwrap();
        assert!(undated.timestamp.is_none());
        assert!(serde_json::json!(undated).get("timestamp").is_none());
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

    fn para(id: &str, text: &str) -> Value {
        json!({"id":id,"type":"Paragraph","runs":[{"text":text}]})
    }

    fn item(text: &str, children: Vec<Value>) -> Value {
        json!({"runs":[{"text":text}],"children":children})
    }

    fn marks(doc: &Value) -> Vec<DocumentRevision> {
        serde_json::from_value(doc["professional"]["revisions"].clone()).unwrap()
    }

    #[test]
    fn nested_edits_survive_row_cell_block_and_list_item_insertions() {
        let list = json!({"type":"List","id":"list","items":[item("same",vec![]),
            item("parent",vec![item("同🙂",vec![])])]});
        let quote = json!({"type":"Blockquote","id":"quote","blocks":[list]});
        let table = json!({"type":"Table","id":"table","rows":[{"cells":[
            {"blocks":[para("left","同🙂")]},{"blocks":[para("first","同🙂"),quote]}
        ]}]});
        let original = json!({"body":[table]});
        let mut edited = original.clone();
        let route = "/body/0/rows/0/cells/1/blocks/1/blocks/0/items/1/children/0/runs/0/text";
        *edited.pointer_mut(route).unwrap() = json!("同🌿🙂");
        track_text_changes(&original, &mut edited, Some("Li"));
        let [first]: [DocumentRevision; 1] = marks(&edited).try_into().unwrap();
        let mut moved = edited.clone();
        let cell = &mut moved["body"][0]["rows"][0]["cells"][1];
        let list = &mut cell["blocks"][1]["blocks"][0];
        list["items"][1]["children"]
            .as_array_mut()
            .unwrap()
            .insert(0, item("new child", vec![]));
        list["items"]
            .as_array_mut()
            .unwrap()
            .insert(0, item("new item", vec![]));
        cell["blocks"]
            .as_array_mut()
            .unwrap()
            .insert(0, para("preface", "preface"));
        let table = &mut moved["body"][0];
        table["rows"][0]["cells"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"blocks":[para("side","side")]}));
        table["rows"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"cells":[{"blocks":[para("above","above")]}]}));
        moved["body"]
            .as_array_mut()
            .unwrap()
            .insert(0, para("intro", "intro"));
        track_text_changes(&edited, &mut moved, None);
        let [mark]: [DocumentRevision; 1] = marks(&moved).try_into().unwrap();
        assert_eq!(
            (mark.id, &mark.author, mark.timestamp),
            (first.id, &first.author, first.timestamp)
        );
        assert_eq!(
            (mark.block_index, mark.offset, mark.text.as_str()),
            (1, Some(1), "🌿")
        );
        assert_eq!(
            mark.path,
            [
                RevisionPathStep::TableCell {
                    row: 1,
                    cell: 2,
                    block: 2
                },
                RevisionPathStep::Blockquote { block: 0 },
                RevisionPathStep::ListItem { index: 2 },
                RevisionPathStep::ListItem { index: 1 },
            ]
        );
    }

    #[test]
    fn multiple_edits_in_one_cell_keep_original_unicode_and_deleted_run_styles() {
        let original = json!({"body":[{"type":"Table","id":"t","rows":[{"cells":[{"blocks":[
            para("untouched","red🙂"),{"id":"p","type":"Paragraph","runs":[{"text":"red","bold":true},{"text":"🙂","color":"#dd0000"}]}
        ]}]}]}]});
        let path = "/body/0/rows/0/cells/0/blocks/1/runs";
        let mut doc = original;
        let mut delete_id = None;
        for (text, author) in [("r", "A"), ("r绿", "B"), ("r绿蓝", "B"), ("r蓝", "C")] {
            let mut next = doc.clone();
            *next.pointer_mut(path).unwrap() = json!([{"text":text}]);
            track_text_changes(&doc, &mut next, Some(author));
            let revisions = marks(&next);
            assert!(revisions.iter().all(|m| m.block_index == 0
                && m.path
                    == [RevisionPathStep::TableCell {
                        row: 0,
                        cell: 0,
                        block: 1
                    }]));
            let deletion = revisions
                .iter()
                .find(|m| m.kind == RevisionKind::Delete)
                .unwrap();
            assert_eq!(deletion.text, "ed🙂");
            assert_eq!(deletion.author, "A");
            assert_eq!(delete_id.get_or_insert(deletion.id), &deletion.id);
            assert_eq!(deletion.deleted_runs.len(), 2);
            assert_eq!(deletion.deleted_runs[0].text, "ed");
            assert!(deletion.deleted_runs[0].bold);
            assert_eq!(deletion.deleted_runs[1].color.as_deref(), Some("#dd0000"));
            let parts = revision_text_parts(text, &revisions.iter().collect::<Vec<_>>());
            let rejected = parts
                .iter()
                .filter(|(_, m)| m.is_none_or(|m| m.kind == RevisionKind::Delete))
                .map(|(s, _)| *s)
                .collect::<String>();
            assert_eq!(rejected, "red🙂");
            doc = next;
        }
    }

    #[test]
    fn removing_an_edited_list_parent_snapshots_its_original_styled_children() {
        let mut initial = json!({"body":[{"id":"l","type":"List","items":[
            item("parent",vec![item("A🙂",vec![]),item("second",vec![])]),item("tail",vec![])
        ]}]});
        initial["body"][0]["items"][0]["children"][0]["runs"] =
            json!([{"text":"A"},{"text":"🙂","italic":true}]);
        let mut edited = initial.clone();
        edited["body"][0]["items"][0]["children"][0]["runs"] = json!([{"text":"AX"}]);
        edited["body"][0]["items"][0]["children"]
            .as_array_mut()
            .unwrap()
            .remove(1);
        track_text_changes(&initial, &mut edited, Some("A"));
        let mut removed = edited.clone();
        removed["body"][0]["items"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        track_text_changes(&edited, &mut removed, Some("B"));
        let [mark]: [DocumentRevision; 1] = marks(&removed).try_into().unwrap();
        assert_eq!(mark.path, [RevisionPathStep::ListItem { index: 0 }]);
        let Some(ParagraphRevision::Deleted(snapshot)) = &mark.paragraph else {
            panic!("missing original list item")
        };
        let children = snapshot["children"].as_array().unwrap();
        assert_eq!(children.len(), 2);
        assert_eq!(extract_run_text(array(&children[0], "runs")), "A🙂");
        assert_eq!(children[0]["runs"][1]["italic"], true);
        assert_eq!(children[1]["runs"][0]["text"], "second");
        let mut shifted = removed.clone();
        shifted["body"][0]["items"]
            .as_array_mut()
            .unwrap()
            .insert(0, item("untracked", vec![]));
        track_text_changes(&removed, &mut shifted, None);
        let marks = marks(&shifted);
        assert_eq!(marks[0].id, mark.id);
        assert_eq!(marks[0].path, [RevisionPathStep::ListItem { index: 1 }]);
    }

    #[test]
    fn repeated_list_text_keeps_the_revision_on_the_correct_sibling() {
        let source =
            json!({"body":[{"type":"List","id":"l","items":[item("A",vec![]),item("",vec![])]}]});
        let mut marked = source.clone();
        marked["body"][0]["items"][1]["runs"][0]["text"] = json!("A");
        track_text_changes(&source, &mut marked, Some("A"));
        let original = marks(&marked).pop().unwrap();
        let mut next = marked.clone();
        next["body"][0]["items"][0]["runs"][0]["text"] = json!("B");
        track_text_changes(&marked, &mut next, Some("B"));
        let all = marks(&next);
        let prior = all.iter().find(|m| m.id == original.id).unwrap();
        assert_eq!(prior.path, [RevisionPathStep::ListItem { index: 1 }]);
        assert!(
            all.iter()
                .filter(|m| m.author == "B")
                .all(|m| m.path == [RevisionPathStep::ListItem { index: 0 }])
        );
    }

    #[test]
    fn an_imported_break_follows_its_left_paragraph_with_original_metadata() {
        let id = Uuid::new_v4();
        let old = json!({"body":[{"id":"l","type":"List","items":[item("left",vec![]),item("right",vec![])]}],
            "professional":{"revisions":[{"id":id,"author":"original","block_index":0,
                "path":[{"ListItem":{"index":0}}],"offset":4,"paragraph":"Separator","kind":"Delete","text":""}]}});
        let mut edited = old.clone();
        edited["body"][0]["items"][0]["runs"][0]["text"] = json!("edited");
        track_text_changes(&old, &mut edited, Some("current"));
        let separator_offset =
            |doc: &Value| marks(doc).into_iter().find(|m| m.id == id).unwrap().offset;
        assert_eq!(separator_offset(&edited), Some(6));
        let mut untracked = edited.clone();
        untracked["body"][0]["items"][0]["runs"][0]["text"] = json!("🙂");
        track_text_changes(&edited, &mut untracked, None);
        assert_eq!(separator_offset(&untracked), Some(1));
        let mut shifted = untracked.clone();
        shifted["body"][0]["items"]
            .as_array_mut()
            .unwrap()
            .insert(0, item("other", vec![]));
        track_text_changes(&untracked, &mut shifted, None);
        let marks = marks(&shifted);
        let separator = marks
            .iter()
            .find(|m| matches!(m.paragraph, Some(ParagraphRevision::Separator)))
            .unwrap();
        assert_eq!(separator.id, id);
        assert_eq!(separator.author, "original");
        assert!(separator.timestamp.is_none());
        assert_eq!(separator.path, [RevisionPathStep::ListItem { index: 1 }]);
    }
}
