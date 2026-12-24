//! Replay independent structural changes before comparing native cells by coordinate.
use super::{AxisEdit, Book, CalcSnapshot, Native, SheetEdit};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use uuid::Uuid;
type CellKey = (usize, u32, u32);

fn without(value: &Value, field: &str) -> Option<Value> {
    Some(Value::Object(
        value
            .as_object()?
            .iter()
            .filter(|(key, _)| key.as_str() != field)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    ))
}

fn metadata(document: &Native) -> Option<Value> {
    let mut metadata = document.metadata();
    let mut sheets = vec![];
    let mut ids = BTreeSet::new();
    for sheet in document["sheets"].as_array()? {
        if !ids.insert(sheet["id"].as_str()?) {
            return None;
        }
        let mut fields = without(sheet, "cells")?;
        document.expand(sheets.len(), &mut fields);
        sheets.push(fields);
    }
    metadata["sheets"] = Value::Array(sheets);
    Some(metadata)
}

/// Equality ignores only derived formula caches and the optional leading '='.
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return a.is_none() && b.is_none();
    };
    let (Some(left), Some(right)) = (a["formula"].as_str(), b["formula"].as_str()) else {
        return a == b;
    };
    if left.trim_start_matches('=') != right.trim_start_matches('=') {
        return false;
    }
    let fields = |v: &Value| {
        v.as_object()
            .unwrap()
            .keys()
            .filter(|k| !matches!(k.as_str(), "value" | "formula"))
            .count()
    };
    fields(a) == fields(b)
        && a.as_object()
            .unwrap()
            .iter()
            .all(|(k, v)| matches!(k.as_str(), "value" | "formula") || b.get(k) == Some(v))
}

pub(super) struct Merge {
    pub pending: bool,
    pub remote_changes: BTreeMap<CellKey, Option<Rc<Value>>>,
}
impl Merge {
    pub fn patch_backing(&self, doc: &mut Native) {
        for (&key, value) in &self.remote_changes {
            if let Some(v) = value {
                doc.records.insert(key, v.clone());
            } else {
                doc.records.remove(&key);
            }
        }
    }
}

pub(super) fn merge(base: &Native, book: &Book, remote: &Native) -> Result<Merge, Option<CellKey>> {
    let layout = metadata(base).ok_or(None)?;
    if base.drawings != remote.drawings || layout != metadata(remote).ok_or(None)? {
        return Err(None);
    }
    let mut local = book.layout_fields();
    for sheet in local["sheets"].as_array_mut().ok_or(None)? {
        sheet.as_object_mut().ok_or(None)?.remove("cells");
    }
    let different_layout = layout != local || book.content.drawings != base.drawings;
    let mut plan = Merge {
        pending: different_layout,
        remote_changes: BTreeMap::new(),
    };
    let mut compare = |key: CellKey, ours: Option<&Value>| {
        let before = base.records.get(&key).map(Rc::as_ref);
        let theirs = remote.records.get(&key);
        let peer = theirs.map(Rc::as_ref);
        if !same(peer, before) {
            if different_layout || (!same(ours, before) && !same(ours, peer)) {
                return Err((!different_layout).then_some(key));
            }
            plan.remote_changes.insert(key, theirs.cloned());
        } else if !same(ours, before) {
            plan.pending = true;
        }
        Ok(())
    };
    // Live cells are visited once. Visit missing coordinates only for local
    // deletions and peer additions. All three lookups share the native index.
    book.visit_cells(|key, cell| compare(key, Some(&cell)))?;
    for key in base.records.keys().chain(
        remote
            .records
            .keys()
            .filter(|k| !base.records.contains_key(k)),
    ) {
        if !book.snapshot.cells.contains_key(&key) && !book.snapshot.styles.contains_key(&key) {
            compare(key, None)?;
        }
    }
    if plan.pending
        && !plan.remote_changes.is_empty()
        && !std::ptr::eq(base, book.content.as_ref())
        && metadata(&book.content).ok_or(None)? != layout
    {
        return Err(None);
    }
    Ok(plan)
}

// Only replay a contiguous suffix of the common structure. Unsupported
// commands (rename, metadata changes) remain opaque barriers.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) enum Op {
    // In-memory transform result only. Never a persisted operation.
    #[serde(skip)]
    Identity,
    Axis(AxisEdit),
    Move(usize),
    Delete,
    Rows(BTreeMap<u32, u32>),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Step {
    id: Uuid,
    parent: Option<Uuid>,
    sheet: Uuid,
    op: Op,
}
const STAMP: &str = "collaboration_structure";
const WINDOW: usize = super::edit_history::HISTORY_LIMIT;
const MAX_CROSSINGS: usize = 256;
fn version(doc: &Native) -> Option<Uuid> {
    let v = doc.get(STAMP)?;
    v.as_array()
        .and_then(|a| a.last())
        .map_or(v, |step| &step["id"])
        .as_str()?
        .parse()
        .ok()
}
fn append_stamp(doc: &Native, step: &Step) -> Value {
    let chain = doc[STAMP].as_array().map_or(&[][..], Vec::as_slice);
    let mut remaining = TRAIL_ROWS
        - match &step.op {
            Op::Rows(rows) => rows.len(),
            _ => 0,
        };
    let mut start = chain.len();
    for item in chain.iter().rev().take(WINDOW - 1) {
        let Some(next) = remaining.checked_sub(row_count(item)) else {
            break;
        };
        remaining = next;
        start -= 1;
    }
    let mut kept = chain[start..].to_vec();
    kept.push(serde_json::json!(step));
    Value::Array(kept)
}

// Share the permutation budget across the trail. One large sort can use
// the same space as many small ones without increasing the replay bound.
const TRAIL_ROWS: usize = 65_536;

fn row_count(step: &Value) -> usize {
    step["op"]["Rows"].as_object().map_or(0, |m| m.len())
}
pub(super) fn stamp(book: &Book, si: usize, op: Op) -> Value {
    append_stamp(
        &book.content,
        &Step {
            id: Uuid::new_v4(),
            parent: version(&book.content),
            sheet: book.snapshot.cells.ids()[si],
            op,
        },
    )
}
pub(super) fn sort_stamp(book: &Book, si: usize, positions: &super::HashMap<u32, u32>) -> Value {
    if positions.len() > TRAIL_ROWS {
        return serde_json::json!(Uuid::new_v4());
    }
    stamp(
        book,
        si,
        Op::Rows(positions.iter().map(|(&a, &b)| (a, b)).collect()),
    )
}
// Destination among stationary tabs after excluding the other moving tab.
fn tab_gap(from: usize, to: usize, other: usize) -> usize {
    debug_assert_ne!(from, other);
    to - usize::from(other - usize::from(from < other) < to)
}

impl Step {
    pub fn axis_for(&self, s: &CalcSnapshot, si: usize) -> Option<AxisEdit> {
        match self.op {
            Op::Axis(edit) if s.cells.ids()[si] == self.sheet => Some(edit),
            _ => None,
        }
    }
    pub fn map_sheet(&self, s: &CalcSnapshot, si: usize) -> Option<usize> {
        match self.op {
            Op::Move(_) | Op::Delete => self.map(s, (si, 0, 0), None).map(|key| key.0),
            _ => Some(si),
        }
    }
    pub fn deleted_sheet(&self, s: &CalcSnapshot) -> Option<usize> {
        if matches!(self.op, Op::Delete) {
            self.index(s)
        } else {
            None
        }
    }
    fn destructive(&self) -> bool {
        matches!(self.op, Op::Delete) || matches!(self.op,Op::Axis(edit) if edit.is_delete())
    }
    pub fn removes(&self, s: &CalcSnapshot, (si, row, col): CellKey) -> bool {
        if !self.destructive() || s.cells.ids().get(si) != Some(&self.sheet) {
            return false;
        }
        match self.op {
            Op::Delete => true,
            Op::Axis(edit) => edit
                .cell(syntra_doc_engine::CellRef::new(row, col))
                .is_none(),
            _ => false,
        }
    }
    /// Transport an already saved undo/redo across the peer tab edit.
    /// Preserve the peer's move when both edits target the same sheet.
    pub fn project_move(
        &mut self,
        s: &CalcSnapshot,
        from: usize,
        to: usize,
    ) -> Option<(usize, usize)> {
        match self.op {
            Op::Move(dest) => {
                let peer = self.index(s)?;
                if from == peer {
                    return None;
                }
                let start = super::edit_history::moved_index(from, peer, dest);
                let local_gap = tab_gap(from, to, peer);
                let peer_gap = tab_gap(peer, dest, from);
                let before = local_gap < peer_gap || (local_gap == peer_gap && start < dest);
                self.op = Op::Move(peer_gap + usize::from(before));
                Some((start, local_gap + usize::from(!before)))
            }
            Op::Delete => {
                let peer = self.index(s)?;
                if from == peer {
                    return None;
                }
                Some((from - usize::from(peer < from), tab_gap(from, to, peer)))
            }
            _ => Some((from, to)),
        }
    }
    fn read(base: &Native, next: &Native) -> Option<Vec<Self>> {
        if base[STAMP] == next[STAMP] {
            return Some(vec![]);
        }
        let chain = next[STAMP].as_array()?;
        if chain.is_empty()
            || chain.len() > WINDOW
            || chain.iter().map(row_count).sum::<usize>() > TRAIL_ROWS
        {
            return None;
        }
        let mut parent = version(base);
        if base.get(STAMP).is_some() && parent.is_none() {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut steps = Vec::new();
        for v in chain {
            let step: Self = serde_json::from_value(v.clone()).ok()?;
            if !seen.insert(step.id) || Some(step.id) == step.parent {
                return None;
            }
            if steps.is_empty() && step.parent != parent {
                continue;
            }
            if step.parent != parent {
                return None;
            }
            if let Op::Axis(edit) = step.op
                && !edit.valid()
            {
                return None;
            }
            if let Op::Rows(rows) = &step.op
                && (rows.is_empty()
                    || rows
                        .iter()
                        .any(|(&a, &b)| a >= super::NUM_ROWS || a == b || !rows.contains_key(&b))
                    || rows.values().collect::<BTreeSet<_>>().len() != rows.len())
            {
                return None;
            }
            parent = Some(step.id);
            steps.push(step);
        }
        (!steps.is_empty()).then_some(steps)
    }
    fn after(&self, other: &Self) -> Option<Self> {
        let mut result = self.clone();
        if self.id == other.id {
            if self.sheet != other.sheet
                || serde_json::to_value(&self.op).ok()? != serde_json::to_value(&other.op).ok()?
            {
                return None;
            }
            result.op = Op::Identity;
            return Some(result);
        }
        if self.sheet == other.sheet {
            match (&self.op, &other.op) {
                (Op::Identity, _) | (_, Op::Identity) => {}
                (Op::Delete, Op::Delete) => result.op = Op::Identity,
                (Op::Move(a), Op::Move(b)) if a == b => result.op = Op::Identity,
                (Op::Delete, _) | (_, Op::Delete) => return None,
                (Op::Axis(a), Op::Axis(b)) => {
                    use syntra_doc_engine::calc::AxisTransform;
                    result.op = match a.after(*b, self.id < other.id) {
                        AxisTransform::Apply(edit) => Op::Axis(edit),
                        AxisTransform::AlreadyDeleted => Op::Identity,
                        AxisTransform::Conflict => return None,
                    }
                }
                (Op::Rows(rows), Op::Axis(edit)) => {
                    let map = |row| edit.row(row);
                    result.op = Op::Rows(
                        rows.iter()
                            .map(|(&a, &b)| Some((map(a)?, map(b)?)))
                            .collect::<Option<_>>()?,
                    );
                }
                (Op::Rows(a), Op::Rows(b)) => {
                    // Two permutations can share complete cycles. A divergent
                    // edge would assign two destinations to one source row.
                    if a.iter()
                        .any(|(r, dest)| b.get(r).is_some_and(|v| v != dest))
                    {
                        return None;
                    }
                    let rest: BTreeMap<_, _> = a
                        .iter()
                        .filter(|(k, _)| !b.contains_key(k))
                        .map(|(&k, &v)| (k, v))
                        .collect();
                    result.op = if rest.is_empty() {
                        Op::Identity
                    } else {
                        Op::Rows(rest)
                    };
                }
                _ => {}
            }
        }
        result.parent = Some(other.id);
        Some(result)
    }
    fn index(&self, s: &CalcSnapshot) -> Option<usize> {
        s.cells.ids().iter().position(|id| *id == self.sheet)
    }
    fn apply(&self, b: &mut Book) -> Option<()> {
        if matches!(self.op, Op::Identity) {
            return Some(());
        }
        let si = self.index(&b.snapshot)?;
        let stamp = append_stamp(&b.content, self);
        match self.op {
            Op::Axis(a) => {
                b.edit_sheet(si, SheetEdit::Axis(a)).ok()?;
            }
            Op::Delete => {
                b.edit_sheet(si, SheetEdit::Delete).ok()?;
            }
            Op::Move(to) if si != to => {
                b.edit_sheet(si, SheetEdit::MoveTo(to)).ok()?;
            }
            Op::Rows(ref rows) => {
                b.permute_rows(si, rows.iter().map(|(&a, &b)| (a, b)).collect());
            }
            _ => return None,
        }
        Rc::make_mut(&mut b.content).layout[STAMP] = stamp;
        Some(())
    }
    pub fn map(
        &self,
        s: &CalcSnapshot,
        key: CellKey,
        text: Option<&mut String>,
    ) -> Option<CellKey> {
        if matches!(self.op, Op::Identity) {
            return Some(key);
        }
        let i = self.index(s)?;
        let (j, r, c) = key;
        match self.op {
            Op::Identity => unreachable!(),
            Op::Rows(ref rows) => Some((
                j,
                if i == j {
                    rows.get(&r).copied().unwrap_or(r)
                } else {
                    r
                },
                c,
            )),
            Op::Delete => {
                if i == j {
                    return None;
                }
                if let Some(t) = text
                    && t.starts_with('=')
                {
                    *t = syntra_doc_engine::calc::rename_sheet_references(t, &s.sheets[i], "");
                }
                Some((j - usize::from(i < j), r, c))
            }
            Op::Move(to) => {
                let dst = super::edit_history::moved_index(j, i, to);
                Some((dst, r, c))
            }
            Op::Axis(a) => {
                if let Some(t) = text
                    && t.starts_with('=')
                {
                    *t = a.rewrite_formula(t, &s.sheets[j], &s.sheets[i]);
                }
                if i != j {
                    return Some(key);
                }
                let point = a.cell(syntra_doc_engine::CellRef::new(r, c))?;
                Some((j, point.row, point.col))
            }
        }
    }
}

fn materialize(doc: &Native) -> Book {
    let (sheets, cells, styles, merged_cells) = super::hydrate_workbook(doc);
    Book {
        snapshot: CalcSnapshot {
            sheets,
            cells,
            styles,
            merged_cells,
        },
        content: Rc::new(doc.clone()),
        ..Book::default()
    }
}

// Commute a peer operation across each local prefix. Rebuild the inverse
// from the corresponding pre-edit state so undo never reverses a peer edit.
// Walk the local inverses once, then use their redo commands as a forward
// cursor. Only the current prefix is materialized, even on long trails.
fn cross(book: &Book, local: &mut [Step], mut through: Step) -> Option<(Book, Step)> {
    let mut cursor = book.clone();
    cursor.redo.clear();
    let mut runs = Vec::with_capacity(local.len());
    for step in local.iter().rev() {
        let cells = cursor.undo.cell_suffix();
        for _ in 0..cells {
            cursor.travel(false);
        }
        if !cursor.undo.ends_in_structure() {
            return None;
        }
        cursor.travel(false);
        if version(&cursor.content) != step.parent {
            return None;
        }
        runs.push(cells);
    }
    let mut prior = cursor.clone();
    prior.undo.clear();
    prior.redo.clear();
    through.apply(&mut prior)?;
    prior.undo = cursor.undo.project_suffix(&through, &cursor, true)?;
    for (last, cells) in local.iter_mut().zip(runs.into_iter().rev()) {
        let mut right = through.after(last)?;
        let mut left = last.after(&through)?;
        // Locate destinations among stationary tabs. Discount a removed or
        // concurrently moved peer exactly once when it precedes the gap.
        let gap = |moving: &Step, to: usize, peer: &Step| {
            let from = moving.index(&cursor.snapshot)?;
            let other = peer.index(&cursor.snapshot)?;
            if from == other {
                return None;
            }
            Some(tab_gap(from, to, other))
        };
        match (&mut left.op, &mut right.op) {
            (Op::Move(x), Op::Move(y)) => {
                let l = (gap(last, *x, &through)?, left.id);
                let r = (gap(&through, *y, last)?, right.id);
                *x = l.0 + usize::from(r < l);
                *y = r.0 + usize::from(l < r);
            }
            (Op::Move(x), Op::Delete) => *x = gap(last, *x, &through)?,
            (Op::Delete, Op::Move(y)) => *y = gap(&through, *y, last)?,
            _ => {}
        }
        cursor.travel(true);
        for _ in 0..cells {
            cursor.travel(true);
        }
        if version(&cursor.content) != Some(last.id) || cursor.undo.cell_suffix() != cells {
            return None;
        }
        if let Op::Move(to) = left.op
            && left.index(&prior.snapshot)? == to
        {
            left.op = Op::Identity;
        }
        if let Op::Move(to) = right.op
            && right.index(&cursor.snapshot)? == to
        {
            right.op = Op::Identity;
        }
        *last = left;
        last.parent = version(&prior.content);
        last.apply(&mut prior)?;
        let mut out = cursor.clone();
        out.undo.clear();
        out.redo.clear();
        right.parent = version(&cursor.content);
        right.apply(&mut out)?;
        Rc::make_mut(&mut out.content).layout[STAMP] = prior.content[STAMP].clone();
        out.undo = prior.undo;
        out.undo
            .extend(cursor.undo.project_suffix(&right, &cursor, false)?);
        prior = out;
        through = right;
    }
    prior.redo = book.redo.project_suffix(&through, book, true)?;
    Some((prior, through))
}

// Compare in the coordinates of this prefix, before either the erased
// cell or a changed reference to it disappears from the three-way diff.
fn guard_deletion(step: &Step, expected: &Book, actual: &Book) -> Option<()> {
    if !step.destructive() {
        return Some(());
    }
    let snap = &actual.snapshot;
    let name = &snap.sheets[step.index(snap)?];
    let depends = |owner: usize, cell: &Value| {
        cell["formula"]
            .as_str()
            .is_some_and(|formula| match step.op {
                Op::Delete => syntra_doc_engine::calc::formula_sheet_targets(formula)
                    .contains(&name.to_lowercase()),
                Op::Axis(edit) => edit.invalidates_reference(formula, &snap.sheets[owner], name),
                _ => false,
            })
    };
    let records = &expected.content.records;
    actual
        .visit_cells(|key, cell| {
            let before = records.get(&key).map(Rc::as_ref);
            if !same(before, Some(&cell))
                && (step.removes(snap, key)
                    || depends(key.0, &cell)
                    || before.is_some_and(|v| depends(key.0, v)))
            {
                return Err(());
            }
            Ok(())
        })
        .ok()?;
    for (key, cell) in records.iter() {
        if !actual.snapshot.cells.contains_key(&key)
            && !actual.snapshot.styles.contains_key(&key)
            && (step.removes(snap, key) || depends(key.0, cell))
        {
            return None;
        }
    }
    Some(())
}

fn same_layout(left: &Book, right: &Book) -> bool {
    left.content.drawings == right.content.drawings && left.layout_fields() == right.layout_fields()
}
pub(super) fn project(book: &Book, remote: &Native) -> Option<(Book, Merge)> {
    let base = &book.baseline;
    let mut local = Step::read(base, &book.content)?;
    let peer = Step::read(base, remote)?;
    // Limit pairwise transforms independently from the retained history.
    if (local.is_empty() && peer.is_empty()) || local.len() * peer.len() > MAX_CROSSINGS {
        return None;
    }
    let mut common = materialize(base);
    let mut theirs = materialize(remote);
    let mut ours = book.clone();
    let mut check = common.clone();
    for step in &local {
        step.apply(&mut check)?;
    }
    if !same_layout(&check, book) {
        return None;
    }
    let last_delete = peer.iter().rposition(Step::destructive);
    for step in &peer {
        step.apply(&mut common)?;
    }
    if !same_layout(&common, &theirs) {
        return None;
    }
    for (index, step) in peer.into_iter().enumerate() {
        let (candidate, adjusted) = cross(&ours, &mut local, step)?;
        guard_deletion(&adjusted, &check, &ours)?;
        if last_delete.is_some_and(|last| index < last) {
            adjusted.apply(&mut check)?;
        }
        ours = candidate;
        local.retain(|s| !matches!(s.op, Op::Identity));
    }
    for step in &local {
        guard_deletion(step, &common, &theirs)?;
        step.apply(&mut common)?;
        step.apply(&mut theirs)?;
    }
    if !same_layout(&common, &ours) || !same_layout(&common, &theirs) {
        return None;
    }
    let mut plan = merge(&common.content, &ours, &theirs.content).ok()?;
    plan.pending |= !local.is_empty();
    Some((ours, plan))
}
