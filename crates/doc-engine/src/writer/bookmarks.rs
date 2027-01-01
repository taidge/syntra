//! Share one text buffer and one ordered field index across overlapping references.
//! A field is one object even when its current result is hidden or multi-digit.
use super::*;
use page_condition::FieldError::{self, Deferred, Invalid};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use table_references::{Area, Selection, address};

pub fn bookmark_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|c| c == '_' || c.is_alphabetic())
        && name.chars().count() <= 40
        && name.chars().all(|c| c == '_' || c.is_alphanumeric())
}

type Key = (Uuid, usize, usize);
pub(super) type Cell = (Key, bool);
pub(super) type Writes = HashMap<String, BTreeMap<usize, Option<i64>>>;

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct BookmarkRanges {
    text: String,
    fields: Vec<(usize, Option<Key>)>,
    named: HashMap<String, Range<usize>>,
    cells: BTreeMap<Key, Range<usize>>,
    headers: HashMap<Uuid, usize>,
    tables: BTreeMap<usize, Uuid>,
    numbers: NumberIndex,
}

// One offset per numbered paragraph. Only bookmark targets retain formatted
// tokens. An intervening sibling starts a new context even after a restart
// has given it exactly the same visible number.
#[derive(Default, Debug, PartialEq, Eq)]
struct NumberIndex {
    starts: HashMap<usize, [Vec<usize>; 9]>,
    targets: BTreeMap<usize, ParagraphNumber>,
}

#[derive(Debug, PartialEq, Eq)]
struct ParagraphNumber {
    end: usize,
    series: usize,
    level: usize,
    layers: Vec<NumberLayer>,
}

#[derive(Debug, PartialEq, Eq)]
struct NumberLayer {
    label: String,
    tokens: Vec<(usize, Range<usize>)>,
}

impl NumberIndex {
    fn record(
        &mut self,
        range: Range<usize>,
        pos: ListPosition,
        levels: &[ListLevel],
        counts: &ListCounters,
        language: Option<&str>,
    ) {
        // A child template can already contain its parents (e.g. %1.%2).
        // Add only the preceding levels that are absent from the label.
        let mut layers = Vec::new();
        let mut next = pos.level + 1;
        while next > 0 {
            next -= 1;
            let mut tokens = Vec::new();
            let label = counts.label(
                levels,
                next,
                language,
                |_, _| {},
                |n, r| tokens.push((n, r)),
            );
            if let Some(label) = label
                && let Some(first) = tokens.iter().map(|(n, _)| *n).min()
            {
                next = first as u32;
                layers.push(NumberLayer { label, tokens });
            } else if next == pos.level {
                return;
            }
        }
        self.targets.insert(
            range.start,
            ParagraphNumber {
                end: range.end,
                series: pos.series,
                level: pos.level as usize,
                layers,
            },
        );
    }

    fn render(
        &self,
        target: usize,
        source: Option<usize>,
        style: &ReferenceNumber,
    ) -> Option<String> {
        let (&start, paragraph) = self.targets.range(..=target).next_back()?;
        if target > paragraph.end {
            return None;
        }
        let mut from = 0;
        if let ReferenceContext::Relative = style.context
            && let Some(at) = source
        {
            for starts in &self.starts[&paragraph.series][..paragraph.level] {
                if starts.partition_point(|&p| p <= start) != starts.partition_point(|&p| p <= at) {
                    break;
                }
                from += 1;
            }
        }
        let mut result = String::new();
        let literal = |out: &mut String, text: &str| {
            if style.trim {
                out.extend(
                    text.chars()
                        .filter(|c| !c.is_alphanumeric() && !c.is_whitespace()),
                );
            } else {
                out.push_str(text);
            }
        };
        let layers = if matches!(style.context, ReferenceContext::Current) {
            &paragraph.layers[..1]
        } else {
            &paragraph.layers[..]
        };
        for layer in layers.iter().rev() {
            let mut previous = None;
            for (level, r) in &layer.tokens {
                if *level < from {
                    continue;
                }
                if let Some(end) = previous {
                    literal(&mut result, &layer.label[end..r.start]);
                } else if r == &layer.tokens[0].1 {
                    literal(&mut result, &layer.label[..r.start]);
                }
                result.push_str(&layer.label[r.clone()]);
                previous = Some(r.end);
            }
            if let Some(end) = previous {
                literal(&mut result, &layer.label[end..]);
            }
        }
        Some(result.trim_end().trim_end_matches('.').to_owned())
    }
}

impl BookmarkRanges {
    fn build(doc: &WriterDocument, locate_cells: bool) -> Result<Self, String> {
        let bookmarks = &doc.professional.bookmarks;
        let mut index = Self::default();
        if !locate_cells && bookmarks.is_empty() {
            return Ok(index);
        }
        let targets: std::collections::HashSet<_> =
            bookmarks.iter().map(|b| b.start.block_id).collect();
        let mut counters = HashMap::<usize, ListCounters>::new();
        let mut positions = HashMap::new();
        let mut first = true;
        for (_, blocks) in doc.field_stories() {
            WriterDocument::walk_paragraphs(
                blocks,
                locate_cells,
                None,
                &mut |id, _, runs, cell, layout| {
                    if !first {
                        index.text.push('\r');
                    }
                    first = false;
                    let start = index.text.len();
                    for run in runs {
                        if run.field.is_some() {
                            index.fields.push((index.text.len(), cell.map(|c| c.0)));
                        }
                        index.text.push_str(&run.text);
                    }
                    let end = index.text.len();
                    if let Some(id) = id
                        && !bookmarks.is_empty()
                    {
                        positions.insert(id, start..end);
                        if let Some(layout) = layout
                            && let Some(pos) = layout.numbering
                            && let Some(levels) = doc.professional.list_series.get(pos.series)
                        {
                            let counts = counters.entry(pos.series).or_default();
                            if counts.step(levels, pos.level).is_some() {
                                index.numbers.starts.entry(pos.series).or_default()
                                    [pos.level as usize]
                                    .push(start);
                                if targets.contains(&id) {
                                    index.numbers.record(
                                        start..end,
                                        pos,
                                        levels,
                                        counts,
                                        layout.label_language.as_deref(),
                                    );
                                }
                            }
                        }
                    }
                    if let Some((key, header)) = cell {
                        let (table, row, _) = key;
                        index.tables.insert(start, table);
                        if header {
                            index.headers.insert(table, row);
                        }
                        index
                            .cells
                            .entry(key)
                            .and_modify(|range| range.end = end)
                            .or_insert(start..end);
                    }
                },
            )?;
        }
        let endpoint = |a: CommentAnchor| {
            let r = positions.get(&a.block_id)?;
            let mut chars = index.text[r.clone()].chars();
            if a.offset > 0 {
                chars.nth(a.offset - 1)?;
            }
            Some(r.end - chars.as_str().len())
        };
        for b in bookmarks {
            if let (Some(start), Some(end)) = (endpoint(b.start), endpoint(b.end))
                && start <= end
            {
                index.named.insert(b.name.to_lowercase(), start..end);
            }
        }
        Ok(index)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.named.is_empty() && self.cells.is_empty()
    }

    fn ordinals(&self, range: &Range<usize>) -> Range<usize> {
        let at = |byte| self.fields.partition_point(|&(p, _)| p < byte);
        at(range.start)..at(range.end)
    }

    pub(super) fn lookup(
        &self,
        writes: &Writes,
        name: &str,
        bookmark: &str,
    ) -> Option<Option<i64>> {
        let range = self.named.get(&bookmark.to_lowercase())?;
        writes
            .get(name)?
            .range(self.ordinals(range))
            .next()
            .map(|(_, n)| *n)
    }
}

pub(super) enum Target<'a> {
    Name(&'a str),
    Qualified(&'a str, &'a str),
}

pub(super) struct Reader<'a> {
    pub ranges: &'a BookmarkRanges,
    pub source: Option<usize>,
    pub values: &'a [String],
    pub budget: &'a mut usize,
}

impl Reader<'_> {
    fn source_cell(&self) -> Option<Key> {
        self.ranges.fields.get(self.source?)?.1
    }

    fn table(&self, name: &str) -> Result<Uuid, FieldError> {
        let bounds = self.ranges.named.get(&name.to_lowercase()).ok_or(Invalid)?;
        self.ranges
            .tables
            .range(bounds.clone())
            .next()
            .map(|(_, id)| *id)
            .ok_or(Invalid)
    }

    pub fn reference(
        &mut self,
        name: &str,
        position: bool,
        number: Option<&ReferenceNumber>,
    ) -> Result<String, FieldError> {
        let ranges = self.ranges;
        let range = ranges.named.get(&name.to_lowercase()).ok_or(Invalid)?;
        if !position && number.is_none() {
            return self.text(range);
        }
        let at = self.source.and_then(|i| ranges.fields.get(i)).map(|f| f.0);
        let mut result = match number {
            Some(style) => ranges
                .numbers
                .render(range.start, at, style)
                .ok_or(Invalid)?,
            None => String::new(),
        };
        if position {
            let at = at.ok_or(Invalid)?;
            let word = if at < range.start {
                "below"
            } else if at >= range.end {
                "above"
            } else {
                return Err(Invalid);
            };
            if !result.is_empty() {
                result.push(' ');
            }
            result.push_str(word);
        }
        Ok(result)
    }

    pub fn resolve(&mut self, target: Target<'_>) -> Result<String, FieldError> {
        let ranges = self.ranges;
        let bounds = match target {
            Target::Qualified(table, name) => {
                let table = self.table(table)?;
                let (row, col) = address(name).ok_or(Invalid)?;
                ranges.cells.get(&(table, row, col))
            }
            Target::Name(name) => match self.source_cell().zip(address(name)) {
                Some(((table, _, _), (row, col))) => ranges.cells.get(&(table, row, col)),
                None => ranges.named.get(&name.to_lowercase()),
            },
        }
        .ok_or(Invalid)?;
        self.text(bounds)
    }

    fn text(&mut self, range: &Range<usize>) -> Result<String, FieldError> {
        let budget = &mut *self.budget;
        *budget = budget.checked_sub(1).ok_or(Invalid)?;
        let mut output = String::new();
        let mut append = |s: &str| {
            *budget = budget.checked_sub(s.len()).ok_or(Invalid)?;
            output.push_str(s);
            Ok(())
        };
        let mut prev = range.start;
        let fields = self.ranges.ordinals(range);
        if self.source.is_some_and(|ordinal| fields.contains(&ordinal)) {
            return Err(Invalid);
        }
        for i in fields {
            let byte = self.ranges.fields[i].0;
            append(&self.ranges.text[prev..byte])?;
            let value = self.values.get(i).ok_or(Deferred)?;
            if value == OBJECT {
                return Err(Deferred);
            }
            if value == "!Calculation Error" {
                return Err(Invalid);
            }
            append(value)?;
            prev = byte + OBJECT.len();
        }
        append(&self.ranges.text[prev..range.end])?;
        Ok(output)
    }

    pub fn numbers(
        &mut self,
        selection: Selection,
        symbols: FieldSymbols,
    ) -> Result<Vec<f64>, FieldError> {
        let source = self.source_cell();
        let table = match selection.table {
            Some(name) => self.table(&name)?,
            None => source.ok_or(Invalid)?.0,
        };
        let mut numbers = Vec::new();
        let ranges = self.ranges;
        let (start, end) = match selection.area {
            Area::Rectangle { start, end } => (start, end),
            Area::Current { row } => {
                let (_, r, c) = source.ok_or(Invalid)?;
                if row {
                    ((r, 1), (r, usize::MAX))
                } else {
                    ((1, c), (usize::MAX, c))
                }
            }
            Area::Direction { vertical, forward } => {
                let (_, mut row, mut col) = source.ok_or(Invalid)?;
                let headers = ranges.headers.get(&table).copied().unwrap_or(0);
                loop {
                    let i = if vertical { &mut row } else { &mut col };
                    *i = if forward { *i + 1 } else { *i - 1 };
                    if row <= headers {
                        break;
                    }
                    let Some(bounds) = ranges.cells.get(&(table, row, col)) else {
                        break;
                    };
                    let text = self.text(bounds)?;
                    if let Some(n) = symbols.parse(&text) {
                        numbers.push(n);
                    } else if numbers.is_empty() && text.trim().is_empty() {
                        numbers.push(0.);
                    } else {
                        break;
                    }
                }
                return Ok(numbers);
            }
        };
        // Scan only stored owners. No allocation depends on requested dimensions.
        for (&key, bounds) in ranges
            .cells
            .range((table, start.0, start.1)..=(table, end.0, end.1))
        {
            if key.2 < start.1 || key.2 > end.1 || Some(key) == source {
                continue;
            }
            if let Some(n) = symbols.parse(&self.text(bounds)?) {
                numbers.push(n);
            }
        }
        Ok(numbers)
    }
}

impl WriterDocument {
    /// Field ordinals index the body, then each note part in reference order.
    /// Separate streams keep note text out of body bookmarks and table cells.
    pub fn field_stories(&self) -> impl Iterator<Item = (Option<NoteKind>, &[Block])> {
        let mut notes = self.notes();
        notes.sort_by_key(|n| n.kind);
        std::iter::once((None, self.body.as_slice())).chain(
            notes
                .into_iter()
                .map(|n| (Some(n.kind), n.blocks.as_slice())),
        )
    }

    pub fn evaluate_fields<'a>(
        &self,
        track: bool,
        mut counters: impl FnMut(&FieldRun) -> PageCounters<'a>,
    ) -> Result<(Vec<String>, Option<SequenceIndex>), String> {
        let mut events = Vec::new();
        // A running field may use a table qualified by its bookmark.
        let mut locate_cells = !self.professional.bookmarks.is_empty();
        let mut invalid = false;
        enum Event<'a, 'p> {
            Story,
            Heading(u8),
            Field(&'a FieldRun, PageCounters<'p>),
        }
        let mut previous = None;
        for (kind, blocks) in self.field_stories() {
            if kind != previous {
                events.push(Event::Story);
                previous = kind;
            }
            Self::visit_paragraphs(blocks, &mut |_, level, runs| {
                if level > 0 {
                    events.push(Event::Heading(level));
                }
                for run in runs {
                    if let Some(field) = run.field.as_deref() {
                        invalid |=
                            run.text != OBJECT || run.picture.is_some() || run.note.is_some();
                        locate_cells = locate_cells || field.may_read_cell();
                        events.push(Event::Field(field, counters(field)));
                    }
                }
            });
        }
        if invalid {
            return Err("Invalid inline field run".into());
        }
        let ranges = BookmarkRanges::build(self, locate_cells)?;
        SequenceState::evaluate(track, ranges, |state| {
            let mut values = Vec::with_capacity(events.len());
            for event in &events {
                match *event {
                    Event::Story => state.start_note_part(),
                    Event::Field(run, counters) => values.push(state.render(run, counters)?),
                    Event::Heading(level) => state.heading(level),
                }
            }
            Ok(values)
        })
    }
}
