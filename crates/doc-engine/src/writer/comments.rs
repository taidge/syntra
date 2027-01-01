//! Edit comment and bookmark endpoints in the physical stream (including pending deletions).
use super::*;
use crate::writer::{CommentAnchor, DocumentBookmark, DocumentComment};

enum Range {
    Comment(DocumentComment),
    Bookmark(DocumentBookmark),
}

impl Range {
    fn endpoints(&mut self) -> (&mut CommentAnchor, &mut CommentAnchor) {
        match self {
            Self::Comment(c) => (&mut c.start, &mut c.end),
            Self::Bookmark(b) => (&mut b.start, &mut b.end),
        }
    }
}

#[derive(Default)]
pub(super) struct AnchoredRanges {
    values: Vec<Range>,
    by_id: HashMap<Uuid, Vec<(usize, bool)>>,
    deleted: HashMap<Uuid, usize>,
}

fn paragraph_id(node: &Value) -> Option<Uuid> {
    node.get("id")
        .or_else(|| node.pointer("/layout/format/block_id"))?
        .as_str()?
        .parse()
        .ok()
}

impl AnchoredRanges {
    pub(super) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub(super) fn read(base: &Value) -> Result<Self, String> {
        let mut values = Vec::new();
        for v in array(&base["professional"], "comments") {
            values.push(Range::Comment(
                serde_json::from_value(v.clone()).map_err(|e| e.to_string())?,
            ));
        }
        for v in array(&base["professional"], "bookmarks") {
            values.push(Range::Bookmark(
                serde_json::from_value(v.clone()).map_err(|e| e.to_string())?,
            ));
        }
        let mut by_id = HashMap::<_, Vec<_>>::new();
        for (i, c) in values.iter_mut().enumerate() {
            let (start, end) = c.endpoints();
            by_id.entry(start.block_id).or_default().push((i, false));
            by_id.entry(end.block_id).or_default().push((i, true));
        }
        Ok(Self {
            values,
            by_id,
            deleted: HashMap::new(),
        })
    }

    pub(super) fn write(mut self, next: &mut Value) {
        if self.values.is_empty() {
            return;
        }
        // Entirely removed ranges disappear with their paragraph. Keep a
        // surviving endpoint as a point comment when only one side remains.
        let mut retained = HashSet::new();
        fn collect(nodes: &[Value], retained: &mut HashSet<Uuid>) {
            for node in nodes {
                if let Some(id) = paragraph_id(node) {
                    retained.insert(id);
                }
                for field in ["blocks", "items", "children", "rows", "cells"] {
                    collect(array(node, field), retained);
                }
            }
        }
        collect(array(next, "body"), &mut retained);
        for m in array(&next["professional"], "revisions") {
            if let Some(snapshot) = m.pointer("/paragraph/Deleted") {
                collect(std::slice::from_ref(snapshot), &mut retained);
            }
        }
        let mut comments = Vec::new();
        let mut bookmarks = Vec::new();
        for mut range in self.values.drain(..) {
            let (start, end) = range.endpoints();
            match (
                retained.contains(&start.block_id),
                retained.contains(&end.block_id),
            ) {
                (false, false) => continue,
                (true, false) => *end = *start,
                (false, true) => *start = *end,
                _ => {}
            }
            match range {
                Range::Comment(c) => comments.push(c),
                Range::Bookmark(b) => bookmarks.push(b),
            }
        }
        let layout = &mut next["professional"];
        if !comments.is_empty() || layout.get("comments").is_some() {
            layout["comments"] = serde_json::json!(comments);
        }
        if !bookmarks.is_empty() || layout.get("bookmarks").is_some() {
            layout["bookmarks"] = serde_json::json!(bookmarks);
        }
    }

    fn update(&mut self, id: Uuid, mut f: impl FnMut(&mut CommentAnchor, bool)) {
        if let Some(edges) = self.by_id.get(&id) {
            for &(i, end) in edges {
                let (start, stop) = self.values[i].endpoints();
                f(if end { stop } else { start }, end);
            }
        }
    }

    pub(super) fn edit(
        &mut self,
        node: &Value,
        old: &[(&str, Option<&DocumentRevision>)],
        after: &str,
        marks: &[DocumentRevision],
    ) {
        if self.values.is_empty() {
            return;
        }
        let Some(id) = paragraph_id(node).filter(|id| self.by_id.contains_key(id)) else {
            return;
        };
        let chars = |parts: &[(&str, Option<&DocumentRevision>)]| {
            parts
                .iter()
                .flat_map(|(text, _)| text.chars())
                .collect::<Vec<_>>()
        };
        let before = chars(old);
        let after = chars(&revision_text_parts(
            after,
            &marks.iter().collect::<Vec<_>>(),
        ));
        let start = before
            .iter()
            .zip(&after)
            .take_while(|(a, b)| a == b)
            .count();
        let tail = before[start..]
            .iter()
            .rev()
            .zip(after[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let old_end = before.len() - tail;
        let new_end = after.len() - tail;
        self.update(id, |anchor, end| {
            let at = anchor.offset;
            if at > old_end || (at == old_end && (at > start || !end)) {
                anchor.offset = new_end.saturating_add(at.saturating_sub(old_end));
            } else if at > start {
                anchor.offset = if end { new_end } else { start };
            }
        });
        for c in &mut self.values {
            let (start, end) = c.endpoints();
            if start.block_id == id && end.block_id == id && end.offset < start.offset {
                *end = *start;
            }
        }
    }

    pub(super) fn review(
        &mut self,
        node: &Value,
        parts: &[(&str, Option<&DocumentRevision>)],
        remove: impl Fn(&DocumentRevision) -> Option<bool>,
    ) {
        if self.values.is_empty() {
            return;
        }
        let Some(id) = paragraph_id(node) else { return };
        let (mut pos, mut dropped, mut pending) = (0, 0, 0);
        let mut cuts = Vec::new();
        for (piece, mark) in parts {
            let len = piece.chars().count();
            if let Some(m) = mark {
                if remove(m) == Some(true) {
                    cuts.push((pos, len, dropped));
                    dropped += len;
                } else if remove(m).is_none() && m.kind == RevisionKind::Delete {
                    pending += len;
                }
            }
            pos += len;
        }
        self.deleted.insert(id, pending);
        self.update(id, |a, _| {
            let i = cuts.partition_point(|&(start, _, _)| start < a.offset);
            if i > 0 {
                let (start, len, prior) = cuts[i - 1];
                a.offset -= prior + (a.offset - start).min(len);
            }
        });
    }

    pub(super) fn split(&mut self, id: Uuid, ranges: &[(Uuid, usize, usize)]) {
        if ranges.is_empty() {
            return;
        }
        self.update(id, |a, _| {
            let i = ranges
                .partition_point(|&(_, _, end)| end < a.offset)
                .min(ranges.len() - 1);
            let (block, start, end) = ranges[i];
            a.block_id = block;
            a.offset = a.offset.clamp(start, end) - start;
        });
    }

    pub(super) fn join(&mut self, left: &Value, right: &Value, prefix: usize) {
        if self.values.is_empty() {
            return;
        }
        let (Some(to), Some(from)) = (paragraph_id(left), paragraph_id(right)) else {
            return;
        };
        let prefix = prefix + self.deleted.get(&to).copied().unwrap_or(0);
        self.update(from, |a, _| {
            a.block_id = to;
            a.offset = a.offset.saturating_add(prefix);
        });
        if let Some(edges) = self.by_id.remove(&from) {
            self.by_id.entry(to).or_default().extend(edges);
        }
        let extra = self.deleted.remove(&from).unwrap_or(0);
        *self.deleted.entry(to).or_default() += extra;
    }
}
