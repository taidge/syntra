//! Word comments and bookmarks share endpoints in the physical run stream.
use super::*;
use std::collections::VecDeque;
use syntra_doc_engine::writer::{CommentAnchor, DocumentBookmark, DocumentComment, bookmark_name};

#[derive(Default)]
pub(super) struct Anchors {
    bookmark_starts: BTreeMap<u32, (String, CommentAnchor)>,
    bookmark_ends: HashMap<u32, CommentAnchor>,
    invalid_bookmark: bool,
    pending: Vec<(u32, Edge)>,
    previous: Option<CommentAnchor>,
    starts: HashMap<u32, CommentAnchor>,
    ends: HashMap<u32, CommentAnchor>,
    references: HashMap<u32, CommentAnchor>,
}

pub(super) enum Edge {
    BookmarkStart(String),
    BookmarkEnd,
    Start,
    End,
    Reference,
}

pub(super) fn bookmark(e: &BytesStart<'_>) -> Edge {
    if e.local_name().as_ref() == b"bookmarkStart" {
        Edge::BookmarkStart(attr_val(e, b"name").unwrap_or_default())
    } else {
        Edge::BookmarkEnd
    }
}

impl Anchors {
    // Markers between blocks bracket the next and previous paragraph.
    // Keep both edges of an empty bookmark on the same side of the gap.
    pub(super) fn between(&mut self, e: &BytesStart<'_>) -> Result<(), String> {
        let id = id(e)?;
        let edge = bookmark(e);
        if matches!(edge, Edge::BookmarkEnd)
            && self.bookmark_starts.contains_key(&id)
            && let Some(previous) = self.previous
        {
            self.insert(id, edge, previous);
        } else {
            self.pending.push((id, edge));
        }
        Ok(())
    }

    pub(super) fn paragraph(&mut self, first: Uuid, last: Uuid, length: usize) {
        for (id, edge) in std::mem::take(&mut self.pending) {
            self.insert(
                id,
                edge,
                CommentAnchor {
                    block_id: first,
                    offset: 0,
                },
            );
        }
        self.previous = Some(CommentAnchor {
            block_id: last,
            offset: length,
        });
    }

    pub(super) fn insert(&mut self, id: u32, edge: Edge, anchor: CommentAnchor) {
        match edge {
            Edge::BookmarkStart(name) => {
                self.invalid_bookmark |= self.bookmark_starts.insert(id, (name, anchor)).is_some();
                return;
            }
            Edge::BookmarkEnd => {
                self.invalid_bookmark |= self.bookmark_ends.insert(id, anchor).is_some();
                return;
            }
            Edge::Start => &mut self.starts,
            Edge::End => &mut self.ends,
            Edge::Reference => &mut self.references,
        }
        .insert(id, anchor);
    }

    pub(super) fn import(
        mut self,
        xml: &str,
        doc: &mut WriterDocument,
        path: &str,
        main_path: &str,
    ) -> Result<(), String> {
        if let Some(last) = self.previous {
            for (id, edge) in std::mem::take(&mut self.pending) {
                self.insert(id, edge, last);
            }
        }
        self.invalid_bookmark |= !self.pending.is_empty();
        let mut names = HashSet::new();
        for (id, (name, start)) in self.bookmark_starts {
            if let Some(end) = self.bookmark_ends.remove(&id)
                && bookmark_name(&name)
                && names.insert(name.to_lowercase())
            {
                doc.professional
                    .bookmarks
                    .push(DocumentBookmark { name, start, end });
            } else {
                self.invalid_bookmark = true;
            }
        }
        if self.invalid_bookmark || !self.bookmark_ends.is_empty() {
            doc.metadata.record_loss(Diagnostic::new(
                Category::Omission,
                main_path,
                "bookmark",
                "Invalid or unmatched bookmark range.",
            ));
        }
        let mut reader = Reader::from_str(xml);
        let mut ids = HashSet::new();
        let mut omitted = false;
        loop {
            match reader.read_event().map_err(|e| e.to_string())? {
                Event::Start(e) if e.local_name().as_ref() == b"comment" => {
                    let id = id(&e)?;
                    if !ids.insert(id) {
                        return Err(format!("Duplicate comment {id}"));
                    }
                    let mut text = String::new();
                    let mut paragraph = false;
                    loop {
                        match reader.read_event().map_err(|e| e.to_string())? {
                            Event::Start(t) if t.local_name().as_ref() == b"t" => {
                                text.push_str(&read_text_content(&mut reader, b"t")?)
                            }
                            Event::Start(t) | Event::Empty(t) => match t.local_name().as_ref() {
                                b"p" => {
                                    if paragraph {
                                        text.push('\n');
                                    }
                                    paragraph = true;
                                }
                                b"br" | b"cr" => text.push('\n'),
                                b"tab" => text.push('\t'),
                                _ => {}
                            },
                            Event::End(t) if t.local_name().as_ref() == b"comment" => break,
                            Event::Eof => return Err("Unclosed comment".into()),
                            _ => {}
                        }
                    }
                    let start = self.starts.remove(&id);
                    let end = self.ends.remove(&id);
                    let reference = self.references.remove(&id);
                    let Some(start) = start.or(end).or(reference) else {
                        omitted = true;
                        continue;
                    };
                    doc.professional.comments.push(DocumentComment {
                        id,
                        text,
                        start,
                        end: end.unwrap_or(start),
                        author: attr_val(&e, b"author").unwrap_or_default(),
                        timestamp: attr_val(&e, b"date")
                            .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
                            .map(|d| d.to_utc()),
                    });
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if omitted
            || !(self.starts.is_empty() && self.ends.is_empty() && self.references.is_empty())
        {
            doc.metadata.record_loss(Diagnostic::new(
                Category::Omission,
                path,
                "comment",
                "Unmatched comment or range endpoint omitted.",
            ));
        }
        Ok(())
    }
}

pub(super) fn id(e: &BytesStart<'_>) -> Result<u32, String> {
    attr_val(e, b"id")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Invalid comment id".into())
}

pub(super) fn xml(comments: &[DocumentComment]) -> String {
    let mut xml = String::from(
        r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    );
    for c in comments {
        let date = c
            .timestamp
            .map(|t| format!(r#" w:date="{}""#, t.to_rfc3339()))
            .unwrap_or_default();
        xml.push_str(&format!(
            r#"<w:comment w:id="{}" w:author="{}"{}>"#,
            c.id,
            escape_xml(&c.author),
            date
        ));
        for text in c.text.split('\n') {
            xml.push_str("<w:p>");
            write_text_run(&TextRun::default(), text, "t", Default::default(), &mut xml);
            xml.push_str("</w:p>");
        }
        xml.push_str("</w:comment>");
    }
    xml.push_str("</w:comments>");
    xml
}

#[derive(Default)]
pub(super) struct Ranges {
    paragraphs: HashMap<Uuid, Markers>,
    empty: Markers,
    order: usize,
}

impl Ranges {
    pub(super) fn new(
        comments: &[DocumentComment],
        bookmarks: &[DocumentBookmark],
    ) -> Result<Self, String> {
        let mut ranges = Self::default();
        let mut ids = HashSet::new();
        for c in comments {
            if !ids.insert(c.id) {
                return Err(format!("Duplicate comment {}", c.id));
            }
            for (anchor, end) in [(c.start, false), (c.end, true)] {
                ranges
                    .paragraphs
                    .entry(anchor.block_id)
                    .or_default()
                    .edges
                    .push_back((anchor.offset, end, Marker::Comment(c.id)));
            }
        }
        let mut names = HashSet::new();
        for (id, b) in bookmarks.iter().enumerate() {
            if !bookmark_name(&b.name) || !names.insert(b.name.to_lowercase()) {
                return Err("Invalid or duplicate bookmark name".into());
            }
            for (anchor, end) in [(b.start, false), (b.end, true)] {
                ranges
                    .paragraphs
                    .entry(anchor.block_id)
                    .or_default()
                    .edges
                    .push_back((anchor.offset, end, Marker::Bookmark(id, b.name.clone())));
            }
        }
        for p in ranges.paragraphs.values_mut() {
            p.edges.make_contiguous().sort_unstable();
        }
        Ok(ranges)
    }

    pub(super) fn at(&mut self, id: Option<Uuid>) -> &mut Markers {
        let Some(p) = id.and_then(|id| self.paragraphs.get_mut(&id)) else {
            return &mut self.empty;
        };
        self.order += 1;
        p.order = self.order;
        p
    }

    pub(super) fn validate(
        &self,
        comments: &[DocumentComment],
        bookmarks: &[DocumentBookmark],
    ) -> Result<(), String> {
        let position = |a: CommentAnchor| (self.paragraphs[&a.block_id].order, a.offset);
        for c in comments {
            if position(c.start) > position(c.end) {
                return Err(format!("Reversed comment range {}", c.id));
            }
        }
        for b in bookmarks {
            if position(b.start) > position(b.end) {
                return Err(format!("Reversed bookmark range {}", b.name));
            }
        }
        if self.paragraphs.values().any(|p| !p.edges.is_empty()) {
            return Err("Range endpoint is outside its paragraph".into());
        }
        Ok(())
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Marker {
    Comment(u32),
    Bookmark(usize, String),
}

#[derive(Default)]
pub(super) struct Markers {
    edges: VecDeque<(usize, bool, Marker)>,
    offset: usize,
    order: usize,
}

impl Markers {
    pub(super) fn emit(&mut self, xml: &mut String) {
        while self.edges.front().is_some_and(|e| e.0 == self.offset) {
            let (_, end, marker) = self.edges.pop_front().unwrap();
            match (marker,end) {
                (Marker::Comment(id), true) => xml.push_str(&format!(r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#)),
                (Marker::Comment(id), false) => xml.push_str(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#)),
                (Marker::Bookmark(id,_), true) => xml.push_str(&format!(r#"<w:bookmarkEnd w:id="{id}"/>"#)),
                (Marker::Bookmark(id,name), false) => xml.push_str(&format!(r#"<w:bookmarkStart w:id="{id}" w:name="{}"/>"#,escape_xml(&name))),
            }
        }
    }

    pub(super) fn write(
        &mut self,
        mut text: &str,
        xml: &mut String,
        mut write: impl FnMut(&str, &mut String),
    ) {
        if self.edges.is_empty() {
            write(text, xml);
            return;
        }
        while let Some(&(at, _, _)) = self.edges.front() {
            let Some((byte, _)) = text.char_indices().nth(at - self.offset) else {
                self.offset += text.chars().count();
                break;
            };
            if byte > 0 {
                write(&text[..byte], xml);
            }
            self.offset = at;
            self.emit(xml);
            text = &text[byte..];
        }
        if !text.is_empty() {
            write(text, xml);
        }
    }
}
