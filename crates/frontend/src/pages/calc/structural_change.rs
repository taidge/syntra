//! A layout transition moves existing sheet arrays without re-encoding their cells.
//! Only erased cells and rewritten formula text need payloads for the inverse.
use super::*;
use edit_history::PeerCell;
use serde_json::Value;
use syntra_doc_engine::calc::{CellRef, rename_sheet_references};

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct StructuralChange {
    layout: Value,
    #[serde(skip)]
    pub detached: Option<(uuid::Uuid, Rc<grid::Drawings>)>,
    validations: Vec<(uuid::Uuid, usize, String)>,
    drawing_copy: Option<(uuid::Uuid, uuid::Uuid)>,
    drawings: Vec<(uuid::Uuid, Option<Value>)>,
    inherited: Vec<(Option<usize>, String)>,
    ids: Vec<uuid::Uuid>,
    pub targets: Vec<Option<usize>>,
    pub(super) axis: Option<(usize, AxisEdit)>,
    cells: Vec<(CellKey, String)>,
    // Pivot refresh replaces both the editing text and the typed record.
    // An absent preimage must be removed on undo, including newly added rows.
    pub(super) replacements: Vec<(CellKey, Option<String>, Option<Value>)>,
    formulas: Vec<(CellKey, Value)>,
    records: Vec<(CellKey, Value)>,
    styles: Vec<(CellKey, CellStyle)>,
    names: Vec<String>,
    merges: HashMap<usize, Vec<MergedRange>>,
}

impl StructuralChange {
    pub fn new(book: &Book, layout: Value, axis: Option<(usize, AxisEdit)>) -> Self {
        let mut native = Native::from_doc(layout);
        let (names, cells, styles, merges) = hydrate_workbook(&native);
        let mut inherited = Vec::new();
        if let Some((edited, _)) = axis {
            for (si, sheet) in native["sheets"].as_array().unwrap().iter().enumerate() {
                if si == edited {
                    continue;
                }
                if let Some(fields) = book.content["sheets"][si].as_object() {
                    inherited.extend(
                        fields
                            .keys()
                            .filter(|key| key.as_str() != "cells" && sheet.get(key).is_none())
                            .map(|key| (Some(si), key.clone())),
                    );
                }
            }
        }
        native.unpack(None);
        let mut validations = Vec::new();
        if let Some((edited, edit)) = axis {
            let target = book.snapshot.sheets[edited].to_lowercase();
            for (si, owner) in book.snapshot.sheets.iter().enumerate() {
                if si == edited {
                    continue;
                }
                let id = book.snapshot.cells.ids()[si];
                for (index, text) in book.content.referencing_validations(id, &target) {
                    let rewritten =
                        edit.rewrite_formula(text, owner, &book.snapshot.sheets[edited]);
                    if text != rewritten {
                        validations.push((id, index, rewritten));
                    }
                }
            }
        }
        let mut layout = native.layout;
        layout["collaboration_structure"] = match axis {
            Some((i, edit)) if edit.valid() => {
                snapshot_merge::stamp(book, i, snapshot_merge::Op::Axis(edit))
            }
            _ => serde_json::json!(uuid::Uuid::new_v4()),
        };
        Self {
            detached: None,
            validations,
            drawing_copy: None,
            drawings: native
                .drawings
                .into_iter()
                .map(|(id, d)| (id, Some(d.full())))
                .collect(),
            inherited,
            formulas: vec![],
            records: native
                .records
                .iter()
                .map(|(k, v)| (k, (**v).clone()))
                .collect(),
            ids: cells.ids().to_vec(),
            targets: (0..book.snapshot.sheets.len()).map(Some).collect(),
            layout,
            axis,
            names,
            merges,
            replacements: vec![],
            cells: cells.iter().map(|(k, v)| (k, v.clone())).collect(),
            styles: styles.iter().map(|(k, v)| (k, v.clone())).collect(),
        }
    }
    pub fn mark_delete(&mut self, book: &Book, index: usize) {
        self.layout["collaboration_structure"] =
            snapshot_merge::stamp(book, index, snapshot_merge::Op::Delete);
    }
    pub fn duplicate(&mut self, book: &Book, source: usize, target: usize) {
        if book.content.drawing(source).is_some() {
            self.drawing_copy = Some((book.snapshot.cells.ids()[source], self.ids[target]));
        }
        self.records.extend(
            book.content
                .records
                .sheet(source)
                .map(|((_, r, c), v)| ((target, r, c), (**v).clone())),
        );
        self.cells.extend(
            book.snapshot
                .cells
                .sheet(source)
                .map(|((_, r, c), text)| ((target, r, c), text.clone())),
        );
        self.adjust_formulas(book, source, Some(target));
        for ((_, r, c), style) in book.snapshot.styles.sheet(source) {
            self.styles.push(((target, r, c), style.clone()));
        }
    }
    pub fn rewrite(&mut self, book: &Book, edited: usize) {
        self.adjust_formulas(book, edited, None);
    }
    fn adjust_formulas(&mut self, book: &Book, edited: usize, copy: Option<usize>) {
        let old = &book.snapshot.sheets[edited];
        let new = copy
            .or(self.targets[edited])
            .map_or("", |dest| self.names[dest].as_str());
        // Only formula-like inputs need a native-type lookup. A literal beginning
        // with '=' stays text unless the user has actually edited it.
        for (key, text) in book
            .snapshot
            .cells
            .referencing(edited, old, self.axis.is_some())
        {
            if copy.is_some() && key.0 != edited {
                continue;
            }
            let mut dest = match self.map(key) {
                Some(d) => d,
                None => continue,
            };
            if let Some(si) = copy {
                dest.0 = si;
            }
            let original = book.content.records.get(&key);
            let stored = original.filter(|v| cell_input_text(v) == *text);
            if stored.is_some_and(|v| !v["formula"].is_string()) {
                continue;
            }
            let next = match self.axis {
                Some((_, axis)) => axis.rewrite_formula(text, &book.snapshot.sheets[key.0], old),
                None => rename_sheet_references(text, old, new),
            };
            if &next != text {
                if original.is_some() {
                    let plain = stored
                        .and_then(|v| v["formula"].as_str())
                        .is_some_and(|v| !v.starts_with('='));
                    self.formulas.push((
                        dest,
                        Value::String(if plain {
                            next[1..].into()
                        } else {
                            next.clone()
                        }),
                    ));
                }
                self.cells.push((dest, next));
            }
        }
    }
    pub fn rebase(
        &mut self,
        peers: &mut HashMap<CellKey, PeerCell>,
        names: &mut Vec<String>,
    ) -> bool {
        let mut rewritten = Vec::new();
        for (key, mut formula) in std::mem::take(peers) {
            // Undoing an insertion that now owns a peer value is destructive.
            let Some(dest) = self.map(key) else {
                if matches!(formula, PeerCell::Deleted) {
                    continue;
                }
                return false;
            };
            if let PeerCell::Formula(text) = &mut formula {
                let mut next = text.clone();
                if let Some((sheet, axis)) = self.axis {
                    next = axis.rewrite_formula(text, &names[key.0], &names[sheet]);
                } else {
                    for (src, target) in self.targets.iter().enumerate() {
                        let new = target.map_or("", |i| self.names[i].as_str());
                        if names[src] != new {
                            next = rename_sheet_references(&next, &names[src], new);
                        }
                    }
                }
                if next != *text {
                    rewritten.push((dest, next.clone()));
                    *text = next;
                }
            }
            peers.insert(dest, formula);
        }
        self.replacements.retain(|(k, _, _)| !peers.contains_key(k));
        self.cells.retain(|(k, _)| !peers.contains_key(k));
        self.styles.retain(|(k, _)| !peers.contains_key(k));
        self.formulas.retain(|(k, _)| !peers.contains_key(k));
        for (key, text) in rewritten {
            self.cells
                .push((key, format!("={}", text.trim_start_matches('='))));
            self.formulas.push((key, Value::String(text)));
        }
        names.clone_from(&self.names);
        true
    }
    fn map(&self, (si, row, col): CellKey) -> Option<CellKey> {
        let dest = self.targets[si]?;
        if let Some((sheet, edit)) = self.axis
            && si == sheet
        {
            let point = edit.cell(CellRef::new(row, col))?;
            return Some((dest, point.row, point.col));
        }
        Some((dest, row, col))
    }
    fn relocate<T: GridValue>(&self, grid: &mut Grid<T>) -> Vec<(CellKey, T)> {
        let mut removed = grid.reorder(&self.targets, &self.ids);
        if let Some((si, axis)) = self.axis {
            removed.extend(grid.remap(si, |(r, c)| {
                axis.cell(CellRef::new(r, c)).map(|v| (v.row, v.col))
            }));
        }
        removed
    }
    pub fn apply(mut self, snap: &mut CalcSnapshot, native: &mut Native) -> Self {
        let mut drawings = vec![];
        if let Some((id, media)) = self.detached.take() {
            native.drawings.insert(id, media);
        }
        let mut detached = None;
        for (si, dest) in self.targets.iter().enumerate() {
            if dest.is_none()
                && let Some(&id) = snap.cells.ids().get(si)
                && let Some(old) = native.drawings.remove(&id)
            {
                if self.drawing_copy.is_some_and(|(_, to)| to == id) {
                    drawings.push((id, Some(old.geometry.clone())));
                } else {
                    // A delete command removes exactly one sheet. Keep its immutable
                    // bundle outside the JSON delta, even when rebasing the command.
                    assert!(detached.is_none());
                    detached = Some((id, old));
                }
            }
        }
        for (id, patch) in self.drawings.drain(..) {
            let old = native.drawings.remove(&id);
            if let Some(geometry) = patch {
                let mut next = grid::Drawings::split(geometry, old.as_deref());
                if let Some((source, target)) = self.drawing_copy
                    && target == id
                    && let Some(bundle) = native.drawings.get(&source)
                {
                    next.share_from(bundle);
                }
                if old.as_deref() == Some(&next) {
                    native.drawings.insert(id, old.unwrap());
                    continue;
                }
                native.drawings.insert(id, Rc::new(next));
            }
            // Removing an entire sheet already captures the drawing bundle.
            if snap.cells.ids().contains(&id) {
                drawings.push((
                    id,
                    old.map(|d| {
                        if native.drawings.contains_key(&id) {
                            d.geometry.clone()
                        } else {
                            d.full()
                        }
                    }),
                ));
            }
        }
        let scope = self.axis.map(|(si, _)| si);
        native.unpack(scope);
        for (id, index, text) in &mut self.validations {
            native.swap_validation(*id, *index, text);
        }
        let raw = &mut native.layout;
        let removed = self.relocate(&mut native.records);
        let mut inverse = Self {
            detached,
            validations: std::mem::take(&mut self.validations),
            drawing_copy: self.drawing_copy,
            drawings,
            inherited: vec![],
            formulas: vec![],
            records: removed
                .into_iter()
                .map(|(k, v)| (k, Rc::unwrap_or_clone(v)))
                .collect(),
            ids: snap.cells.ids().to_vec(),
            targets: vec![None; self.names.len()],
            axis: self.axis.map(|(i, a)| (i, a.inverse())),
            replacements: vec![],
            cells: self.relocate(&mut snap.cells),
            styles: self.relocate(&mut snap.styles),
            layout: std::mem::replace(raw, self.layout),
            names: std::mem::replace(&mut snap.sheets, self.names),
            merges: if let Some(si) = scope {
                let old = snap.merged_cells.remove(&si);
                if let Some(next) = self.merges.remove(&si) {
                    snap.merged_cells.insert(si, next);
                }
                old.into_iter().map(|ranges| (si, ranges)).collect()
            } else {
                std::mem::replace(&mut snap.merged_cells, self.merges)
            },
        };
        // On replay move inherited fields directly from the live document;
        // inverse commands only encode names of unchanged fields.
        for (source, key) in self.inherited {
            let dest = source.map(|i| self.targets[i].unwrap());
            let (old, new) = match (source, dest) {
                (Some(i), Some(j)) => (&mut inverse.layout["sheets"][i], &mut raw["sheets"][j]),
                _ => (&mut inverse.layout, &mut *raw),
            };
            new[&key] = old.as_object_mut().unwrap().remove(&key).unwrap();
            inverse.inherited.push((dest, key));
        }
        fn compact(
            old: &mut Value,
            new: &Value,
            skip: &str,
            source: Option<usize>,
            fields: &mut Vec<(Option<usize>, String)>,
        ) {
            if let Some(obj) = old.as_object_mut() {
                obj.retain(|k, v| {
                    if k != skip && new.get(k) == Some(v) {
                        fields.push((source, k.clone()));
                        false
                    } else {
                        true
                    }
                });
            }
        }
        compact(
            &mut inverse.layout,
            raw,
            "sheets",
            None,
            &mut inverse.inherited,
        );
        for (source, dest) in self.targets.into_iter().enumerate() {
            let Some(dest) = dest else { continue };
            inverse.targets[dest] = Some(source);
            let Some(sheet) = inverse.layout["sheets"].get_mut(source) else {
                continue;
            };
            compact(
                sheet,
                &raw["sheets"][dest],
                "cells",
                Some(dest),
                &mut inverse.inherited,
            );
        }
        for (key, input, record) in self.replacements {
            let old_input = match input {
                Some(text) => snap.cells.insert(key, text),
                None => snap.cells.remove(&key),
            };
            let old_record = match record {
                Some(value) => native.records.insert(key, Rc::new(value)),
                None => native.records.remove(&key),
            };
            inverse
                .replacements
                .push((key, old_input, old_record.map(Rc::unwrap_or_clone)));
        }
        for (key, v) in self.records {
            native.records.insert(key, Rc::new(v));
        }
        for (key, value) in self.formulas {
            if let Some(cell) = native.records.get_mut(&key) {
                let old = std::mem::replace(&mut Rc::make_mut(cell)["formula"], value);
                if let Some(source) = inverse.map(key) {
                    inverse.formulas.push((source, old));
                }
            }
        }
        for (key, value) in self.cells.drain(..) {
            if let Some(old) = snap.cells.insert(key, value)
                && let Some(source) = inverse.map(key)
            {
                inverse.cells.push((source, old));
            }
        }
        native.pack(scope);
        snap.styles.extend(self.styles);
        inverse
    }
}
