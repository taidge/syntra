//! A fresh sequence state belongs to each layout pass. Evaluate the body
//! in reading order, visiting repeated table headers only at their source.
use super::page_condition::FieldError;
use super::*;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SequenceAction {
    Next,
    Repeat,
    Restart(i32),
    AfterHeading(u8),
    Bookmark(String),
}

impl SequenceAction {
    fn writes(&self) -> bool {
        !matches!(self, Self::Repeat | Self::Bookmark(_))
    }
}

pub fn sequence_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// End-of-page values, independent of section restarts. One entry per
/// changed sequence and physical page, even with several writes on a page.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct SequenceIndex {
    pages: HashMap<String, BTreeMap<usize, i64>>,
    ranges: BookmarkRanges,
    writes: bookmarks::Writes,
    values: Vec<String>,
}

impl SequenceIndex {
    pub(super) fn reader<'a>(
        &'a self,
        source: Option<usize>,
        budget: &'a mut usize,
    ) -> bookmarks::Reader<'a> {
        bookmarks::Reader {
            ranges: &self.ranges,
            source,
            values: &self.values,
            budget,
        }
    }
    pub(super) fn named(&self, name: &str, bookmark: &str) -> Option<Option<i64>> {
        self.ranges.lookup(&self.writes, name, bookmark)
    }
    pub(super) fn preceding(&self, name: &str, page: usize) -> Option<i64> {
        self.pages
            .get(name)?
            .range(..=page)
            .next_back()
            .map(|(_, n)| *n)
    }
}

#[derive(Default)]
pub struct SequenceState {
    index: Option<SequenceIndex>,
    previous: bookmarks::Writes,
    read_bookmark: bool,
    read_text: bool,
    changed: bool,
    unresolved: bool,
    ordinal: usize,
    in_notes: bool,
    // A heading can reset many sequences. Track its position once and
    // compare lazily when the next field asks for a heading-level reset.
    headings: [usize; 9],
    // None means an unpaginated export could not choose the IF branch
    // that writes this counter. A restart makes its value known again.
    last: HashMap<String, (Option<i64>, usize)>,
    position: usize,
    result_bytes: usize,
}

impl FieldRun {
    fn any(&self, test: &mut impl FnMut(&Self) -> bool) -> bool {
        if test(self) {
            return true;
        }
        match self {
            Self::Formula { parts, .. } => parts.iter().any(|r| r.any(test)),
            Self::If(c) => c
                .left
                .runs
                .iter()
                .chain(&c.right.runs)
                .chain(&c.yes)
                .chain(&c.no)
                .any(|r| r.any(test)),
            _ => false,
        }
    }

    pub(super) fn may_read_cell(&self) -> bool {
        self.any(&mut |run| match run {
            Self::If(c) => [&c.left, &c.right]
                .into_iter()
                .any(|op| op.reference().is_some()),
            Self::Formula { .. } => true,
            _ => false,
        })
    }

    pub fn needs_pagination(&self) -> bool {
        self.any(&mut |run| matches!(run, Self::Field { .. }))
    }

    pub fn writes_sequence(&self) -> bool {
        matches!(self, Self::Sequence { action, .. } if action.writes())
    }

    pub fn needs_location(&self, track_sequences: bool) -> bool {
        self.any(&mut |run| {
            (track_sequences && run.writes_sequence())
                || matches!(
                    run,
                    Self::Field {
                        kind: PageField::Page | PageField::SectionPages,
                        ..
                    }
                )
        })
    }

    pub fn reads_sequence(&self) -> bool {
        self.any(&mut |run| match run {
            Self::Sequence { .. } => true,
            Self::Field {
                format: Some(PageFormat::Picture(fmt)),
                ..
            }
            | Self::Formula {
                format: Some(PageFormat::Picture(fmt)),
                ..
            } => fmt.contains('`'),
            _ => false,
        })
    }

    pub fn supported_in_body(&self) -> bool {
        !matches!(self, Self::Text(_))
    }
}

impl SectionLayout {
    pub fn uses_body_sequences(&self) -> bool {
        [
            &self.header,
            &self.footer,
            &self.first_header,
            &self.first_footer,
            &self.even_header,
            &self.even_footer,
        ]
        .into_iter()
        .flatten()
        .flat_map(|text| &text.paragraphs)
        .flat_map(|p| &p.runs)
        .any(|r| r.value.reads_sequence())
    }
}

impl SequenceState {
    /// Forward references can affect IF branches that in turn write a
    /// sequence. Rebuild from scratch until the referenced writes settle.
    pub(super) fn evaluate(
        track: bool,
        mut ranges: BookmarkRanges,
        mut render: impl FnMut(&mut Self) -> Result<Vec<String>, String>,
    ) -> Result<(Vec<String>, Option<SequenceIndex>), String> {
        let mut previous = bookmarks::Writes::default();
        let mut results = Vec::new();
        for _ in 0..8 {
            let mut state = Self::for_layout(track || !ranges.is_empty());
            if let Some(index) = &mut state.index {
                index.ranges = ranges;
                index.values = results;
            }
            state.previous = previous;
            let values = render(&mut state)?;
            let Some(index) = state.index else {
                return Ok((values, None));
            };
            if (!state.read_bookmark || index.writes == state.previous)
                && (!state.read_text || !state.changed)
            {
                if state.unresolved {
                    return Err("Circular Writer field reference".into());
                }
                return Ok((values, Some(index)));
            }
            results = index.values;
            previous = index.writes;
            ranges = index.ranges;
        }
        Err("Writer bookmark dependencies did not stabilize".into())
    }

    pub fn for_layout(track: bool) -> Self {
        Self {
            index: track.then(SequenceIndex::default),
            ..Self::default()
        }
    }

    pub fn index(&self) -> Option<&SequenceIndex> {
        self.index.as_ref()
    }

    pub(super) fn start_note_part(&mut self) {
        self.in_notes = true;
        self.last.clear();
        self.position = 0;
        self.headings.fill(0);
    }

    pub fn heading(&mut self, level: u8) {
        if (1..=9).contains(&level) {
            self.position += 1;
            self.headings[usize::from(level - 1)] = self.position;
        }
    }

    pub(super) fn resolve<'a>(
        &self,
        format: &'a PageFormat,
    ) -> Result<Cow<'a, PageFormat>, FieldError> {
        format.resolve_sequences(|name| self.last.get(name).map(|(v, _)| *v))
    }
}

impl PageFormat {
    pub fn supported_picture(&self, symbols: FieldSymbols) -> bool {
        self.resolve_sequences(|_| Some(Some(1)))
            .ok()
            .is_some_and(|fmt| fmt.render(1, symbols).is_some())
    }

    // Only unquoted backtick pairs are references. Quote the digits to
    // prevent zeroes in a sequence value becoming picture placeholders.
    pub(super) fn resolve_sequences(
        &self,
        lookup: impl Fn(&str) -> Option<Option<i64>>,
    ) -> Result<Cow<'_, PageFormat>, FieldError> {
        let format = self;
        let PageFormat::Picture(pattern) = format else {
            return Ok(Cow::Borrowed(format));
        };
        if !pattern.contains('`') || pattern.len() > 256 {
            return Ok(Cow::Borrowed(format));
        }
        let mut text = String::new();
        let mut quoted = false;
        let mut chars = pattern.chars();
        while let Some(c) = chars.next() {
            if c == '\'' {
                quoted = !quoted;
            }
            if c != '`' || quoted {
                text.push(c);
                continue;
            }
            let Some((name, rest)) = chars.as_str().split_once('`') else {
                return Ok(Cow::Borrowed(format));
            };
            if !sequence_name(name) {
                return Ok(Cow::Borrowed(format));
            }
            text.push('\'');
            if let Some(value) = lookup(&name.to_ascii_lowercase()) {
                text.push_str(&value.ok_or(FieldError::Deferred)?.to_string());
            } else {
                text.push_str("!Undefined sequence");
            }
            text.push('\'');
            chars = rest.chars();
        }
        Ok(Cow::Owned(PageFormat::Picture(text)))
    }
}

impl SequenceState {
    pub(super) fn reader<'a>(
        &'a mut self,
        budget: &'a mut usize,
    ) -> Result<bookmarks::Reader<'a>, FieldError> {
        self.read_text = true;
        Ok(self
            .index
            .as_ref()
            .ok_or(FieldError::Invalid)?
            .reader(Some(self.ordinal - 1), budget))
    }

    pub(super) fn defer_branches(&mut self, test: &PageCondition) {
        for part in test.yes.iter().chain(&test.no) {
            part.any(&mut |run| {
                if let FieldRun::Sequence { name, action, .. } = run
                    && action.writes()
                {
                    self.position += 1;
                    self.last
                        .insert(name.to_ascii_lowercase(), (None, self.position));
                }
                false
            });
        }
    }

    pub(super) fn sequence(
        &mut self,
        name: &str,
        action: &SequenceAction,
        hidden: bool,
        format: Option<&PageFormat>,
        counters: PageCounters<'_>,
    ) -> Result<String, FieldError> {
        if !sequence_name(name) {
            return Ok("!Invalid sequence".into());
        }
        let key = name.to_ascii_lowercase();
        let previous = self.last.get(&key).copied();
        let value = match action {
            SequenceAction::Repeat => match previous {
                Some((n, _)) => n,
                None => return Ok("!Undefined sequence".into()),
            },
            SequenceAction::Bookmark(bookmark) => {
                self.read_bookmark = true;
                let Some(value) = self
                    .index
                    .as_ref()
                    .and_then(|idx| idx.ranges.lookup(&self.previous, &key, bookmark))
                else {
                    return Ok("!Bookmark not defined".into());
                };
                value
            }
            SequenceAction::Restart(n) => Some(i64::from(*n)),
            SequenceAction::AfterHeading(level) => {
                let Some(&heading) = self.headings.get(usize::from(level.wrapping_sub(1))) else {
                    return Ok("!Invalid heading level".into());
                };
                previous
                    .filter(|&(_, pos)| pos > heading)
                    .map_or(Some(1), |(n, _)| n.map(|v| v + 1))
            }
            SequenceAction::Next => previous.map_or(Some(1), |(n, _)| n.map(|v| v + 1)),
        };
        // A picture references the preceding item, even for a SEQ
        // that advances the same counter.
        let format = format.map(|fmt| self.resolve(fmt)).transpose();
        if action.writes() {
            if let Some(index) = &mut self.index
                && !index.ranges.is_empty()
            {
                index
                    .writes
                    .entry(key.clone())
                    .or_default()
                    .insert(self.ordinal - 1, value);
            }
            self.position += 1;
            if let (Some(index), Some(n)) = (&mut self.index, value)
                && !self.in_notes
                && counters.physical != 0
            {
                index
                    .pages
                    .entry(key.clone())
                    .or_default()
                    .insert(counters.physical, n);
            }
            self.last.insert(key, (value, self.position));
        }
        Self::label(value, hidden, format?.as_deref(), counters.symbols)
    }

    pub(super) fn label(
        value: Option<i64>,
        hidden: bool,
        format: Option<&PageFormat>,
        symbols: FieldSymbols,
    ) -> Result<String, FieldError> {
        if hidden && !matches!(format, Some(PageFormat::General(_))) {
            return Ok(String::new());
        }
        let value = value.ok_or(FieldError::Deferred)?;
        Ok(format
            .and_then(|fmt| fmt.formula(value as f64, symbols))
            .unwrap_or_else(|| value.to_string()))
    }

    pub fn render_run(
        &mut self,
        run: &TextRun,
        counters: PageCounters<'_>,
    ) -> Result<Option<String>, String> {
        let Some(field) = run.field.as_deref() else {
            return Ok(None);
        };
        if run.text != OBJECT || run.picture.is_some() || run.note.is_some() {
            return Err("Invalid inline field run".into());
        }
        self.render(field, counters).map(Some)
    }

    /// Zero is reserved for text exports with no physical layout.
    pub fn render(
        &mut self,
        field: &FieldRun,
        counters: PageCounters<'_>,
    ) -> Result<String, String> {
        if !field.supported_in_body() {
            return Err("Unsupported inline field".into());
        }
        self.ordinal += 1;
        let text = counters.render(field, Some(self));
        // Earlier fields already have their current value. Keep the tail from
        // the last pass for forward reads, so a running total of any length
        // does not require a separate full-document pass for every row.
        if let Some(index) = &mut self.index
            && !index.ranges.is_empty()
        {
            if let Some(previous) = index.values.get_mut(self.ordinal - 1) {
                if *previous != text {
                    self.changed = true;
                    previous.clone_from(&text);
                }
            } else {
                self.changed = true;
                index.values.push(text.clone());
            }
        }
        self.unresolved |= counters.total != 0 && text == OBJECT;
        self.result_bytes = self.result_bytes.saturating_add(text.len());
        if self.result_bytes > crate::MAX_DOCUMENT_CONTENT_BYTES {
            return Err("Field results exceed the document budget".into());
        }
        Ok(text)
    }
}

impl WriterDocument {
    /// Flatten a reviewed copy for text formats that have no physical pages.
    /// Unresolved results remain objects, never guessed page counts.
    pub fn bind_body_fields(self) -> Result<Self, String> {
        let (values, _) = self.evaluate_fields(false, |_| PageCounters {
            symbols: self.professional.field_symbols,
            ..Default::default()
        })?;
        self.bind_field_values(values)
    }

    /// Consume field results in evaluate_fields story order, including notes.
    pub fn bind_field_values(mut self, values: Vec<String>) -> Result<Self, String> {
        let mut binder = BodyBinder {
            values: values.into_iter(),
            part: None,
        };
        binder.blocks(&mut self.body)?;
        for kind in [NoteKind::Footnote, NoteKind::Endnote] {
            if binder.values.len() == 0 {
                break;
            }
            binder.part = Some(kind);
            binder.blocks(&mut self.body)?;
        }
        if binder.values.len() != 0 {
            return Err("Unused Writer field results".into());
        }
        Ok(self)
    }
}

struct BodyBinder {
    values: std::vec::IntoIter<String>,
    part: Option<NoteKind>,
}

impl BodyBinder {
    fn blocks(&mut self, blocks: &mut [Block]) -> Result<(), String> {
        for block in blocks {
            match block {
                Block::Paragraph(p) => self.runs(&mut p.runs)?,
                Block::Heading(h) => {
                    self.runs(&mut h.runs)?;
                }
                Block::List(l) => self.items(&mut l.items)?,
                Block::Table(t) => {
                    for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                        self.blocks(&mut cell.blocks)?;
                    }
                }
                Block::Blockquote(q) => self.blocks(&mut q.blocks)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn items(&mut self, items: &mut [ListItem]) -> Result<(), String> {
        for item in items {
            self.runs(&mut item.runs)?;
            self.items(&mut item.children)?;
        }
        Ok(())
    }

    fn runs(&mut self, runs: &mut [TextRun]) -> Result<(), String> {
        for r in runs {
            if let Some(kind) = self.part {
                if let Some(note) = r.note.as_mut().filter(|n| n.kind == kind) {
                    self.part = None;
                    self.blocks(&mut note.blocks)?;
                    self.part = Some(kind);
                }
            } else if r.field.take().is_some() {
                r.text = self.values.next().ok_or("Missing Writer field result")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SequenceAction::*;

    #[test]
    fn sequence_headings_restart_only_the_requested_level_and_repeat_never_advances() {
        assert!(sequence_name(&"Z".repeat(40)));
        for invalid in ["", "_name", "1", "a-b", &"a".repeat(41)] {
            assert!(!sequence_name(invalid));
        }
        let mut state = SequenceState::default();
        fn seq(
            name: &str,
            action: SequenceAction,
            hidden: bool,
            picture: Option<PageFormat>,
        ) -> FieldRun {
            FieldRun::Sequence {
                name: name.into(),
                action,
                hidden,
                format: picture,
            }
        }
        let render = |s: &mut SequenceState, f| {
            s.render(
                &f,
                PageCounters {
                    total: 8,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let reset = seq("A_b", AfterHeading(2), false, None);
        let repeat = seq("a_B", Repeat, false, None);
        assert_eq!(render(&mut state, repeat.clone()), "!Undefined sequence");
        assert_eq!(render(&mut state, seq("A_B", Restart(8), true, None)), "");
        state.heading(1);
        assert_eq!(render(&mut state, reset.clone()), "9");
        assert_eq!(
            render(
                &mut state,
                seq("A_b", Next, true, Some(PageFormat::General("ROMAN".into())))
            ),
            "X"
        );
        assert_eq!(render(&mut state, seq("B", Next, false, None)), "1");
        let picture = PageFormat::Picture("00'/'`a_B`'/'`B`' `B`'".into());
        assert_eq!(
            render(
                &mut state,
                FieldRun::Field {
                    kind: PageField::NumPages,
                    format: Some(picture)
                }
            ),
            "08/10/1 `B`"
        );
        assert_eq!(
            render(
                &mut state,
                seq(
                    "A_b",
                    Next,
                    false,
                    Some(PageFormat::Picture("0'/'`A_B`".into()))
                )
            ),
            "11/10"
        );
        state.heading(2);
        assert_eq!(render(&mut state, repeat), "11");
        assert_eq!(render(&mut state, reset.clone()), "1");
        assert_eq!(render(&mut state, reset), "2");
        assert_eq!(render(&mut state, seq("B", Next, false, None)), "2");
    }
}
