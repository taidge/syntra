//! Encoded inverse commands. No history entry owns a workbook snapshot.
use super::*;
use serde_json::Value;
use std::{collections::VecDeque, rc::Rc};

pub(super) const HISTORY_LIMIT: usize = 100;

#[cfg(test)]
thread_local! {
    pub(super) static AXIS_REPLAYS: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
}

#[derive(Clone, Default)]
pub(super) struct History {
    pub(super) entries: VecDeque<Entry>,
    pub(super) bytes: usize,
    pub(super) notice: Option<&'static str>,
    // An entry keeps its payloads alive while their Rc addresses are indexed.
    payloads: HashMap<*const Value, (usize, usize)>,
}
#[derive(Clone)]
pub(super) struct Entry {
    scope: Scope,
    delta: Rc<[u8]>,
}
#[derive(Clone)]
enum Scope {
    Cells,
    Merges(usize),
    Rows(usize),
    Move(usize, usize),
    Structure(Option<Media>),
}

#[derive(Clone)]
struct Media {
    id: uuid::Uuid,
    drawings: Rc<grid::Drawings>,
    bytes: usize,
}
impl Entry {
    fn fixed_bytes(&self) -> usize {
        self.delta.len()
            + match &self.scope {
                Scope::Structure(Some(media)) => media.bytes,
                _ => 0,
            }
    }

    fn payloads(&self) -> impl Iterator<Item = &Rc<Value>> {
        match &self.scope {
            Scope::Structure(Some(media)) => Some(media.drawings.payloads.values()),
            _ => None,
        }
        .into_iter()
        .flatten()
    }
}
// Charge serialized payload size without allocating a second media buffer.
fn encoded_size(field: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, field).expect("drawing payload");
    count.0
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Delta {
    cells: Vec<(CellKey, Option<String>)>,
    styles: Vec<(CellKey, Option<CellStyle>)>,
}
fn restore<T: GridValue>(map: &mut Grid<T>, changes: Vec<(CellKey, Option<T>)>) {
    for (key, value) in changes {
        if let Some(v) = value {
            map.insert(key, v);
        } else {
            map.remove(&key);
        }
    }
}
fn encode(value: &impl serde::Serialize) -> Rc<[u8]> {
    serde_json::to_vec(value).expect("Calc history").into()
}

pub(super) enum PeerCell {
    Deleted,
    Value,
    Formula(String),
}
pub(super) fn moved_index(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < i && i <= to {
        i - 1
    } else if to <= i && i < from {
        i + 1
    } else {
        i
    }
}

fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) {
    let item = items.remove(from);
    items.insert(to, item);
}
// Adjacent tab moves share a contiguous version trail. Store only the
// discarded head or the appended step, including at the rolling limit.
#[derive(serde::Serialize, serde::Deserialize)]
enum MoveStamp {
    Pop(Vec<Value>),
    Push(usize, Value),
    Replace(Option<Value>),
}

impl MoveStamp {
    fn inverse(old: Option<Value>, next: &Option<Value>) -> Self {
        if let (Some(Value::Array(a)), Some(Value::Array(b))) = (&old, next) {
            if let Some((_, prefix)) = b.split_last()
                && a.ends_with(prefix)
            {
                return Self::Pop(a[..a.len() - prefix.len()].to_vec());
            }
            if let Some((last, prefix)) = a.split_last()
                && b.ends_with(prefix)
            {
                return Self::Push(b.len() - prefix.len(), last.clone());
            }
        }
        Self::Replace(old)
    }
    fn restore(self, current: &Value) -> Option<Value> {
        match self {
            Self::Replace(old) => old,
            Self::Pop(mut head) => {
                let (_, prefix) = current.as_array()?.split_last()?;
                head.extend_from_slice(prefix);
                Some(Value::Array(head))
            }
            Self::Push(skip, step) => {
                let mut next = current.as_array()?.get(skip..)?.to_vec();
                next.push(step);
                Some(Value::Array(next))
            }
        }
    }
}

#[path = "axis_projection.rs"]
mod axis_projection;
use axis_projection::{project_endpoint, project_sort, transport_slots};

#[test]
fn replay_difference_keeps_native_layers_distinct() {
    let mut original = Book::default();
    original.hydrate(serde_json::json!(syntra_doc_engine::Workbook::new(
        "Test".into()
    )));
    let id = original.snapshot.cells.ids()[0];
    let mut copy = original.clone();
    Rc::make_mut(&mut copy.content).layout["collaboration_structure"] = "new-version".into();
    assert_eq!(replay_difference(&copy, &original), None);
    Rc::make_mut(&mut copy.content)
        .records
        .insert((0, 0, 0), Rc::new(serde_json::json!({"note":"metadata"})));
    assert_eq!(
        replay_difference(&copy, &original),
        Some("calc.history_records")
    );
    let mut copy = original.clone();
    Rc::make_mut(&mut copy.content)
        .drawings
        .insert(id, Rc::new(grid::Drawings::default()));
    assert_eq!(
        replay_difference(&copy, &original),
        Some("calc.history_drawings")
    );
    let mut copy = original.clone();
    copy.snapshot.sheets[0].push('2');
    assert_eq!(
        replay_difference(&copy, &original),
        Some("calc.history_layout")
    );
}

fn replay_difference(replay: &Book, expected: &Book) -> Option<&'static str> {
    if replay.snapshot.cells != expected.snapshot.cells
        || replay.snapshot.styles != expected.snapshot.styles
    {
        return Some("calc.history_cells");
    }
    if replay.content.records != expected.content.records {
        return Some("calc.history_records");
    }
    if replay.content.drawings != expected.content.drawings {
        return Some("calc.history_drawings");
    }
    let layout = |b: &Book| {
        let mut v = b.layout_fields();
        if let Some(fields) = v.as_object_mut() {
            fields.remove("collaboration_structure");
        }
        v
    };
    (replay.snapshot != expected.snapshot || layout(replay) != layout(expected))
        .then_some("calc.history_layout")
}

impl History {
    pub fn move_sheet(
        &mut self,
        snap: &mut CalcSnapshot,
        native: &mut Native,
        from: usize,
        to: usize,
        stamp: Option<Value>,
    ) {
        let layout = native.layout.as_object_mut().unwrap();
        let old = layout.remove("collaboration_structure");
        self.append(Entry {
            scope: Scope::Move(to, from),
            delta: encode(&MoveStamp::inverse(old, &stamp)),
        });
        if let Some(stamp) = stamp {
            layout.insert("collaboration_structure".into(), stamp);
        }
        move_item(
            layout.get_mut("sheets").unwrap().as_array_mut().unwrap(),
            from,
            to,
        );
        native.records.move_sheet(from, to);
        snap.cells.move_sheet(from, to);
        snap.styles.move_sheet(from, to);
        move_item(&mut snap.sheets, from, to);
        snap.merged_cells = snap
            .merged_cells
            .drain()
            .map(|(i, v)| (moved_index(i, from, to), v))
            .collect();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn capture(&mut self, snap: &CalcSnapshot, keys: impl IntoIterator<Item = CellKey>) {
        let mut delta = Delta {
            cells: vec![],
            styles: vec![],
        };
        for k in keys {
            delta.cells.push((k, snap.cells.get(&k).cloned()));
            delta.styles.push((k, snap.styles.get(&k).cloned()));
        }
        self.append(Entry {
            scope: Scope::Cells,
            delta: encode(&delta),
        });
    }
    pub fn capture_merges(&mut self, snap: &CalcSnapshot, sheet: usize) {
        self.append(Entry {
            scope: Scope::Merges(sheet),
            delta: encode(&snap.merged_cells.get(&sheet)),
        });
    }
    // Sort is a permutation. Apply it to native records as well as the grid so
    // text that looks like a number, comments and unexposed formats travel together.
    pub fn permute(
        &mut self,
        snap: &mut CalcSnapshot,
        content: &mut Rc<Native>,
        sheet: usize,
        positions: HashMap<u32, u32>,
        stamp: Option<Value>,
    ) {
        let inverse: HashMap<_, _> = positions.iter().map(|(&a, &b)| (b, a)).collect();
        self.append(Entry {
            scope: Scope::Rows(sheet),
            delta: encode(&(inverse, content.get("collaboration_structure"))),
        });
        let remap = |(r, c)| Some((positions.get(&r).copied().unwrap_or(r), c));
        snap.cells.remap(sheet, remap);
        snap.styles.remap(sheet, remap);
        let native = Rc::make_mut(content);
        native.records.remap(sheet, remap);
        let raw = &mut native.layout;
        if let Some(stamp) = stamp {
            raw["collaboration_structure"] = stamp;
        } else if let Some(obj) = raw.as_object_mut() {
            obj.remove("collaboration_structure");
        }
    }
    pub fn structure(
        &mut self,
        snap: &mut CalcSnapshot,
        raw: &mut Rc<Native>,
        change: StructuralChange,
    ) -> bool {
        self.apply_structure(snap, raw, vec![change])
    }

    fn apply_structure(
        &mut self,
        snap: &mut CalcSnapshot,
        raw: &mut Rc<Native>,
        changes: Vec<StructuralChange>,
    ) -> bool {
        let native = Rc::make_mut(raw);
        let mut inverses: Vec<_> = changes
            .into_iter()
            .map(|change| change.apply(snap, native))
            .collect();
        inverses.reverse();
        // Only single sheet operations may detach media. A compound entry
        // consists solely of axis fragments and has one history budget.
        let media = inverses[0].detached.as_ref().map(|(id, drawings)| Media {
            id: *id,
            bytes: encoded_size(&drawings.geometry),
            drawings: drawings.clone(),
        });
        let entry = Entry {
            scope: Scope::Structure(media),
            delta: encode(&inverses),
        };
        if entry.fixed_bytes() > syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES
            || !self.try_append(entry)
        {
            for inverse in inverses {
                inverse.apply(snap, native);
            }
            return false;
        }
        true
    }
    pub fn transfer(
        &mut self,
        target: &mut Self,
        snap: &mut CalcSnapshot,
        content: &mut Rc<Native>,
    ) -> bool {
        let Some(entry) = self.entries.pop_back() else {
            return false;
        };
        self.release(&entry);
        if let Scope::Structure(media) = &entry.scope {
            let mut changes: Vec<StructuralChange> = serde_json::from_slice(&entry.delta).unwrap();
            changes[0].detached = media.as_ref().map(|m| (m.id, m.drawings.clone()));
            if !target.apply_structure(snap, content, changes) {
                self.append(entry);
                return false;
            }
            return true;
        }
        if let Scope::Move(from, to) = entry.scope {
            let stamp = serde_json::from_slice::<MoveStamp>(&entry.delta)
                .unwrap()
                .restore(&content["collaboration_structure"]);
            target.move_sheet(snap, Rc::make_mut(content), from, to, stamp);
            return true;
        }
        if let Scope::Rows(sheet) = entry.scope {
            let (positions, stamp) = serde_json::from_slice(&entry.delta).unwrap();
            target.permute(snap, content, sheet, positions, stamp);
            return true;
        }
        if let Scope::Merges(sheet) = entry.scope {
            target.capture_merges(snap, sheet);
            let ranges: Option<Vec<MergedRange>> = serde_json::from_slice(&entry.delta).unwrap();
            if let Some(ranges) = ranges {
                snap.merged_cells.insert(sheet, ranges);
            } else {
                snap.merged_cells.remove(&sheet);
            }
            return true;
        }
        let delta: Delta = serde_json::from_slice(&entry.delta).unwrap();
        target.capture(snap, delta.cells.iter().map(|(key, _)| *key));
        restore(&mut snap.cells, delta.cells);
        restore(&mut snap.styles, delta.styles);
        true
    }
    pub fn cell_suffix(&self) -> usize {
        self.entries
            .iter()
            .rev()
            .take_while(|e| matches!(e.scope, Scope::Cells))
            .count()
    }
    pub fn ends_in_structure(&self) -> bool {
        self.entries.back().is_some_and(|e| {
            matches!(
                e.scope,
                Scope::Structure(_) | Scope::Rows(_) | Scope::Move(..)
            )
        })
    }
    pub fn extend(&mut self, other: Self) {
        self.notice = other.notice.or(self.notice);
        for e in other.entries {
            self.append(e);
        }
    }
    // Reconstruct the older endpoint once per axis command. Replay its forward
    // edit to capture a fresh inverse, including deleted payloads and formulas.
    fn project_axis(
        &self,
        cursor: &mut Book,
        remaining: &mut usize,
        index: usize,
        steps: &[snapshot_merge::Step],
        slots: &mut HashMap<u32, u32>,
        reason: &mut &'static str,
    ) -> Option<(Vec<snapshot_merge::Step>, Option<Entry>)> {
        #[cfg(test)]
        AXIS_REPLAYS.with(|count| count.set(count.get() + 1));
        while *remaining > index + 1 {
            *remaining -= 1;
            let mut one = Self::default();
            one.append(self.entries[*remaining].clone());
            one.transfer(
                &mut Self::default(),
                &mut cursor.snapshot,
                &mut cursor.content,
            )
            .then_some(())?;
        }
        *remaining = index;
        let changes: Vec<StructuralChange> =
            serde_json::from_slice(&self.entries[index].delta).ok()?;
        let (si, _) = changes.first()?.axis?;
        let step = steps.first()?;
        let target = step.map_sheet(&cursor.snapshot, si)?;
        let mut expected = cursor.clone();
        expected.undo.clear();
        if !slots.is_empty() {
            expected.permute_rows(step.index(&expected.snapshot)?, slots.clone());
        }
        let mut earlier = steps.to_vec();
        let mut inverses = Vec::new();
        for change in &changes {
            let (sheet, edit) = change.axis?;
            if sheet != si {
                return None;
            }
            let edits = if !slots.is_empty() && step.index(&expected.snapshot)? == si {
                let axes: Vec<_> = earlier
                    .iter()
                    .filter_map(|p| p.axis_for(&cursor.snapshot, si))
                    .collect();
                transport_slots(edit, slots, &axes)?
            } else {
                vec![edit]
            };
            for physical in edits {
                let mut prior = Vec::new();
                let mut fragments = vec![physical];
                for peer in earlier {
                    // A split peer consists only of deletions. These may
                    // eliminate a fragment but cannot split it a second time.
                    match fragments.as_slice() {
                        [] => prior.push(peer),
                        [current] => {
                            let (parts, projected) =
                                peer.across_inverse(&cursor.snapshot, si, *current)?;
                            prior.extend(parts);
                            fragments = projected;
                        }
                        _ => return None,
                    }
                }
                earlier = prior;
                inverses.extend(fragments);
            }
        }
        project_endpoint(steps, &mut expected)?;
        for change in changes {
            change.apply(&mut cursor.snapshot, Rc::make_mut(&mut cursor.content));
        }
        let mut replay = cursor.clone();
        replay.undo.clear();
        if !slots.is_empty() {
            replay.permute_rows(step.index(&replay.snapshot)?, slots.clone());
        }
        project_endpoint(&earlier, &mut replay)?;
        replay.undo.clear();
        // A transformed historical state is not an ancestor of the live trail.
        Rc::make_mut(&mut replay.content).layout["collaboration_structure"] =
            serde_json::json!(uuid::Uuid::new_v4());
        let mut rebuilt = Vec::new();
        for axis in inverses.into_iter().rev() {
            let (_, change) = replay
                .prepare_structure(target, SheetEdit::Axis(axis.inverse()))
                .ok()?;
            rebuilt.push(change.apply(&mut replay.snapshot, Rc::make_mut(&mut replay.content)));
        }
        rebuilt.reverse();
        if let Some(difference) = replay_difference(&replay, &expected) {
            *reason = difference;
            return None;
        }
        Some((
            earlier,
            (!rebuilt.is_empty()).then(|| Entry {
                scope: Scope::Structure(None),
                delta: encode(&rebuilt),
            }),
        ))
    }

    // Pending structural steps are rebuilt by cross(). At the common
    // baseline, earlier row permutations can also be transported by mapping
    // both ends of every edge, leaving the peer's inserted rows fixed.
    pub fn project_suffix(
        &self,
        step: &snapshot_merge::Step,
        book: &Book,
        include_structure: bool,
    ) -> Option<Self> {
        let mut notice = self.notice;
        let mut kept = Vec::new();
        let mut snapshot = std::borrow::Cow::Borrowed(&book.snapshot);
        // A split deletion stays in descending coordinate order throughout
        // this traversal. Every older entry sees all its fragments together.
        let mut steps = std::borrow::Cow::Borrowed(std::slice::from_ref(step));
        // A deleted row follows its record backwards through saved sorts.
        // Slots refer to the original coordinates before applying the peer edit.
        let mut slots: HashMap<u32, u32> = HashMap::new();
        let mut merge_state = HashMap::new();
        let mut cursor = None;
        let mut remaining = self.entries.len();
        for (index, entry) in self.entries.iter().enumerate().rev() {
            let step = &steps[0];
            match entry.scope {
                Scope::Cells => {}
                Scope::Rows(si)
                    if include_structure && step.deleted_sheet(&snapshot) == Some(si) =>
                {
                    continue;
                }
                Scope::Structure(None) if include_structure => {
                    let original = cursor.get_or_insert_with(|| Book {
                        snapshot: book.snapshot.clone(),
                        content: book.content.clone(),
                        ..Book::default()
                    });
                    let mut reason = "calc.history_structure";
                    let Some((earlier, inverse)) = self.project_axis(
                        original,
                        &mut remaining,
                        index,
                        &steps,
                        &mut slots,
                        &mut reason,
                    ) else {
                        notice = Some(reason);
                        break;
                    };
                    if let Some(inverse) = inverse {
                        kept.push(inverse);
                    }
                    steps = std::borrow::Cow::Owned(earlier);
                    snapshot = std::borrow::Cow::Owned(original.snapshot.clone());
                    merge_state.clear();
                    continue;
                }
                Scope::Merges(si) if include_structure => {
                    let Some(dest) = step.map_sheet(&snapshot, si) else {
                        continue;
                    };
                    let id = snapshot.cells.ids()[si];
                    let project = |mut ranges: Vec<MergedRange>| {
                        for edit in steps.iter().filter_map(|p| p.axis_for(&snapshot, si)) {
                            ranges = ranges
                                .into_iter()
                                .filter_map(|r| {
                                    edit.merged(&r.into()).as_ref().map(MergedRange::from)
                                })
                                .collect();
                        }
                        ranges
                    };
                    let previous: Option<Vec<MergedRange>> =
                        serde_json::from_slice(&entry.delta).ok()?;
                    let previous = project(previous.unwrap_or_default());
                    let current = merge_state.entry(id).or_insert_with(|| {
                        let source = cursor.as_ref().unwrap_or(book);
                        let original = source
                            .snapshot
                            .cells
                            .ids()
                            .iter()
                            .position(|v| *v == id)
                            .unwrap();
                        project(
                            source
                                .snapshot
                                .merged_cells
                                .get(&original)
                                .cloned()
                                .unwrap_or_default(),
                        )
                    });
                    if *current != previous {
                        kept.push(Entry {
                            scope: Scope::Merges(dest),
                            delta: encode(&(!previous.is_empty()).then_some(&previous)),
                        });
                        *current = previous;
                    }
                    continue;
                }
                Scope::Rows(_) if include_structure => {}
                Scope::Move(from, to) if include_structure => {
                    let projected = steps.to_mut()[0].project_move(&snapshot, from, to);
                    // Even when the move becomes redundant, earlier deltas
                    // are expressed in the original pre-move sheet order.
                    let s = snapshot.to_mut();
                    s.cells.move_sheet(from, to);
                    move_item(&mut s.sheets, from, to);
                    if let Some((a, b)) = projected
                        && a != b
                    {
                        kept.push(Entry {
                            scope: Scope::Move(a, b),
                            delta: encode(&MoveStamp::Replace(Some(serde_json::json!(
                                uuid::Uuid::new_v4()
                            )))),
                        });
                    }
                    continue;
                }
                _ => {
                    if include_structure {
                        notice = Some("calc.history_structure");
                    }
                    break;
                }
            }
            if let Scope::Rows(si) = entry.scope {
                let (rows, _): (HashMap<u32, u32>, serde::de::IgnoredAny) =
                    serde_json::from_slice(&entry.delta).ok()?;
                let sheet = step.map_sheet(&snapshot, si)?;
                let axes: Vec<_> = steps
                    .iter()
                    .filter_map(|p| p.axis_for(&snapshot, si))
                    .collect();
                let projected = if !axes.is_empty() {
                    project_sort(rows, &axes, &mut slots)?
                } else {
                    let mut projected = HashMap::with_capacity(rows.len());
                    for (from, to) in rows {
                        projected.insert(
                            step.map(&snapshot, (si, from, 0), None)?.1,
                            step.map(&snapshot, (si, to, 0), None)?.1,
                        );
                    }
                    projected
                };
                if projected.is_empty() {
                    continue;
                }
                // The pre-peer version is no longer a valid ancestor.
                kept.push(Entry {
                    scope: Scope::Rows(sheet),
                    delta: encode(&(projected, uuid::Uuid::new_v4())),
                });
                continue;
            }
            let mut delta: Delta = serde_json::from_slice(&entry.delta).ok()?;
            {
                let relocate = |key: &mut CellKey| {
                    if !slots.is_empty()
                        && steps.iter().any(|p| p.axis_for(&snapshot, key.0).is_some())
                        && let Some(slot) = slots.get(&key.1)
                    {
                        key.1 = *slot;
                    }
                    // Only split deletions need intermediate coordinates.
                    if steps.len() == 1 {
                        !step.removes(&snapshot, *key)
                    } else {
                        steps
                            .iter()
                            .try_fold(*key, |k, p| p.map(&snapshot, k, None))
                            .is_some()
                    }
                };
                delta.cells.retain_mut(|(key, _)| relocate(key));
                delta.styles.retain_mut(|(key, _)| relocate(key));
                if delta.cells.is_empty() && delta.styles.is_empty() {
                    continue;
                }
            }
            for (key, value) in &mut delta.cells {
                // A leading '=' can be literal native text. Only rewrite
                // an actual formula or a changed editor input.
                let mut formula = value.as_mut().filter(|text| {
                    let id = snapshot.cells.ids()[key.0];
                    let si = book
                        .snapshot
                        .cells
                        .ids()
                        .iter()
                        .position(|v| *v == id)
                        .unwrap();
                    !book
                        .content
                        .records
                        .get(&(si, key.1, key.2))
                        .is_some_and(|cell| {
                            !cell["formula"].is_string() && cell_input_text(cell) == **text
                        })
                });
                for p in steps.iter() {
                    *key = p.map(&snapshot, *key, formula.as_deref_mut())?;
                }
            }
            for (key, _) in &mut delta.styles {
                for p in steps.iter() {
                    *key = p.map(&snapshot, *key, None)?;
                }
            }
            kept.push(Entry {
                scope: Scope::Cells,
                delta: encode(&delta),
            });
        }
        let mut out = Self {
            notice,
            ..Self::default()
        };
        for entry in kept.into_iter().rev() {
            out.append(entry);
        }
        Some(out)
    }
    fn append(&mut self, entry: Entry) {
        self.try_append(entry);
    }
    fn release(&mut self, entry: &Entry) {
        self.bytes -= entry.fixed_bytes();
        for value in entry.payloads() {
            let key = Rc::as_ptr(value);
            let (refs, bytes) = self.payloads.get_mut(&key).expect("retained payload");
            *refs -= 1;
            if *refs == 0 {
                self.bytes -= *bytes;
                self.payloads.remove(&key);
            }
        }
    }
    fn try_append(&mut self, entry: Entry) -> bool {
        let mut standalone = entry.fixed_bytes();
        self.bytes += standalone;
        for value in entry.payloads() {
            let (refs, bytes) = self
                .payloads
                .entry(Rc::as_ptr(value))
                .or_insert_with(|| (0, encoded_size(value)));
            if *refs == 0 {
                self.bytes += *bytes;
            }
            *refs += 1;
            standalone += *bytes;
        }
        if standalone > syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES
            && matches!(entry.scope, Scope::Structure(Some(_)))
        {
            self.release(&entry);
            return false;
        }
        self.entries.push_back(entry);
        while self.entries.len() > HISTORY_LIMIT
            || self.bytes > syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES
        {
            let e = self.entries.pop_front().unwrap();
            self.release(&e);
        }
        true
    }
    pub fn rebase(self, merge: &snapshot_merge::Merge, sheets: &[String]) -> Self {
        // Both stacks replay from the back. Each older command uses the
        // coordinates (and formula references) produced by the previous one.
        let mut peers: HashMap<_, _> = merge
            .remote_changes
            .iter()
            .map(|(&key, v)| {
                (
                    key,
                    match v {
                        None => PeerCell::Deleted,
                        Some(cell) => cell["formula"]
                            .as_str()
                            .map_or(PeerCell::Value, |s| PeerCell::Formula(s.to_owned())),
                    },
                )
            })
            .collect();
        let mut names = sheets.to_vec();
        let mut notice = self.notice;
        let mut kept = Vec::new();
        for mut entry in self.entries.into_iter().rev() {
            match entry.scope {
                Scope::Move(from, to) => {
                    move_item(&mut names, from, to);
                    peers = peers
                        .into_iter()
                        .map(|((i, r, c), v)| ((moved_index(i, from, to), r, c), v))
                        .collect();
                }
                Scope::Rows(sheet) => {
                    let (rows, _): (HashMap<u32, u32>, Option<Value>) =
                        serde_json::from_slice(&entry.delta).unwrap();
                    peers = peers
                        .into_iter()
                        .map(|((i, r, c), v)| {
                            let row = if i == sheet {
                                rows.get(&r).copied().unwrap_or(r)
                            } else {
                                r
                            };
                            ((i, row, c), v)
                        })
                        .collect();
                }
                Scope::Structure(_) => {
                    let mut changes: Vec<StructuralChange> =
                        serde_json::from_slice(&entry.delta).unwrap();
                    if !changes
                        .iter_mut()
                        .all(|change| change.rebase(&mut peers, &mut names))
                    {
                        notice = Some("calc.history_peer");
                        break;
                    }
                    entry.delta = encode(&changes);
                }
                Scope::Merges(_) => {}
                Scope::Cells => {
                    let mut delta: Delta = serde_json::from_slice(&entry.delta).unwrap();
                    delta.cells.retain(|(k, _)| !peers.contains_key(k));
                    delta.styles.retain(|(k, _)| !peers.contains_key(k));
                    if delta.cells.is_empty() {
                        continue;
                    }
                    entry.delta = encode(&delta);
                }
            }
            kept.push(entry);
        }
        let mut result = Self {
            notice,
            ..Self::default()
        };
        for entry in kept.into_iter().rev() {
            result.append(entry);
        }
        result
    }
}
