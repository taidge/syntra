//! Transport historical row identities through structural edits without
//! retaining workbook snapshots or recursively replaying history prefixes.
use super::*;

// Deletions run right to left, so their intervals share the same original
// coordinates. Store the prefix count to map each grid point in logarithmic time.
struct Deletions {
    axis: SheetAxis,
    spans: Vec<(u32, u32, u32)>,
}

impl Deletions {
    fn new(edits: &[AxisEdit]) -> Option<Self> {
        let (axis, _, _) = edits.first()?.interval();
        let mut spans = Vec::with_capacity(edits.len());
        let mut removed = 0;
        for edit in edits.iter().rev() {
            let (kind, start, end) = edit.interval();
            if !edit.is_delete()
                || axis != kind
                || spans.last().is_some_and(|&(_, hi, _)| hi >= start)
            {
                return None;
            }
            spans.push((start, end, removed));
            removed += end - start + 1;
        }
        Some(Self { axis, spans })
    }

    // Count surviving records before the logical insertion gap. Only
    // edges crossing the gap can change that count. Keep the original
    // position if it is still valid, including inside a deleted run.
    fn restore_gap(&self, at: u32, slots: &HashMap<u32, u32>) -> u32 {
        let mut rank = at;
        for &(start, end, _) in &self.spans {
            rank -= at.min(end + 1).saturating_sub(start);
        }
        let original = rank;
        for (&from, &to) in slots {
            if from < at && to >= at && self.index(to).is_some() {
                rank += 1;
            } else if from >= at && to < at && self.index(to).is_some() {
                rank -= 1;
            }
        }
        if rank == original {
            return at;
        }
        for &(start, end, _) in &self.spans {
            if rank < start {
                break;
            }
            rank += end - start + 1;
        }
        rank
    }

    fn index(&self, point: u32) -> Option<u32> {
        let i = self.spans.partition_point(|&(_, hi, _)| hi < point);
        match self.spans.get(i) {
            Some(&(start, _, before)) => (point < start).then(|| point - before),
            None => {
                let &(start, end, before) = self.spans.last()?;
                Some(point - before - (end - start + 1))
            }
        }
    }
}

// Only collapse grid-only edits. Anything with layout or formula dependencies
// must pass through the engine so its reference and geometry rules still run.
pub(super) fn project_endpoint(steps: &[snapshot_merge::Step], b: &mut Book) -> Option<()> {
    if steps.len() > 1 {
        let si = steps[0].index(&b.snapshot)?;
        let edits: Vec<_> = steps
            .iter()
            .filter_map(|step| step.axis_for(&b.snapshot, si))
            .collect();
        if edits.len() == steps.len()
            && let Some(deleted) = Deletions::new(&edits)
            && b.content.grid_only(si)
            && b.snapshot.merged_cells.get(&si).is_none_or(Vec::is_empty)
            && b.snapshot
                .cells
                .referencing(si, &b.snapshot.sheets[si], true)
                .next()
                .is_none()
        {
            let remap = |(r, c)| match deleted.axis {
                SheetAxis::Row => Some((deleted.index(r)?, c)),
                SheetAxis::Column => Some((r, deleted.index(c)?)),
            };
            b.snapshot.cells.remap(si, remap);
            b.snapshot.styles.remap(si, remap);
            Rc::make_mut(&mut b.content).records.remap(si, remap);
            return Some(());
        }
    }
    for peer in steps {
        peer.apply_projection(b)?;
    }
    Some(())
}

// An inverse sort assigns surviving records to different physical slots.
// Shrink the source and destination of each edge in their own coordinates.
// Only moved rows can change membership, even for a million-row interval.
pub(super) fn transport_slots(
    edit: AxisEdit,
    slots: &mut HashMap<u32, u32>,
    peers: &[AxisEdit],
) -> Option<Vec<AxisEdit>> {
    let (axis, lo, hi) = edit.interval();
    if axis != SheetAxis::Row {
        return Some(vec![edit]);
    }
    let mut physical = vec![edit];
    if !edit.is_delete() {
        if let Some(deleted) = Deletions::new(peers) {
            let gap = deleted.restore_gap(lo, slots);
            physical[0] = AxisEdit::insert(axis, gap, hi - lo + 1);
            if !physical[0].valid() {
                return None;
            }
        }
    } else {
        let mut boundaries = std::collections::BTreeSet::from([lo, hi + 1]);
        for (&source, &dest) in slots.iter() {
            if (lo..=hi).contains(&source) != (lo..=hi).contains(&dest) {
                for point in [dest, dest + 1] {
                    if !boundaries.remove(&point) {
                        boundaries.insert(point);
                    }
                }
            }
        }
        let mut edges = boundaries.into_iter().rev();
        physical.clear();
        while let Some(end) = edges.next() {
            let start = edges.next()?;
            physical.push(AxisEdit::delete(axis, start, end - start));
        }
    }
    let deletes = Deletions::new(&physical);
    let mut mapped = HashMap::with_capacity(slots.len());
    // A sparse permutation can straddle untouched rows. They are implicit
    // identity edges before the deletion, but may shift by different amounts.
    let map = |row| {
        deletes
            .as_ref()
            .map_or_else(|| physical[0].row(row), |d| d.index(row))
    };
    if physical != [edit] {
        let (_, gap, _) = physical.last()?.interval();
        let end = if edit.is_delete() {
            hi.max(physical[0].interval().2) + 1
        } else {
            for offset in 0..=hi - lo {
                mapped.insert(lo + offset, gap + offset);
            }
            lo.max(gap)
        };
        for source in lo.min(gap)..end {
            if !slots.contains_key(&source)
                && let Some(a) = edit.row(source)
            {
                let b = map(source)?;
                if a != b {
                    mapped.insert(a, b);
                }
            }
        }
    }
    for (source, target) in slots.drain() {
        let to = map(target);
        match (edit.row(source), to) {
            (Some(a), Some(b)) => {
                if a != b {
                    mapped.insert(a, b);
                }
            }
            (None, None) => {}
            _ => return None,
        }
    }
    *slots = mapped;
    Some(physical)
}

#[test]
fn split_axis_composed_coordinates_match_sequential_deletions() {
    for axis in [SheetAxis::Row, SheetAxis::Column] {
        for mask in 1..256 {
            let edits: Vec<_> = (0..8)
                .rev()
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| AxisEdit::delete(axis, i * 3, i % 3 + 1))
                .collect();
            let deleted = Deletions::new(&edits).unwrap();
            for point in 0..28 {
                assert_eq!(
                    deleted.index(point),
                    edits.iter().try_fold(point, |p, e| e.index(p))
                );
            }
        }
    }
}

pub(super) fn project_sort(
    rows: HashMap<u32, u32>,
    axes: &[AxisEdit],
    slots: &mut HashMap<u32, u32>,
) -> Option<HashMap<u32, u32>> {
    let mut projected = HashMap::with_capacity(rows.len());
    let deleted = Deletions::new(axes);
    let map_row = |row| match &deleted {
        Some(d) if d.axis == SheetAxis::Row => d.index(row),
        Some(_) => Some(row),
        None => axes.iter().try_fold(row, |r, edit| edit.row(r)),
    };
    // Restore surviving records in their pre-sort order using only
    // surviving slots. Never recover the content of a deleted row.
    if slots.is_empty() && rows.keys().all(|&row| map_row(row).is_some()) {
        for (from, to) in rows {
            projected.insert(map_row(from)?, map_row(to)?);
        }
    } else {
        // The stored permutation omits fixed points. A deletion
        // can move those rows relative to the surviving records.
        // Visit the whole sort window in original order, keeping
        // only changed edges in the reconstructed permutation.
        let first = *rows.keys().min()?;
        let last = *rows.keys().max()?;
        let by_target: HashMap<_, _> = rows.into_iter().map(|(a, b)| (b, a)).collect();
        let slot = |row| slots.get(&row).copied().unwrap_or(row);
        let mut available = (first..=last).map(slot).filter(|&r| map_row(r).is_some());
        let mut next = Vec::new();
        for to in first..=last {
            let src = slot(by_target.get(&to).copied().unwrap_or(to));
            let dest = if let Some(from) = map_row(src) {
                let dest = available.next()?;
                if src != dest {
                    projected.insert(from, map_row(dest)?);
                }
                dest
            } else {
                src
            };
            if to != dest {
                next.push((to, dest));
            }
        }
        slots.retain(|row, _| !(first..=last).contains(row));
        slots.extend(next);
    }
    Some(projected)
}
