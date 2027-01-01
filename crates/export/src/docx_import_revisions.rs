use super::{
    Block, BytesStart, DocumentRevision, HashMap, ListItem, ParagraphRevision, RevisionKind,
    TextRun, Uuid, WriterDocument, attr_val,
};
use sha2::{Digest, Sha256};
use syntra_doc_engine::writer::RevisionPathStep;

pub(super) fn mark(element: &BytesStart<'_>) -> DocumentRevision {
    DocumentRevision {
        // Used to distinguish adjacent wrappers while parsing. Replace with a
        // document-specific stable identifier after positions have been resolved.
        id: Uuid::new_v4(),
        author: attr_val(element, b"author").unwrap_or_default(),
        timestamp: attr_val(element, b"date")
            .and_then(|date| chrono::DateTime::parse_from_rfc3339(&date).ok())
            .map(|date| date.to_utc()),
        kind: if element.local_name().as_ref() == b"ins" {
            RevisionKind::Insert
        } else {
            RevisionKind::Delete
        },
        block_index: 0,
        path: Vec::new(),
        offset: None,
        paragraph: None,
        text: String::new(),
        deleted_runs: Vec::new(),
    }
}

#[derive(Default)]
pub(super) struct Capture {
    active: Vec<DocumentRevision>,
    insert_depth: usize,
    delete_depth: usize,
    accepted_len: usize,
    deleted_len: usize,
    comments: Vec<(u32, super::comments::Edge, usize, usize)>,
    marks: Vec<DocumentRevision>,
    pub(super) separator: Option<DocumentRevision>,
}

impl Capture {
    pub(super) fn comment(&mut self, id: u32, edge: super::comments::Edge) {
        self.comments
            .push((id, edge, self.accepted_len, self.deleted_len));
    }
    pub(super) fn open(&mut self, element: &BytesStart<'_>) {
        let mark = mark(element);
        match mark.kind {
            RevisionKind::Insert => self.insert_depth += 1,
            RevisionKind::Delete => self.delete_depth += 1,
        }
        self.active.push(mark);
    }

    pub(super) fn close(&mut self) {
        match self.active.pop().map(|mark| mark.kind) {
            Some(RevisionKind::Insert) => self.insert_depth -= 1,
            Some(RevisionKind::Delete) => self.delete_depth -= 1,
            None => {}
        }
    }

    pub(super) fn deleted(&self) -> bool {
        self.delete_depth > 0
    }

    pub(super) fn has_run_break(&self) -> bool {
        self.marks
            .iter()
            .any(|m| m.text.contains(['\u{b}', '\u{c}']))
    }

    pub(super) fn has_text_changes(&self) -> bool {
        !self.marks.is_empty()
    }

    pub(super) fn push_run(&mut self, run: TextRun, accepted: &mut Vec<TextRun>) {
        if self.insert_depth > 0 && self.delete_depth > 0 {
            // A deletion inside an insertion (or vice versa) is absent from
            // both the accepted and the original text.
            return;
        }
        if let Some(current) = self.active.last() {
            if self.marks.last().is_none_or(|last| last.id != current.id) {
                let mut piece = current.clone();
                piece.offset = Some(self.accepted_len);
                self.marks.push(piece);
            }
            let piece = self.marks.last_mut().expect("current revision");
            piece.text.push_str(&run.text);
            if current.kind == RevisionKind::Delete {
                self.deleted_len += run.text.chars().count();
                piece.deleted_runs.push(run);
                return;
            }
        }
        self.accepted_len += run.text.chars().count();
        accepted.push(run);
    }
}

#[derive(Default)]
struct ParagraphChanges {
    marks: Vec<DocumentRevision>,
    separator: Option<DocumentRevision>,
}

#[derive(Default)]
pub(super) struct ImportedRevisions {
    paragraphs: HashMap<Uuid, ParagraphChanges>,
    // Keep the original left paragraph until all neighboring separators are
    // known. Two independent edits may flank a completely deleted paragraph.
    structures: HashMap<Uuid, (Uuid, DocumentRevision)>,
    output: Vec<DocumentRevision>,
    unsupported_separator: bool,
}

impl ImportedRevisions {
    pub(super) fn record(
        &mut self,
        blocks: &[Block],
        capture: Capture,
        break_before: bool,
        anchors: &mut super::comments::Anchors,
    ) {
        let unmarked = capture.marks.is_empty() && capture.separator.is_none();
        if unmarked
            && capture.comments.is_empty()
            && let [block] = blocks
        {
            if let Some((id, _)) = block.paragraph() {
                anchors.paragraph(id, id, capture.accepted_len);
            }
            return;
        }
        // A physical Word paragraph may be split into model paragraphs by an
        // explicit page break. Character offsets restart after each break.
        let mut start = 0;
        let mut spans = Vec::new();
        for (i, block) in blocks.iter().enumerate() {
            if let Some((id, runs)) = block.paragraph() {
                let end = start + runs.iter().map(|r| r.text.chars().count()).sum::<usize>();
                spans.push((id, start, end));
                start = end;
            } else if matches!(block, Block::PageBreak | Block::ColumnBreak { .. })
                && (i != 0 || !break_before)
            {
                start += 1;
            }
        }
        let Some(&(last, last_start, last_end)) = spans.last() else {
            self.unsupported_separator |= capture.separator.is_some();
            return;
        };
        let deleted_before = |start: usize| {
            if start == 0 {
                return 0;
            }
            capture
                .marks
                .iter()
                .filter(|m| m.kind == RevisionKind::Delete && m.offset.is_some_and(|n| n < start))
                .map(|m| m.text.chars().count())
                .sum::<usize>()
        };
        let last_len = last_end - last_start + capture.deleted_len - deleted_before(last_start);
        anchors.paragraph(spans[0].0, last, last_len);
        for (id, edge, accepted, deleted) in capture.comments {
            let i = spans
                .partition_point(|(_, _, end)| *end < accepted)
                .min(spans.len() - 1);
            let (block_id, start, end) = spans[i];
            let earlier = deleted_before(start);
            anchors.insert(
                id,
                edge,
                syntra_doc_engine::writer::CommentAnchor {
                    block_id,
                    offset: accepted.clamp(start, end) - start + deleted.saturating_sub(earlier),
                },
            );
        }
        if unmarked {
            return;
        }
        let last_changes = self.paragraphs.entry(last).or_default();
        last_changes.separator = capture.separator;
        for mut mark in capture.marks {
            syntra_doc_engine::writer::join_run_graphemes(&mut mark.deleted_runs);
            let offset = mark.offset.unwrap_or(0);
            let i = spans
                .partition_point(|(_, _, end)| *end < offset)
                .min(spans.len() - 1);
            let (id, start, end) = spans[i];
            mark.offset = Some(offset.clamp(start, end) - start);
            self.paragraphs.entry(id).or_default().marks.push(mark);
        }
    }

    pub(super) fn apply(mut self, doc: &mut WriterDocument, xml: &str, part: &str) {
        if !self.paragraphs.is_empty() {
            self.link_blocks(&doc.body);
            self.sequence(&mut doc.body, &|i| (i, Vec::new()));
            let document_digest = Sha256::digest(xml.as_bytes());
            for (i, mark) in self.output.iter_mut().enumerate() {
                let digest = Sha256::new()
                    .chain_update(document_digest)
                    .chain_update((i as u64).to_be_bytes())
                    .finalize();
                let mut bytes = [0u8; 16];
                bytes.copy_from_slice(&digest[..16]);
                mark.id = uuid::Builder::from_custom_bytes(bytes).into_uuid();
            }
            doc.professional.revisions = self.output;
        }
        if self.unsupported_separator {
            doc.metadata.record_loss(super::Diagnostic::new(
                super::Category::Omission,
                part,
                "pPr/rPr",
                "A tracked paragraph separator had no text paragraph to attach to.",
            ));
        }
    }

    // Word puts the separator on the paragraph to its left, including when a
    // list parent precedes its child. Walk physical paragraph order before
    // resolving addresses in the nested Writer model. A cell ends the sequence.
    fn link_blocks(&mut self, blocks: &[Block]) {
        let mut pending = None;
        for block in blocks {
            match block {
                Block::Paragraph(_) | Block::Heading(_) => self.link_node(block, &mut pending),
                Block::List(list) => self.link_list(&list.items, &mut pending),
                _ => {
                    self.keep_separator(pending.take());
                    if let Block::Table(table) = block {
                        for cell in table.rows.iter().flat_map(|row| &row.cells) {
                            self.link_blocks(&cell.blocks);
                        }
                    } else if let Block::Blockquote(quote) = block {
                        self.link_blocks(&quote.blocks);
                    }
                }
            }
        }
        self.keep_separator(pending);
    }

    fn keep_separator(&mut self, mut pending: Option<(Uuid, DocumentRevision)>) {
        while let Some((owner, mut mark)) = pending {
            // Removing this paragraph would remove the only location for its
            // own separator. Preserve the earlier separator at its source too.
            pending = self.structures.remove(&owner);
            mark.paragraph = Some(ParagraphRevision::Separator);
            self.paragraphs.entry(owner).or_default().marks.push(mark);
        }
    }

    fn link_list(&mut self, items: &[ListItem], pending: &mut Option<(Uuid, DocumentRevision)>) {
        for item in items {
            self.link_node(item, pending);
            self.link_list(&item.children, pending);
        }
    }

    fn link_node<T: Node>(&mut self, node: &T, pending: &mut Option<(Uuid, DocumentRevision)>) {
        let Some((id, runs)) = node.paragraph() else {
            return;
        };
        let own = self
            .paragraphs
            .get_mut(&id)
            .and_then(|p| p.separator.take());
        for (mut separator, previous) in pending
            .take()
            .map(|(owner, mark)| (mark, Some(owner)))
            .into_iter()
            .chain(own.map(|m| (m, None)))
        {
            if previous.is_none() {
                separator.offset = Some(runs.iter().map(|r| r.text.chars().count()).sum());
            }
            let marks = self.paragraphs.get(&id).map_or(&[][..], |p| &p.marks);
            let matches = !self.structures.contains_key(&id) && node.can_remove() && {
                let accepted = runs.iter().map(|r| r.text.len()).sum::<usize>();
                if marks.is_empty() {
                    false
                } else {
                    let same_editor = |mark: &DocumentRevision| {
                        mark.author == separator.author && mark.timestamp == separator.timestamp
                    };
                    match separator.kind {
                        RevisionKind::Delete => {
                            accepted == 0
                                && marks
                                    .iter()
                                    .all(|m| m.kind == RevisionKind::Delete && same_editor(m))
                        }
                        RevisionKind::Insert => {
                            marks.iter().all(|m| m.kind == RevisionKind::Insert)
                                && marks.iter().map(|m| m.text.len()).sum::<usize>() == accepted
                                && marks.iter().any(same_editor)
                        }
                    }
                }
            };
            if matches {
                self.structures
                    .insert(id, (previous.unwrap_or(id), separator));
            } else if let Some(owner) = previous {
                self.keep_separator(Some((owner, separator)));
            } else {
                *pending = Some((id, separator));
            }
        }
    }

    fn notes(&mut self, runs: &mut [TextRun]) {
        for note in runs.iter_mut().filter_map(|r| r.note.as_mut()) {
            let (kind, id) = (note.kind, note.id);
            self.sequence(&mut note.blocks, &|index| {
                (index, vec![RevisionPathStep::Note { kind, id }])
            });
        }
    }

    fn sequence<T: Node>(&mut self, nodes: &mut Vec<T>, address: &dyn Fn(usize) -> Address) {
        if self.paragraphs.is_empty() && self.structures.is_empty() {
            return;
        }
        let mut accepted_index = 0;
        nodes.retain_mut(|node| {
            let (index, path) = address(accepted_index);
            let id = node.paragraph().map(|(id, _)| id);
            let changes = id
                .and_then(|id| self.paragraphs.remove(&id))
                .unwrap_or_default();
            let mut emit = |mut mark: DocumentRevision| {
                mark.block_index = index;
                mark.path.clone_from(&path);
                self.output.push(mark);
            };
            if let Some((_, mut mark)) = id.and_then(|id| self.structures.remove(&id)) {
                mark.offset = None;
                if mark.kind == RevisionKind::Delete {
                    let original_runs = changes
                        .marks
                        .into_iter()
                        .flat_map(|m| m.deleted_runs)
                        .collect();
                    mark.paragraph = Some(ParagraphRevision::Deleted(node.original(original_runs)));
                    emit(mark);
                    return false;
                }
                mark.paragraph = Some(ParagraphRevision::Inserted);
                emit(mark);
            }
            changes.marks.into_iter().for_each(emit);
            node.descend(self, index, &path);
            accepted_index += 1;
            true
        });
    }
}

type Address = (usize, Vec<RevisionPathStep>);

trait Node: serde::Serialize {
    fn paragraph(&self) -> Option<(Uuid, &[TextRun])>;
    fn can_remove(&self) -> bool {
        true
    }
    fn descend(&mut self, changes: &mut ImportedRevisions, index: usize, path: &[RevisionPathStep]);
    fn original(&self, runs: Vec<TextRun>) -> serde_json::Value {
        let mut value = serde_json::json!(self);
        value["runs"] = serde_json::json!(runs);
        value
    }
}

fn child(index: usize, path: &[RevisionPathStep], step: RevisionPathStep) -> Address {
    let mut path = path.to_vec();
    path.push(step);
    (index, path)
}

impl Node for Block {
    fn paragraph(&self) -> Option<(Uuid, &[TextRun])> {
        match self {
            Block::Paragraph(p) => Some((p.id, &p.runs)),
            Block::Heading(h) => Some((h.id, &h.runs)),
            _ => None,
        }
    }
    fn descend(
        &mut self,
        changes: &mut ImportedRevisions,
        index: usize,
        path: &[RevisionPathStep],
    ) {
        match self {
            Block::Paragraph(p) => changes.notes(&mut p.runs),
            Block::Heading(h) => changes.notes(&mut h.runs),
            Block::Table(table) => {
                for (row, data) in table.rows.iter_mut().enumerate() {
                    for (cell, data) in data.cells.iter_mut().enumerate() {
                        changes.sequence(&mut data.blocks, &|block| {
                            child(
                                index,
                                path,
                                RevisionPathStep::TableCell { row, cell, block },
                            )
                        });
                    }
                }
            }
            Block::List(list) => changes.sequence(&mut list.items, &|i| {
                child(index, path, RevisionPathStep::ListItem { index: i })
            }),
            Block::Blockquote(quote) => changes.sequence(&mut quote.blocks, &|block| {
                child(index, path, RevisionPathStep::Blockquote { block })
            }),
            _ => {}
        }
    }
}

impl Node for ListItem {
    fn paragraph(&self) -> Option<(Uuid, &[TextRun])> {
        Some((self.layout.as_ref()?.format.block_id, &self.runs))
    }
    fn can_remove(&self) -> bool {
        self.children.is_empty()
    }
    fn descend(
        &mut self,
        changes: &mut ImportedRevisions,
        index: usize,
        path: &[RevisionPathStep],
    ) {
        changes.notes(&mut self.runs);
        changes.sequence(&mut self.children, &|i| {
            child(index, path, RevisionPathStep::ListItem { index: i })
        });
    }
}
