//! Application-owned workbook state and semantic Glory/Sapid presentation.
use super::*;
#[path = "calculation.rs"]
mod calculation;
use calculation::{CalculationCell, CalculationInput};
use syntra_doc_engine::calc::{
    AutoFilter, ColorFilter, DateGroup, FilterMask, FilterRule, TextRun,
};
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "office_history.rs"]
mod office_history;
#[path = "recovery.rs"]
mod recovery;
#[path = "snapshot_merge.rs"]
mod snapshot_merge;

#[cfg(target_arch = "wasm32")]
#[path = "calculation_worker.rs"]
mod calculation_worker;
#[cfg(target_arch = "wasm32")]
#[path = "cell_events.rs"]
mod cell_events;
#[cfg(target_arch = "wasm32")]
#[path = "clipboard_events.rs"]
mod clipboard_events;
#[cfg(target_arch = "wasm32")]
#[path = "pointer_events.rs"]
mod pointer_events;
#[cfg(target_arch = "wasm32")]
#[path = "print.rs"]
mod print;

pub(super) fn cell_input_text(cell: &serde_json::Value) -> String {
    if !cell["array"]["member"].is_null() {
        return String::new();
    }
    if let Some(formula) = cell["formula"].as_str() {
        if formula.starts_with('=') {
            formula.into()
        } else {
            format!("={formula}")
        }
    } else {
        cell_value_to_string(&cell["value"])
    }
}
fn calculated_text(value: &syntra_doc_engine::calc::CellValue) -> String {
    use syntra_doc_engine::calc::CellValue;
    match value {
        CellValue::Empty => String::new(),
        CellValue::Number(n) => format_number_default(*n),
        CellValue::Boolean(v) => if *v { "TRUE" } else { "FALSE" }.into(),
        CellValue::Text(s) | CellValue::Date(s) => s.clone(),
        CellValue::Error(s) if matches!(s.as_str(), "#SPILL!" | "#CALC!") => s.clone(),
        CellValue::Error(s) => format!("#ERR: {s}"),
    }
}

/// Apply only properties represented and changed in the editing surface.
fn merge_visible_delta(
    target: &mut serde_json::Value,
    before: &serde_json::Value,
    after: &serde_json::Value,
) {
    if before == after {
        return;
    }
    if let (Some(old), Some(new)) = (before.as_object(), after.as_object()) {
        if !target.is_object() {
            *target = serde_json::json!({});
        }
        for (key, value) in new {
            let previous = old.get(key).unwrap_or(&serde_json::Value::Null);
            // IndexMut inserts Null for a missing key. Do not touch unchanged
            // properties: bool/enumeration fields must retain serde defaults.
            if previous != value {
                merge_visible_delta(&mut target[key], previous, value);
            }
        }
    } else {
        *target = after.clone();
    }
}

type CalculatedCells = HashMap<CellKey, syntra_doc_engine::calc::CellValue>;

#[derive(Clone)]
struct CalculationCache {
    values: CalculatedCells,
    spills: HashMap<usize, std::collections::HashSet<(u32, u32)>>,
    filters: HashMap<usize, FilterMask>,
    #[cfg(target_arch = "wasm32")]
    pending: Option<Rc<CalculationInput>>,
}

// Store both layers verbatim. The save format normalizes formulas and styles,
// so a serialized workbook alone cannot restore the exact editing state.
#[path = "edit_history.rs"]
mod edit_history;
use super::grid::Native;
use edit_history::History;
#[path = "structural_change.rs"]
mod structural_change;
use structural_change::StructuralChange;

#[derive(Clone)]
struct Book {
    snapshot: CalcSnapshot,
    // The editable document and the last server version share immutable storage
    // until a structural command actually replaces one of them.
    content: Rc<Native>,
    baseline: Rc<Native>,
    undo: History,
    redo: History,
    revision: u64,
    dirty: bool,
    calculation: RefCell<Option<CalculationCache>>,
    conflict: Option<serde_json::Value>,
    conflict_location: Option<String>,
}
impl Default for Book {
    fn default() -> Self {
        let ids = vec![uuid::Uuid::new_v4()];
        Self {
            snapshot: CalcSnapshot {
                cells: Grid::with_ids(ids.clone()),
                styles: Grid::with_ids(ids),
                merged_cells: HashMap::new(),
                sheets: vec!["Sheet1".into()],
            },
            content: Rc::new(Native::split(serde_json::json!({"sheets": []}), vec![])),
            baseline: Rc::default(),
            undo: History::default(),
            redo: History::default(),
            revision: 0,
            dirty: false,
            calculation: RefCell::new(None),
            conflict: None,
            conflict_location: None,
        }
    }
}
impl Book {
    fn hydrate(&mut self, content: serde_json::Value) {
        let content = Native::from_doc(content);
        let (mut sheets, mut cells, mut styles, merged_cells) = hydrate_workbook(&content);
        if sheets.is_empty() {
            sheets.push("Sheet1".into());
            let ids = vec![uuid::Uuid::new_v4()];
            cells = Grid::with_ids(ids.clone());
            styles = Grid::with_ids(ids);
        }
        self.calculation.borrow_mut().take();
        self.conflict = None;
        self.conflict_location = None;
        self.snapshot = CalcSnapshot {
            sheets,
            cells,
            styles,
            merged_cells,
        };
        self.content = Rc::new(content);
        self.baseline = self.content.clone();
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.revision += 1;
    }
    fn recovery_json(&self, base_version: i32, remote_version: i32) -> Result<String, String> {
        let remote = self.conflict.as_ref().ok_or("Conflict already resolved")?;
        serde_json::to_string(&recovery::Recovery {
            base_version,
            remote_version,
            base: self.baseline.as_ref().clone().into_document(),
            local: self.serialize_raw(),
            remote: remote.clone(),
        })
        .map_err(|e| e.to_string())
    }
    fn accepts_version(&self, incoming: i32, base: i32, remote: i32) -> bool {
        incoming > base && (self.conflict.is_none() || incoming > remote)
    }
    fn apply_snapshot(&mut self, remote: serde_json::Value) -> bool {
        let valid = Native::valid_remote(&remote);
        if !valid || self.conflict.is_some() {
            self.conflict_location = (!valid)
                .then(|| "Invalid server workbook. Download both versions to recover.".into());
            self.conflict = Some(remote);
            return false;
        }
        if !self.dirty && self.undo.entries.is_empty() && self.redo.entries.is_empty() {
            self.hydrate(remote);
            return true;
        }
        let remote = Native::from_doc(remote);
        let merged = match snapshot_merge::merge(&self.baseline, self, &remote) {
            Ok(plan) => plan,
            Err(cell) => {
                let mut location = None;
                if let Some((mut projected, plan)) =
                    snapshot_merge::project(self, &remote, &mut location)
                {
                    projected.accept_merge(remote, plan);
                    *self = projected;
                    return true;
                }
                if !self.dirty {
                    self.hydrate(remote.into_document());
                    return true;
                }
                if self.baseline.layout.is_null() && !self.content["id"].is_string() {
                    self.content = Rc::new(remote.clone());
                }
                self.conflict_location = Some(match cell {
                    Some((si, r, c)) => format!(
                        "Conflict at {}!{}",
                        self.snapshot.sheets[si],
                        cell_ref(r, c)
                    ),
                    None => location.unwrap_or_else(|| "Workbook conflict".into()),
                });
                self.conflict = Some(remote.into_document());
                return false;
            }
        };
        self.accept_merge(remote, merged);
        true
    }
    fn accept_merge(&mut self, remote: Native, merged: snapshot_merge::Merge) {
        // Keep local typed preimages intact for inverse edits. Only remote
        // coordinates replace backing records or grid values.
        self.baseline = Rc::new(remote);
        if !merged.remote_changes.is_empty() {
            merged.patch_backing(Rc::make_mut(&mut self.content));
            self.undo = std::mem::take(&mut self.undo).rebase(&merged, &self.snapshot.sheets);
            self.redo = std::mem::take(&mut self.redo).rebase(&merged, &self.snapshot.sheets);
            for (&key, cell) in &merged.remote_changes {
                self.snapshot.cells.remove(&key);
                self.snapshot.styles.remove(&key);
                if let Some(v) = cell {
                    self.snapshot.cells.insert(key, cell_input_text(v));
                    let style = v.get("format").map(style_from_json).unwrap_or_default();
                    if style != CellStyle::default() {
                        self.snapshot.styles.insert(key, style);
                    }
                }
            }
        }
        self.changed();
        self.dirty = merged.pending;
    }
    fn observe_commit(&mut self, committed: serde_json::Value, revision: Option<u64>) {
        self.baseline = Rc::new(Native::from_doc(committed));
        if revision == Some(self.revision) {
            // Acknowledgement advances the merge base, not the original
            // types underlying pending undo commands (e.g. text "00123").
            if self.undo.entries.is_empty() && self.redo.entries.is_empty() {
                self.content = self.baseline.clone();
            }
            self.dirty = false;
        }
    }
    fn checkpoint_cells(&mut self, keys: impl IntoIterator<Item = CellKey>) {
        self.redo.clear();
        self.undo.capture(&self.snapshot, keys);
        self.changed();
    }
    fn clear_cells(
        &mut self,
        sheet: usize,
        points: Vec<(u32, u32)>,
        cut: bool,
    ) -> Result<(), String> {
        let keys: Vec<_> = points
            .into_iter()
            .map(|(r, c)| (sheet, r, c))
            .filter(|k| {
                self.snapshot.cells.contains_key(k) || (cut && self.snapshot.styles.contains_key(k))
            })
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        self.validate_edits(keys.iter().map(|&k| (k, "")))?;
        self.checkpoint_cells(keys.iter().copied());
        for key in keys {
            self.snapshot.cells.remove(&key);
            if cut {
                self.snapshot.styles.remove(&key);
            }
        }
        Ok(())
    }
    fn change_merge(&mut self, si: usize, range: MergedRange, unmerge: bool) {
        let mut ranges = self
            .snapshot
            .merged_cells
            .get(&si)
            .cloned()
            .unwrap_or_default();
        ranges.retain(|r| !r.overlaps(range));
        if !unmerge && range.start != range.end {
            ranges.push(range);
        }
        if self
            .snapshot
            .merged_cells
            .get(&si)
            .map(Vec::as_slice)
            .unwrap_or_default()
            == ranges
        {
            return;
        }
        self.undo.capture_merges(&self.snapshot, si);
        self.redo.clear();
        if ranges.is_empty() {
            self.snapshot.merged_cells.remove(&si);
        } else {
            self.snapshot.merged_cells.insert(si, ranges);
        }
        self.changed();
    }
    fn permute_rows(&mut self, sheet: usize, positions: HashMap<u32, u32>) {
        if positions.is_empty() {
            return;
        }
        self.redo.clear();
        let stamp = snapshot_merge::sort_stamp(self, sheet, &positions);
        self.undo.permute(
            &mut self.snapshot,
            &mut self.content,
            sheet,
            positions,
            Some(stamp),
        );
        self.changed();
    }
    fn travel(&mut self, redo: bool) {
        let (source, target) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if source.transfer(target, &mut self.snapshot, &mut self.content) {
            self.changed();
        }
    }
    fn changed(&mut self) {
        self.calculation.borrow_mut().take();
        self.revision += 1;
        self.dirty = true;
    }
    fn sheet_fields(&self, si: usize) -> serde_json::Value {
        let name = &self.snapshot.sheets[si];
        let mut sheet = match self.content["sheets"].get(si).and_then(|v| v.as_object()) {
            Some(fields) => serde_json::Value::Object(
                fields
                    .iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "cells" | "merged_cells" | "name"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
            None => serde_json::json!(syntra_doc_engine::Sheet::new(name.clone())),
        };
        if self.content["sheets"].get(si).is_none()
            && let Some(id) = self.snapshot.cells.ids().get(si)
        {
            sheet["id"] = serde_json::json!(id);
        }
        self.content.expand(si, &mut sheet);
        sheet["name"] = name.clone().into();
        let ranges: Vec<_> = self
            .snapshot
            .merged_cells
            .get(&si)
            .into_iter()
            .flatten()
            .map(|range| ModelMergedRange::from(range.normalized()))
            .collect();
        sheet["merged_cells"] = serde_json::json!(ranges);
        sheet
    }
    /// Visit each live coordinate once. Unedited cells borrow their original type,
    /// comments and format. Only a changed cell needs a new JSON record.
    fn visit_cells<'a, E>(
        &'a self,
        mut visit: impl FnMut(CellKey, std::borrow::Cow<'a, serde_json::Value>) -> Result<(), E>,
    ) -> Result<(), E> {
        use std::borrow::Cow;
        let mut remaining: std::collections::HashSet<_> = self
            .snapshot
            .cells
            .keys()
            .chain(self.snapshot.styles.keys())
            .collect();
        let mut emit = |key: CellKey, original: Option<&'a serde_json::Value>| {
            let value = self
                .snapshot
                .cells
                .get(&key)
                .map(String::as_str)
                .unwrap_or_default();
            let mut cell = match original {
                Some(v) => Cow::Borrowed(v),
                None => Cow::Owned(serde_json::json!({"comment":null})),
            };
            let replaced = original.is_none_or(|v| cell_input_text(v) != value);
            if replaced {
                let edited = CalculationCell::edited(value);
                let changed = cell.to_mut();
                changed["formula"] = serde_json::json!(edited.formula);
                changed["value"] = serde_json::json!(edited.value);
            }
            let previous = original
                .and_then(|v| v.get("format"))
                .map(style_from_json)
                .unwrap_or_default();
            let default_style = CellStyle::default();
            let next = self.snapshot.styles.get(&key).unwrap_or(&default_style);
            if (replaced || previous.text_color != next.text_color)
                && cell.get("text_runs").is_some()
            {
                cell.to_mut().as_object_mut().unwrap().remove("text_runs");
            }
            if &previous != next {
                let before = style_to_value(&previous);
                let after = style_to_value(next);
                if before != after {
                    merge_visible_delta(&mut cell.to_mut()["format"], &before, &after);
                }
            }
            visit(key, cell)
        };
        for (key, v) in self.content.records.iter().map(|(k, v)| (k, v.as_ref())) {
            if remaining.remove(&key) {
                emit(key, Some(v))?;
            }
        }
        for key in remaining {
            emit(key, None)?;
        }
        Ok(())
    }
    fn serialize_raw(&self) -> serde_json::Value {
        let mut root = self.content.metadata();
        let mut sheets: Vec<_> = (0..self.snapshot.sheets.len())
            .map(|i| self.sheet_fields(i))
            .collect();
        let mut cells = vec![Vec::new(); sheets.len()];
        self.visit_cells(|(i, row, col), value| {
            cells[i].push(((row, col), value.into_owned()));
            Ok::<_, std::convert::Infallible>(())
        })
        .unwrap();
        for (si, (sheet, mut entries)) in sheets.iter_mut().zip(cells).enumerate() {
            self.content.attach(si, sheet, true);
            entries.sort_unstable_by_key(|(key, _)| *key);
            sheet["cells"] = serde_json::Value::Array(
                entries
                    .into_iter()
                    .map(|((row, col), cell)| {
                        serde_json::Value::Array(vec![
                            serde_json::json!({"row":row,"col":col}),
                            cell,
                        ])
                    })
                    .collect(),
            );
        }
        root["sheets"] = serde_json::Value::Array(sheets);
        root
    }
    fn ensure_calculated(&self) {
        if self.calculation.borrow().is_some() {
            return;
        }
        let input = CalculationInput::from_workbook(&self.snapshot, &self.content);
        let mut cache = CalculationCache {
            values: input.constants(),
            filters: HashMap::new(),
            spills: HashMap::new(),
            #[cfg(target_arch = "wasm32")]
            pending: None,
        };
        #[cfg(target_arch = "wasm32")]
        if input.needs_worker() {
            cache.pending = Some(Rc::new(input));
            *self.calculation.borrow_mut() = Some(cache);
            return;
        }
        self.store_results(
            &mut cache,
            input
                .calculate(usize::MAX)
                .expect("calculation fits in memory"),
        );
        *self.calculation.borrow_mut() = Some(cache);
    }

    fn store_results(&self, cache: &mut CalculationCache, results: calculation::FormulaResults) {
        for (key, value) in results {
            // Worker results at coordinates with no formula input and no
            // fixed-array owner exist only for the current spill extent.
            if self.snapshot.cells.get(&key).is_none_or(String::is_empty)
                && self
                    .content
                    .records
                    .get(&key)
                    .is_none_or(|v| v["array"].is_null())
            {
                cache
                    .spills
                    .entry(key.0)
                    .or_default()
                    .insert((key.1, key.2));
            }
            cache.values.insert(key, value);
        }
        cache.filters.clear();
    }

    #[cfg(target_arch = "wasm32")]
    fn pending_calculation(&self) -> Option<Rc<CalculationInput>> {
        self.ensure_calculated();
        self.calculation
            .borrow()
            .as_ref()
            .expect("calculated")
            .pending
            .clone()
    }

    #[cfg(target_arch = "wasm32")]
    fn calculation_allows_save(
        &self,
        (revision, progress): (u64, calculation_worker::Progress),
    ) -> bool {
        self.pending_calculation().is_none()
            || (self.revision == revision && progress.allows_raw_save())
    }

    #[cfg(target_arch = "wasm32")]
    fn accept_calculation(&self, revision: u64, values: calculation::FormulaResults) -> bool {
        if self.revision != revision {
            return false;
        }
        let mut calculation = self.calculation.borrow_mut();
        let Some(cache) = calculation.as_mut() else {
            return false;
        };
        if cache.pending.take().is_none() {
            return false;
        }
        self.store_results(cache, values);
        true
    }

    fn auto_filter(&self, si: usize) -> Option<AutoFilter> {
        AutoFilter::deserialize(self.content.fields(si).get("auto_filter")?).ok()
    }

    fn text_runs(&self, key: CellKey) -> Vec<TextRun> {
        let Some(record) = self.content.records.get(&key) else {
            return vec![];
        };
        let Some(runs) = record.get("text_runs") else {
            return vec![];
        };
        let Some(value) = self.snapshot.cells.get(&key) else {
            return vec![];
        };
        let current = self.snapshot.styles.get(&key).map_or("", |s| &s.text_color);
        if cell_input_text(record) != *value
            || style_from_json(&record["format"]).text_color != current
        {
            return vec![];
        }
        <Vec<TextRun> as serde::Deserialize>::deserialize(runs)
            .ok()
            .filter(|runs| TextRun::valid(value, runs))
            .unwrap_or_default()
    }

    fn filter_mask(&self, si: usize) -> Option<FilterMask> {
        self.content.fields(si).get("auto_filter")?;
        self.ensure_calculated();
        let mut cache = self.calculation.borrow_mut();
        let cache = cache.as_mut()?;
        if let Some(mask) = cache.filters.get(&si) {
            return Some(mask.clone());
        }
        let filter = self.auto_filter(si)?;
        let extra = cache
            .spills
            .get(&si)
            .into_iter()
            .flatten()
            .map(|&(r, c)| (si, r, c))
            .filter(|k| !self.snapshot.cells.contains_key(k));
        let cells = self
            .snapshot
            .cells
            .sheet(si)
            .map(|(key, _)| key)
            .chain(extra)
            .filter_map(|key| cache.values.get(&key).map(|value| (key.1, key.2, value)));
        let colored_blanks = filter
            .columns
            .values()
            .any(|rule| matches!(rule, FilterRule::Color(_)))
            .then(|| self.snapshot.styles.sheet(si))
            .into_iter()
            .flatten()
            .filter(|(key, _)| !cache.values.contains_key(key))
            .map(|((_, row, col), _)| (row, col, &CellValue::Empty));
        let mask = filter.project(
            cells.chain(colored_blanks),
            self.content["metadata"]["date1904"] == true,
            |row, col, value, color| {
                let selected = |style: &CellStyle| {
                    let text = if color.font {
                        &style.text_color
                    } else {
                        &style.fill_color
                    };
                    (!text.is_empty()).then(|| color.matches(text))
                };
                let inherited = conditional_style_for(&self.content, si, row, col, value)
                    .as_ref()
                    .and_then(selected)
                    .or_else(|| self.snapshot.styles.get(&(si, row, col)).and_then(selected))
                    .unwrap_or(color.rgb.is_none());
                if color.font {
                    color.matches_runs(inherited, &self.text_runs((si, row, col)))
                } else {
                    inherited
                }
            },
        );
        cache.filters.insert(si, mask.clone());
        Some(mask)
    }

    fn display(&self, si: usize, row: u32, col: u32) -> String {
        self.ensure_calculated();
        self.calculation
            .borrow()
            .as_ref()
            .expect("calculated")
            .values
            .get(&(si, row, col))
            .map(calculated_text)
            .or_else(|| self.snapshot.cells.get(&(si, row, col)).cloned())
            .unwrap_or_default()
    }
    fn alignment_class(&self, key: CellKey, align: &str) -> &'static str {
        use syntra_doc_engine::calc::HAlign;
        let resolved = match align {
            "left" => HAlign::Left,
            "center" => HAlign::Center,
            "right" => HAlign::Right,
            _ => {
                self.ensure_calculated();
                let cache = self.calculation.borrow();
                HAlign::General.resolve(
                    cache
                        .as_ref()
                        .and_then(|c| c.values.get(&key))
                        .unwrap_or(&CellValue::Empty),
                )
            }
        };
        match resolved {
            HAlign::Right => " cell-align-right",
            HAlign::Center => " cell-align-center",
            _ => " cell-align-left",
        }
    }
    fn numeric(&self, si: usize, row: u32, col: u32) -> Option<f64> {
        self.ensure_calculated();
        match self
            .calculation
            .borrow()
            .as_ref()
            .expect("calculated")
            .values
            .get(&(si, row, col))
        {
            Some(syntra_doc_engine::calc::CellValue::Number(n)) => Some(*n),
            _ => None,
        }
    }
    // A missing cached entry is blank only when there is no formula awaiting a worker result.
    fn resolved_cell<'a>(&self, cache: &'a CalculatedCells, key: CellKey) -> Option<&'a CellValue> {
        cache.get(&key).or_else(|| {
            (!self
                .snapshot
                .cells
                .get(&key)
                .is_some_and(|input| input.starts_with('='))
                && !self
                    .content
                    .records
                    .get(&key)
                    .is_some_and(|v| !v["array"].is_null()))
            .then_some(&CellValue::Empty)
        })
    }

    fn conditional_style(&self, si: usize, row: u32, col: u32) -> Option<CellStyle> {
        self.ensure_calculated();
        let cache = self.calculation.borrow();
        let value = self.resolved_cell(&cache.as_ref()?.values, (si, row, col))?;
        conditional_style_for(&self.content, si, row, col, value)
    }

    /// On a report sheet refresh the report. On a source sheet selecting its
    /// full rectangle, including headings, can extend all linked reports.
    fn refresh_pivots(&mut self, si: usize, range: MergedRange) -> Result<usize, String> {
        use syntra_doc_engine::calc::PivotTable;
        let ids = self.snapshot.cells.ids();
        let mut layout = self.layout_fields();
        let missing = || crate::i18n::t("calc.pivot_refresh_selection");
        let mut patches = Vec::new();
        let mut outputs = std::collections::HashSet::new();
        let mut first = None;
        self.ensure_calculated();
        {
            let cache = self.calculation.borrow();
            let values = &cache.as_ref().expect("calculated").values;
            for raw in layout["pivot_tables"].as_array_mut().ok_or_else(missing)? {
                let mut pivot: PivotTable =
                    serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
                let from_source = ids[si] == pivot.source_sheet_id
                    && range.start
                        == (
                            pivot.source_start.row.saturating_sub(1),
                            pivot.source_start.col,
                        )
                    && range.end.1 == pivot.source_end.col
                    && range.end.0 >= pivot.source_end.row;
                if from_source {
                    pivot.source_end.row = range.end.0;
                } else if ids[si] != pivot.target_sheet_id {
                    continue;
                }
                let src = ids
                    .iter()
                    .position(|id| *id == pivot.source_sheet_id)
                    .ok_or_else(missing)?;
                let dest = ids
                    .iter()
                    .position(|id| *id == pivot.target_sheet_id)
                    .ok_or_else(missing)?;
                first.get_or_insert(dest);
                let result = pivot.project(|row, col| {
                    self.resolved_cell(values, (src, row, col))
                        .ok_or_else(|| crate::i18n::t("calc.pivot_needs_values"))
                })?;
                let rows = result.len() as u32;
                pivot.validate_output(rows, |row, col| {
                    let key = (dest, row, col);
                    self.snapshot.cells.get(&key).is_some_and(|s| !s.is_empty())
                        || self
                            .content
                            .records
                            .get(&key)
                            .is_some_and(|v| !v["array"].is_null())
                })?;
                let extent = pivot.output_rows.max(rows);
                if patches.len() + 2 * extent as usize > MAX_RANGE_CELLS {
                    return Err(format!("Pivot output exceeds {MAX_RANGE_CELLS} cells"));
                }
                for offset in 0..extent {
                    let pair = result.get(offset as usize);
                    for col in 0..2 {
                        let key = (dest, pivot.target.row + offset, pivot.target.col + col);
                        if !outputs.insert(key) {
                            return Err("Pivot reports overlap".into());
                        }
                        let mut record = self
                            .content
                            .records
                            .get(&key)
                            .map(|v| (**v).clone())
                            .unwrap_or_else(|| serde_json::json!({"comment":null}));
                        let value = match pair {
                            Some((name, _)) if col == 0 => CellValue::Text(name.clone()),
                            Some((_, amount)) => CellValue::Number(*amount),
                            None => CellValue::Empty,
                        };
                        record["formula"] = serde_json::Value::Null;
                        record["value"] = serde_json::json!(value);
                        record.as_object_mut().unwrap().remove("text_runs");
                        let text = cell_input_text(&record);
                        patches.push((key, text, record));
                    }
                }
                pivot.output_rows = rows;
                *raw = serde_json::json!(pivot);
            }
        }
        let first = first.ok_or_else(missing)?;
        self.validate_edits(patches.iter().map(|(key, text, _)| (*key, text.as_str())))?;
        let mut change = StructuralChange::new(self, layout, None);
        change.replacements = patches
            .into_iter()
            .map(|(k, text, record)| (k, Some(text), Some(record)))
            .collect();
        if !self.commit_structure(change) {
            return Err("Pivot refresh exceeds undo budget".into());
        }
        Ok(first)
    }

    fn add_pivot(
        &mut self,
        si: usize,
        range: MergedRange,
    ) -> std::result::Result<usize, &'static str> {
        use syntra_doc_engine::calc::{PivotTable, Sheet};
        if !range.fits_batch() {
            return Err("calc.pivot_selection");
        }
        let mut content = self.layout_fields();
        // Project only the selection, preserving typed constants and requiring
        // all selected formulas to have completed in the worker.
        let mut source = Sheet::new(self.snapshot.sheets[si].clone());
        source.id = serde_json::from_value(content["sheets"][si]["id"].clone())
            .map_err(|_| "calc.pivot_selection")?;
        self.ensure_calculated();
        {
            let cache = self.calculation.borrow();
            let values = &cache.as_ref().expect("calculated").values;
            for row in range.start.0..=range.end.0 {
                for col in range.start.1..=range.end.1 {
                    let value = self
                        .resolved_cell(values, (si, row, col))
                        .ok_or("calc.pivot_needs_values")?;
                    if !matches!(value, CellValue::Empty) {
                        source.set_cell(row, col, value.clone());
                    }
                }
            }
        }
        let target = self.snapshot.sheets.len();
        let mut suffix = target;
        let name = loop {
            let name = format!("Pivot{suffix}");
            if !sheet_name_taken(&self.snapshot.sheets, &name, None)
                && !content["pivot_tables"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|p| {
                        p["name"]
                            .as_str()
                            .is_some_and(|other| other.eq_ignore_ascii_case(&name))
                    })
            {
                break name;
            }
            suffix += 1;
        };
        let (pivot, summary) = PivotTable::summary(&source, range.into(), name.clone())
            .map_err(|_| "calc.pivot_selection")?;
        if !append_array_entry(&mut content, "pivot_tables", serde_json::json!(pivot)) {
            return Err("calc.pivot_selection");
        }
        if !append_array_entry(&mut content, "sheets", serde_json::json!(summary)) {
            return Err("calc.pivot_selection");
        }
        self.commit_structure(StructuralChange::new(self, content, None));
        Ok(target)
    }

    fn serialize(&self) -> serde_json::Value {
        let mut content = self.serialize_raw();
        self.ensure_calculated();
        let calculation = self.calculation.borrow();
        let cache = calculation.as_ref().expect("calculated");
        for (si, sheet) in content["sheets"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            for pair in sheet["cells"].as_array_mut().into_iter().flatten() {
                let row = pair[0]["row"].as_u64().unwrap_or(0) as u32;
                let col = pair[0]["col"].as_u64().unwrap_or(0) as u32;
                if !pair[1]["formula"].is_null() || !pair[1]["array"].is_null() {
                    pair[1]["value"] = serde_json::to_value(
                        cache
                            .values
                            .get(&(si, row, col))
                            .unwrap_or(&syntra_doc_engine::CellValue::Empty),
                    )
                    .expect("cell values serialize");
                }
            }
        }
        content
    }
}

#[derive(Clone, Copy)]
struct Editor {
    book: Cage<Book>,
    calculation_epoch: Cage<u64>,
    sheet: Cage<usize>,
    active: Cage<(u32, u32)>,
    window: Cage<MergedRange>,
    pending_focus: Cage<Option<(u32, u32)>>,
    anchor: Cage<(u32, u32)>,
    end: Cage<(u32, u32)>,
    extra: Cage<Vec<(u32, u32)>>,
    extend: Cage<bool>,
    additive: Cage<bool>,
    formula: Cage<String>,
    formula_draft: Cage<Option<(usize, u32, u32)>>,
    editing: Cage<Option<(usize, u32, u32)>>,
    fill_preview: Cage<Option<MergedRange>>,
    resize_preview: Cage<Option<(bool, u32, f64)>>,
    status: Cage<String>,
    filter_error: Cage<String>,
}
enum FilterEdit {
    Set(FilterRule),
    ClearColumn,
    ClearAll,
}
impl Editor {
    fn range(self) -> MergedRange {
        MergedRange {
            start: self.anchor.get(),
            end: self.end.get(),
        }
        .normalized()
    }
    fn reveal(self, point: (u32, u32)) {
        let window = self.window.get_untracked();
        if !window.contains(point) {
            self.window.revise(|v| *v = window.reveal(point));
            self.pending_focus.revise(|v| *v = Some(point));
        }
    }
    fn check_size(self, range: MergedRange) -> bool {
        if !range.fits_batch() {
            self.status
                .revise(|v| *v = format!("Select at most {MAX_RANGE_CELLS} cells at once"));
            return false;
        }
        true
    }
    fn go_to(self, address: &str) {
        let destination = parse_cell_ref(address)
            .map(|point| {
                (
                    self.sheet.get(),
                    MergedRange {
                        start: point,
                        end: point,
                    },
                )
            })
            .or_else(|| {
                self.book
                    .with(|b| resolve_named_range(&b.content, self.sheet.get(), address))
            });
        let Some((sheet, range)) = destination else {
            self.status
                .revise(|v| *v = "Unknown cell address or named range".into());
            return;
        };
        if !self.check_size(range) || !self.finish_edit(false) {
            return;
        }
        if sheet != self.sheet.get() {
            self.sheet.revise(|v| *v = sheet);
        }
        if range.start == range.end {
            self.activate(range.start);
        } else {
            self.select_range(range);
        }
        self.pending_focus
            .revise(|v| *v = Some(self.active.get_untracked()));
    }
    fn read_active(self) {
        let si = self.sheet.get();
        let (r, c) = self.active.get();
        if self.formula_draft.get() == Some((si, r, c)) {
            return;
        }
        let raw = self.book.with(|b| {
            if b.content
                .records
                .get(&(si, r, c))
                .is_some_and(|v| !v["array"]["member"].is_null())
            {
                return b.display(si, r, c);
            }
            b.snapshot
                .cells
                .get(&(si, r, c))
                .cloned()
                .unwrap_or_default()
        });
        self.formula.revise(|v| *v = raw);
    }
    fn select_range(self, range: MergedRange) {
        if !self.finish_edit(false) {
            return;
        }
        let range = range.normalized();
        if !self.check_size(range) {
            return;
        }
        self.reveal(range.start);
        self.active.revise(|v| *v = range.start);
        self.anchor.revise(|v| *v = range.start);
        self.end.revise(|v| *v = range.end);
        self.extra.revise(Vec::clear);
        self.read_active();
    }
    fn select_point(self, point: (u32, u32), extend: bool, additive: bool) {
        if !self.finish_edit(false) {
            return;
        }
        if extend || self.extend.get() {
            if !self.check_size(MergedRange {
                start: self.anchor.get(),
                end: point,
            }) {
                return;
            }
            self.end.revise(|v| *v = point);
        } else if additive || self.additive.get() {
            let mut cells = self.selected();
            if cells.contains(&point) && cells.len() > 1 {
                cells.retain(|p| *p != point);
            } else if !cells.contains(&point) {
                cells.push(point);
            }
            let active = if cells.contains(&point) {
                point
            } else {
                cells[0]
            };
            cells.retain(|p| *p != active);
            self.active.revise(|v| *v = active);
            self.anchor.revise(|v| *v = active);
            self.end.revise(|v| *v = active);
            self.extra.revise(|v| *v = cells);
        } else {
            self.activate(point);
        }
        self.read_active();
    }
    fn dimension(self, sheet: &serde_json::Value, column: bool, index: u32) -> f64 {
        self.resize_preview
            .get()
            .filter(|(axis, i, _)| *axis == column && *i == index)
            .map(|(_, _, size)| size)
            .unwrap_or_else(|| sheet_axis_size(sheet, column, index))
    }
    #[cfg(target_arch = "wasm32")]
    fn resize_axis(self, column: bool, index: u32, size: f64) {
        let si = self.sheet.get();
        self.book.revise(|b| {
            let mut content = b.layout_fields();
            let key = if column {
                "column_widths"
            } else {
                "row_heights"
            };
            if !content["sheets"][si][key].is_object() {
                content["sheets"][si][key] = serde_json::json!({});
            }
            content["sheets"][si][key][index.to_string()] = serde_json::json!(size);
            b.commit_structure(StructuralChange::new(b, content, None));
        });
    }
    fn drag_fill(self, source: MergedRange, extent: MergedRange) -> bool {
        let si = self.sheet.get();
        let patch = self
            .book
            .with(|b| super::fill::plan_fill(&b.snapshot, si, source, extent));
        let patch = match patch {
            Ok(patch) => patch,
            Err(error) => {
                self.status.revise(|v| *v = error.to_string());
                return false;
            }
        };
        let error = self.book.with(|b| {
            b.validate_edits(
                patch
                    .changes
                    .iter()
                    .map(|c| ((si, c.point.0, c.point.1), c.value.as_deref().unwrap_or(""))),
            )
            .err()
        });
        if let Some(error) = error {
            self.status.revise(|v| *v = error);
            return false;
        }
        if !patch.changes.is_empty() {
            self.book.revise(|b| {
                b.checkpoint_cells(patch.changes.iter().map(|c| (si, c.point.0, c.point.1)));
                patch.apply_to(&mut b.snapshot);
            });
        }
        self.select_range(patch.range);
        true
    }
    fn selected(self) -> Vec<(u32, u32)> {
        current_selection_cells(
            self.active.get(),
            Some(self.anchor.get()),
            Some(self.end.get()),
            &self.extra.get(),
        )
    }
    fn step(self, dr: i32, dc: i32, extend: bool) {
        let si = self.sheet.get();
        let current = self.active.get();
        let range = self
            .book
            .with(|b| merged_range_at(&b.snapshot.merged_cells, si, current));
        let origin = range
            .map(|range| {
                (
                    if dr > 0 { range.end.0 } else { range.start.0 },
                    if dc > 0 { range.end.1 } else { range.start.1 },
                )
            })
            .unwrap_or(current);
        let mut target = (
            (origin.0 as i32 + dr).clamp(0, NUM_ROWS as i32 - 1) as u32,
            (origin.1 as i32 + dc).clamp(0, NUM_COLS as i32 - 1) as u32,
        );
        if !self.book.with(|book| {
            let fields = book.content.fields(si);
            for (index, delta, column, limit) in [
                (&mut target.0, dr, false, NUM_ROWS),
                (&mut target.1, dc, true, NUM_COLS),
            ] {
                if delta == 0 {
                    continue;
                }
                let mask = if column { None } else { book.filter_mask(si) };
                loop {
                    if let Some(mask) = &mask {
                        let Some(next) = mask.visible_from(*index, delta > 0) else {
                            return false;
                        };
                        *index = next;
                    }
                    if !axis_hidden(fields, column, *index) {
                        break;
                    }
                    let Some(next) = index
                        .checked_add_signed(delta.signum())
                        .filter(|&i| i < limit)
                    else {
                        return false;
                    };
                    *index = next;
                }
            }
            true
        }) {
            return;
        }
        if extend || self.extend.get() {
            let target = self.book.with(|b| {
                merged_range_at(&b.snapshot.merged_cells, si, target)
                    .map(|range| range.start)
                    .unwrap_or(target)
            });
            if !self.check_size(MergedRange {
                start: self.anchor.get(),
                end: target,
            }) {
                return;
            }
            self.reveal(target);
            self.active.revise(|v| *v = target);
            self.end.revise(|v| *v = target);
            let raw = self.book.with(|b| {
                b.snapshot
                    .cells
                    .get(&(si, target.0, target.1))
                    .cloned()
                    .unwrap_or_default()
            });
            self.formula.revise(|v| *v = raw);
        } else {
            self.activate(target);
        }
    }
    fn activate(self, point: (u32, u32)) {
        if !self.finish_edit(false) {
            return;
        }
        let sheet = self.sheet.get();
        let point = self.book.with(|book| {
            merged_range_at(&book.snapshot.merged_cells, sheet, point)
                .map(|range| range.start)
                .unwrap_or(point)
        });
        self.reveal(point);
        self.active.revise(|v| *v = point);
        self.anchor.revise(|v| *v = point);
        self.end.revise(|v| *v = point);
        self.extra.revise(Vec::clear);
        self.read_active();
    }
    fn edit_formula(self, value: String) {
        let (r, c) = self.active.get();
        let target = (self.sheet.get(), r, c);
        let dirty = self.book.with(|book| {
            book.snapshot
                .cells
                .get(&target)
                .map(String::as_str)
                .unwrap_or("")
                != value
        });
        self.formula_draft
            .revise(|draft| *draft = dirty.then_some(target));
        self.formula.revise(|formula| *formula = value);
    }
    fn apply_formula(self) {
        if !self.finish_edit(false) {
            return;
        }
        let point = self.active.get();
        if self.filtered_out(self.sheet.get(), point.0) {
            self.step(1, 0, false);
            if self.active.get() == point {
                self.step(-1, 0, false);
            }
        }
        let active = self.active.get();
        self.pending_focus.revise(|v| *v = Some(active));
    }

    fn commit(self, value: String) {
        let (r, c) = self.active.get();
        let target = self.formula_draft.get().unwrap_or((self.sheet.get(), r, c));
        self.commit_at(target, value);
    }
    fn commit_at(self, (si, r, c): (usize, u32, u32), value: String) -> bool {
        let error = self
            .book
            .with(|b| b.validate_edits([((si, r, c), value.as_str())]).err());
        if let Some(error) = error {
            self.status.revise(|v| *v = error);
            return false;
        }
        self.book.revise(|b| {
            if b.snapshot
                .cells
                .get(&(si, r, c))
                .map(String::as_str)
                .unwrap_or("")
                == value
            {
                return;
            }
            b.checkpoint_cells([(si, r, c)]);
            if value.is_empty() {
                b.snapshot.cells.remove(&(si, r, c));
            } else {
                b.snapshot.cells.insert((si, r, c), value);
            }
        });
        if self.formula_draft.get() == Some((si, r, c)) {
            self.formula_draft.revise(|draft| *draft = None);
        }
        true
    }
    #[cfg(target_arch = "wasm32")]
    fn begin_edit(self, point: (u32, u32), replacement: Option<String>) {
        if !self.finish_edit(false) {
            return;
        }
        self.activate(point);
        let (r, c) = self.active.get();
        if let Some(value) = replacement {
            self.formula.revise(|v| *v = value);
        }
        self.editing.revise(|v| *v = Some((self.sheet.get(), r, c)));
    }
    fn finish_edit(self, cancel: bool) -> bool {
        let Some(target) = self.editing.get().or(self.formula_draft.get()) else {
            return true;
        };
        if !cancel && !self.commit_at(target, self.formula.get()) {
            return false;
        }
        // Clear the session before unmounting its input: a subsequent blur must
        // never commit a cancelled draft or write it into the next active cell.
        self.editing.revise(|v| *v = None);
        self.formula_draft.revise(|draft| *draft = None);
        true
    }
    fn format(self, update: impl Fn(&mut CellStyle)) {
        let si = self.sheet.get();
        let cells = self.selected();
        self.book.revise(|b| {
            b.checkpoint_cells(cells.iter().map(|&(r, c)| (si, r, c)));
            for (r, c) in cells {
                update(b.snapshot.styles.entry((si, r, c)).or_default());
            }
        });
    }
    // Preserve selection by identity across reorders, remote replacements
    // and history. Never navigate to a hidden tab by its old ordinal.
    fn update_book(self, update: impl FnOnce(&mut Book)) {
        let index = self.sheet.get_untracked();
        let (next, changed) = self.book.revise(|book| {
            let old = book.snapshot.cells.ids().get(index).copied();
            update(book);
            let ids = book.snapshot.cells.ids();
            let visible = |i: &usize| book.content.visibility(*i).is_visible();
            let selected = old
                .and_then(|id| ids.iter().position(|v| *v == id))
                .filter(visible);
            let next = selected
                .or_else(|| (0..book.snapshot.sheets.len()).find(visible))
                .unwrap_or(0);
            (next, selected.is_none())
        });
        if changed || next != index {
            self.finish_edit(true);
            self.sheet.revise(|v| *v = next);
            self.activate(if changed {
                (0, 0)
            } else {
                self.active.get_untracked()
            });
        }
    }
    fn history(self, redo: bool) {
        self.update_book(|b| b.travel(redo));
        self.activate(self.active.get());
    }
    fn merge(self, unmerge: bool) {
        let si = self.sheet.get();
        let range = MergedRange {
            start: self.anchor.get(),
            end: self.end.get(),
        }
        .normalized();
        if !unmerge && self.intersects_array(si, range) {
            return;
        }
        self.book.revise(|b| b.change_merge(si, range, unmerge));
    }
    fn intersects_array(self, si: usize, range: MergedRange) -> bool {
        let overlap = self.book.with(|b| {
            b.content.records.arrays(si).any(|(p, a)| {
                a.end(&p).is_some_and(|end| {
                    p.row <= range.end.0
                        && end.row >= range.start.0
                        && p.col <= range.end.1
                        && end.col >= range.start.1
                })
            })
        });
        if overlap {
            self.status
                .revise(|v| *v = "Cannot change part of an array formula".into());
        }
        overlap
    }
    fn clear_selection(self, styles: bool) {
        let si = self.sheet.get();
        let cells = self.selected();
        let mut result = Ok(());
        self.book
            .revise(|b| result = b.clear_cells(si, cells, styles));
        if let Err(error) = result {
            self.status.revise(|v| *v = error);
        } else {
            self.read_active();
        }
    }
    fn sort(self, descending: bool) {
        let si = self.sheet.get();
        let a = self.anchor.get();
        let z = self.end.get();
        let window = self.window.get();
        let (first, last) = if a.0 == z.0 {
            (window.start.0, window.end.0)
        } else {
            (a.0.min(z.0), a.0.max(z.0))
        };
        if self.intersects_array(
            si,
            MergedRange {
                start: (first, 0),
                end: (last, NUM_COLS - 1),
            },
        ) {
            return;
        }
        let col = self.active.get().1;
        if self.book.with(|b| {
            merged_range_overlaps(
                &b.snapshot.merged_cells,
                si,
                (first, 0),
                (last, NUM_COLS - 1),
            )
        }) {
            self.status
                .revise(|v| *v = "Unmerge the selected rows before sorting".into());
            return;
        }
        self.book.revise(|b| {
            // Move stored cells including columns outside the visible window.
            let mut rows: Vec<_> = (first..=last)
                .map(|r| {
                    (
                        b.snapshot
                            .cells
                            .get(&(si, r, col))
                            .cloned()
                            .unwrap_or_default(),
                        r,
                    )
                })
                .collect();
            rows.sort_by(|a, b| {
                match (a.0.is_empty(), b.0.is_empty()) {
                    (true, false) => return std::cmp::Ordering::Greater,
                    (false, true) => return std::cmp::Ordering::Less,
                    _ => {}
                }
                let ord = match (a.0.parse::<f64>(), b.0.parse::<f64>()) {
                    (Ok(a), Ok(b)) => a.total_cmp(&b),
                    _ => a.0.to_lowercase().cmp(&b.0.to_lowercase()),
                };
                if descending { ord.reverse() } else { ord }
            });
            let positions: HashMap<_, _> = rows
                .into_iter()
                .enumerate()
                .map(|(offset, (_, row))| (row, first + offset as u32))
                .filter(|(from, to)| from != to)
                .collect();
            b.permute_rows(si, positions);
        });
    }
    fn fill(self, down: bool) {
        let range = self.range();
        let source = MergedRange {
            start: range.start,
            end: if down {
                (range.start.0, range.end.1)
            } else {
                (range.end.0, range.start.1)
            },
        };
        self.drag_fill(source, range);
    }
    // Only structural changes rebuild the grid. Ordinary filters toggle existing
    // rows. With merged cells the physical span depends on the visible axes.
    fn grid_shape(self) -> GridShape {
        let si = self.sheet.get();
        let window = self.window.get();
        self.book.with(|book| {
            let ranges: Vec<_> = book
                .snapshot
                .merged_cells
                .get(&si)
                .into_iter()
                .flatten()
                .copied()
                .filter(|range| range.overlaps(window))
                .collect();
            let sheet = book.content.fields(si);
            let mask = if ranges.is_empty() {
                None
            } else {
                let _ = self.calculation_epoch.get();
                book.filter_mask(si)
            };
            let rows: Vec<_> = (window.start.0..=window.end.0)
                .filter(|&r| {
                    !axis_hidden(sheet, false, r) && !mask.as_ref().is_some_and(|m| m.hidden(r))
                })
                .collect();
            let columns: Vec<_> = (window.start.1..=window.end.1)
                .filter(|&c| !axis_hidden(sheet, true, c))
                .collect();
            // Only rich cells need child widgets. Keep the normal label path for plain grids.
            let mut rich = Vec::new();
            for &row in &rows {
                for &col in &columns {
                    if book
                        .content
                        .records
                        .get(&(si, row, col))
                        .is_some_and(|v| v.get("text_runs").is_some())
                    {
                        rich.push((row, col));
                    }
                }
            }
            GridShape {
                rich,
                si,
                window,
                ranges,
                rows,
                columns,
            }
        })
    }

    fn filtered_out(self, si: usize, row: u32) -> bool {
        let _ = self.calculation_epoch.get();
        self.book
            .with(|book| book.filter_mask(si).is_some_and(|m| m.hidden(row)))
    }

    fn color_column(self, font: bool, input: &str) {
        if let Some(color) = ColorFilter::parse(font, input.trim()) {
            self.change_filter(FilterEdit::Set(FilterRule::Color(color)));
        } else {
            self.filter_error.revise(|s| {
                *s = if font {
                    "Enter a color such as #3366FF or auto in Column filter"
                } else {
                    "Enter a color such as #3366FF or none in Column filter"
                }
                .into()
            });
        }
    }

    fn date_column(self, input: &str) {
        let dates: Option<std::collections::BTreeSet<_>> =
            input.split(',').map(DateGroup::parse).collect();
        if let Some(dates) = dates {
            self.change_filter(FilterEdit::Set(FilterRule::Values {
                values: Default::default(),
                dates,
                blank: false,
            }))
        } else {
            self.filter_error.revise(|s| {
                *s = "Enter dates such as 2024, 2025-02 or 2026-03-01 09:30 in Column filter".into()
            });
        }
    }

    fn rank_column(self, top: bool, input: &str) {
        let text = input.trim();
        let percent = text.ends_with('%');
        let amount = text.strip_suffix('%').unwrap_or(text).trim().parse().ok();
        if let Some(rule) = amount.and_then(|n| FilterRule::rank(top, percent, n)) {
            self.change_filter(FilterEdit::Set(rule));
        } else {
            self.filter_error
                .revise(|s| *s = "Enter 1 to 500 items or 1% to 100% in Column filter".into());
        }
    }
    fn change_filter(self, edit: FilterEdit) {
        self.filter_error.revise(String::clear);
        if !self.finish_edit(false) {
            return;
        }
        let si = self.sheet.get();
        let col = self.active.get().1;
        let selection = self.range();
        let mut filter = self.book.with(|b| b.auto_filter(si));
        if let FilterEdit::Set(rule) = edit {
            if self.book.with(|b| {
                b.snapshot
                    .merged_cells
                    .get(&si)
                    .is_some_and(|v| !v.is_empty())
            }) {
                self.filter_error
                    .revise(|v| *v = "Unmerge cells before filtering rows".into());
                return;
            }
            let current = filter.get_or_insert_with(|| {
                let range = if selection.start.0 != selection.end.0 {
                    selection
                } else {
                    let end = self.book.with(|b| {
                        b.snapshot
                            .cells
                            .sheet(si)
                            .fold((0, col), |(r, c), ((_, row, column), _)| {
                                (r.max(row), c.max(column))
                            })
                    });
                    MergedRange { start: (0, 0), end }
                };
                AutoFilter {
                    range: range.into(),
                    columns: Default::default(),
                }
            });
            if !(current.range.start.col..=current.range.end.col).contains(&col) {
                self.filter_error
                    .revise(|v| *v = "Select a column inside the filter range".into());
                return;
            }
            current.columns.insert(col, rule);
        } else {
            let Some(current) = &mut filter else {
                return;
            };
            if matches!(edit, FilterEdit::ClearAll) {
                filter = None;
            } else {
                current.columns.remove(&col);
            }
        }
        let header = filter.as_ref().map(|f| f.range.start.row);
        self.metadata(|content, si, _| {
            let sheet = &mut content["sheets"][si];
            if let Some(filter) = filter {
                sheet["auto_filter"] = serde_json::json!(filter);
            } else {
                sheet.as_object_mut().unwrap().remove("auto_filter");
            }
        });
        // Do not leave the formula bar targeting a row the user just filtered out.
        if let Some(row) = header
            && self.book.with(|b| {
                !axis_hidden(b.content.fields(si), false, row)
                    && b.filter_mask(si)
                        .is_some_and(|mask| mask.hidden(self.active.get().0))
            })
        {
            self.activate((row, col));
        }
    }

    fn metadata(self, operation: impl FnOnce(&mut serde_json::Value, usize, MergedRange)) {
        let si = self.sheet.get();
        let range = MergedRange {
            start: self.anchor.get(),
            end: self.end.get(),
        }
        .normalized();
        self.book.revise(|b| {
            let mut content = b.layout_fields();
            b.content.attach(si, &mut content["sheets"][si], false);
            operation(&mut content, si, range);
            b.commit_structure(StructuralChange::new(b, content, None));
        });
    }
    fn rename_sheet(self, name: String) {
        let si = self.sheet.get();
        let old = self.book.with(|book| book.snapshot.sheets[si].clone());
        if name == old {
            return;
        }
        self.sheet_command(SheetEdit::Rename(name));
    }
    fn duplicate_sheet(self) {
        self.sheet_command(SheetEdit::Duplicate);
    }
    fn move_sheet(self, right: bool) {
        let from = self.sheet.get();
        let to = self.book.with(|book| {
            let visible = |i: &usize| book.content.visibility(*i).is_visible();
            if right {
                (from + 1..book.snapshot.sheets.len()).find(visible)
            } else {
                (0..from).rev().find(visible)
            }
        });
        if let Some(to) = to {
            self.sheet_command(SheetEdit::MoveTo(to));
        }
    }
    pub(super) fn row_column(self, column: bool, delete: bool) {
        let axis = if column {
            SheetAxis::Column
        } else {
            SheetAxis::Row
        };
        let (row, col) = self.active.get();
        let at = axis.index(row, col);
        let edit = if delete {
            AxisEdit::delete(axis, at, 1)
        } else {
            AxisEdit::insert(axis, at, 1)
        };
        self.sheet_command(SheetEdit::Axis(edit));
    }
    fn sheet_command(self, edit: SheetEdit) {
        self.sheet_command_at(self.sheet.get(), edit);
    }
    fn sheet_command_at(self, target: usize, edit: SheetEdit) {
        if !self.finish_edit(false) {
            return;
        }
        let reset = matches!(
            edit,
            SheetEdit::Add | SheetEdit::Duplicate | SheetEdit::Delete | SheetEdit::Visibility(_)
        );
        match self.book.revise(|book| book.edit_sheet(target, edit)) {
            Ok(index) => {
                self.sheet.revise(|v| *v = index);
                self.status.revise(String::clear);
                if reset {
                    self.activate((0, 0));
                } else {
                    self.read_active();
                }
            }
            Err(error) => self.status.revise(|v| *v = error),
        }
    }
}

fn action(label: &str, callback: impl FnMut() + 'static) -> Box<dyn Widget> {
    let caption = match label {
        "Bold" => "B",
        "Italic" => "I",
        "Underline" => "U",
        "Align left" => "⇤",
        "Align center" => "↔",
        "Align right" => "⇥",
        "Currency" => "$",
        "Percent" => "%",
        "Merge cells" => "Merge",
        "Unmerge cells" => "Unmerge",
        "Sort ascending" => "A↓Z",
        "Sort descending" => "Z↓A",
        "All borders" => "▦",
        "Clear borders" => "□",
        _ => label,
    };
    Box::new(
        sapid::button()
            .theme(crate::components::ui::theme())
            .variant(sapid::ButtonVariant::Secondary)
            .size(sapid::Size::Small)
            .class("toolbar-btn")
            .name(label.to_owned())
            .label(caption.to_owned())
            .on_press(callback),
    )
}
fn toolbar_action(
    label: &'static str,
    callback: impl FnMut() + Clone + 'static,
) -> sapid::OverflowItem {
    sapid::overflow_item(label.replace(' ', "-").to_ascii_lowercase())
        .content(move || action(label, callback.clone()))
}

fn control(
    name: &str,
    value: impl Into<Vary<String>>,
    callback: impl FnMut(String) + 'static,
) -> sapid::TextField {
    sapid::text_field()
        .theme(crate::components::ui::theme())
        .name(name.to_owned())
        .value(value)
        .on_value_change(callback)
}

#[derive(Clone, Copy)]
enum ClipboardCommand {
    Copy,
    Cut,
    Paste,
}

fn clipboard_command(
    weak: glory::ui::WeakScope,
    ed: Editor,
    command: ClipboardCommand,
) -> impl FnMut() + Clone {
    move || {
        let Some(scope) = weak.upgrade() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        match command {
            ClipboardCommand::Copy => clipboard_events::request_copy(&scope, ed, false),
            ClipboardCommand::Cut => clipboard_events::request_copy(&scope, ed, true),
            ClipboardCommand::Paste => clipboard_events::request_paste(&scope, ed),
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (scope, command);
            ed.status
                .revise(|value| *value = "System clipboard requires the browser".into());
        }
    }
}

fn format_control(
    scope: &Scope,
    ed: Editor,
    name: &str,
    default: &str,
    callback: impl FnMut(String) + 'static,
) -> impl Widget {
    let field = name.to_owned();
    let fallback = default.to_owned();
    let value = scope.bond(move || {
        let si = ed.sheet.get();
        let (r, c) = ed.active.get();
        ed.book.with(|b| {
            let style = b
                .snapshot
                .styles
                .get(&(si, r, c))
                .cloned()
                .unwrap_or_default();
            let value = match field.as_str() {
                "Font family" => style.font_family,
                "Font size" => style.font_size,
                "Text color (#rrggbb)" => style.text_color,
                "Fill color (#rrggbb)" => style.fill_color,
                "Number format" => style.number_format,
                "Column width" => ed.dimension(b.content.fields(si), true, c).to_string(),
                "Row height" => ed.dimension(b.content.fields(si), false, r).to_string(),
                _ => String::new(),
            };
            if value.is_empty() {
                fallback.clone()
            } else {
                value
            }
        })
    });
    col()
        .class(format!(
            "calc-format-field {}",
            match name {
                "Font size" => "font-size-field",
                "Font family" => "font-family-field",
                _ => "advanced-format-field",
            }
        ))
        .fill((
            text().class("toolbar-label").content(name.to_owned()),
            sapid::text_field()
                .theme(crate::components::ui::theme())
                .size(sapid::Size::Small)
                .name(name.to_owned())
                .value(value)
                .on_value_change(callback),
        ))
}

/// Browser workbook editor. Every mutation stays in application-owned Cages.
#[allow(non_snake_case)]
pub fn Calc(scope: Scope, auth: Cage<AuthState>, id: String) -> impl Widget {
    let ed = Editor {
        book: scope.cage(Book::default()),
        calculation_epoch: scope.cage(0),
        sheet: scope.cage(0),
        active: scope.cage((0, 0)),
        window: scope.cage(MergedRange::INITIAL_WINDOW),
        pending_focus: scope.cage(None),
        anchor: scope.cage((0, 0)),
        end: scope.cage((0, 0)),
        extra: scope.cage(Vec::new()),
        extend: scope.cage(false),
        additive: scope.cage(false),
        formula: scope.cage(String::new()),
        formula_draft: scope.cage(None),
        editing: scope.cage(None),
        fill_preview: scope.cage(None),
        resize_preview: scope.cage(None),
        filter_error: scope.cage(String::new()),
        status: scope.cage("Loading document…".to_owned()),
    };
    #[cfg(target_arch = "wasm32")]
    {
        pointer_events::install(&scope, ed);
        clipboard_events::install(&scope, ed);
        print::install(&scope, ed);
    }
    let loaded = scope.cage(false);
    let version = scope.cage(0i32);
    let remote_version = scope.cage(0i32);
    let submitted = Rc::new(RefCell::new(None::<serde_json::Value>));
    let title = scope.cage("Spreadsheet".to_owned());
    let connected = scope.cage(ConnectionState::Connecting);
    let collaborators = scope.cage(Vec::<String>::new());
    #[cfg(target_arch = "wasm32")]
    let session = scope.cage(None::<CollabHandle>);
    let token = auth.with(|a| a.token.clone().unwrap_or_default());
    #[cfg(target_arch = "wasm32")]
    let calculation =
        calculation_worker::Controller::install(&scope, ed, loaded, auth, token.clone());
    let request_id = id.clone();
    let load_token = token.clone();
    let _ = scope.spawn(async move {
        match api_get::<EditorDocument>(&format!("/documents/{request_id}"), &load_token).await {
            Ok(doc) => {
                title.revise(|v| *v = doc.name);
                if doc.version >= version.get()
                    && ed
                        .book
                        .with(|b| b.conflict.is_none() || doc.version > remote_version.get())
                {
                    ed.update_book(|book| {
                        book.apply_snapshot(doc.content);
                    });
                    if ed.book.with(|book| book.conflict.is_some()) {
                        remote_version.revise(|value| *value = doc.version);
                        ed.status.revise(|value| {
                            *value =
                                "Conflict: local edits preserved while loading server state.".into()
                        });
                    } else {
                        version.revise(|value| *value = doc.version);
                        ed.status.revise(|value| {
                            *value = if ed.book.with(|book| book.dirty) {
                                "Unsaved changes"
                            } else {
                                "Saved"
                            }
                            .into()
                        });
                    }
                }
                loaded.revise(|v| *v = true);
                record_file_open(doc.file_id, &load_token).await;
            }
            Err(error) => ed
                .status
                .revise(|v| *v = format!("Could not load document: {error}")),
        }
    });
    #[cfg(target_arch = "wasm32")]
    {
        let weak = scope.downgrade();
        let submitted = submitted.clone();
        let handle = connect_with_reconnect(
            id.clone(),
            token.clone(),
            move |message| {
                if weak.upgrade().is_none() {
                    return;
                }
                match message {
                    CollabMessage::DocumentState {
                        content,
                        version: server_version,
                    } => {
                        let server_version = i32::try_from(server_version).unwrap_or(i32::MAX);
                        if !ed.book.with(|book| {
                            book.accepts_version(
                                server_version,
                                version.get(),
                                remote_version.get(),
                            )
                        }) {
                            return;
                        }
                        let own_commit = submitted.borrow().as_ref() == Some(&content);
                        if own_commit {
                            ed.book.revise(|book| book.observe_commit(content, None));
                            version.revise(|value| *value = server_version);
                        } else {
                            ed.update_book(|book| {
                                book.apply_snapshot(content);
                            });
                            if ed.book.with(|book| book.conflict.is_some()) {
                                remote_version.revise(|value| *value = server_version);
                                ed.status.revise(|value|*value="Conflict: local edits preserved. Choose a version before saving.".into());
                            } else {
                                version.revise(|value| *value = server_version);
                                ed.status.revise(|value| {
                                    *value = if ed.book.with(|book| book.dirty) {
                                        "Unsaved changes"
                                    } else {
                                        "Saved"
                                    }
                                    .into()
                                });
                            }
                            loaded.revise(|value| *value = true);
                        }
                    }
                    CollabMessage::Participants { users } => collaborators.revise(|peers| {
                        *peers = users.into_iter().map(|peer| peer.user_id).collect()
                    }),
                    CollabMessage::UserJoined { user_id, .. } => collaborators.revise(|peers| {
                        if !peers.contains(&user_id) {
                            peers.push(user_id);
                        }
                    }),
                    CollabMessage::UserLeft { user_id } => {
                        collaborators.revise(|peers| peers.retain(|id| *id != user_id))
                    }
                    CollabMessage::Error { message } => ed.status.revise(|v| *v = message),
                    _ => {}
                }
            },
            {
                let weak = scope.downgrade();
                move |state| {
                    if weak.upgrade().is_some() {
                        if state != ConnectionState::Connected {
                            collaborators.revise(Vec::clear);
                        }
                        connected.revise(|v| *v = state)
                    }
                }
            },
        );
        session.revise(|v| *v = Some(handle.clone()));
        let _ = scope.on_cleanup(move || handle.close());
    }
    let timer = Rc::new(RefCell::new(None::<Timeout>));
    let saving = scope.cage(false);
    #[cfg(target_arch = "wasm32")]
    crate::pages::document_editor::guard_unsaved_navigation(&scope, move || {
        let (row, column) = ed.active.get();
        let cell = ed.editing.get().unwrap_or((ed.sheet.get(), row, column));
        saving.get()
            || ed.formula_draft.get().is_some()
            || ed.book.with(|book| {
                book.dirty
                    || (ed.editing.get().is_some()
                        && book
                            .snapshot
                            .cells
                            .get(&cell)
                            .map(String::as_str)
                            .unwrap_or("")
                            != ed.formula.get())
            })
    });
    let failed = scope.cage(false);
    // A request belongs to the exact local edit revision, including a draft
    // committed by the export button. Never drain it on an unrelated save.
    let pending_export = scope.cage(None::<(u64, &'static str, Option<uuid::Uuid>)>);
    #[cfg(target_arch = "wasm32")]
    let waiting_for_calculation = scope.cage(false);
    #[cfg(target_arch = "wasm32")]
    let calculation_progress = calculation.progress;
    let save: Rc<dyn Fn()> = Rc::new({
        let weak = scope.downgrade();
        let id = id.clone();
        let token = token.clone();
        let submitted = submitted.clone();
        move || {
            if !loaded.get()
                || saving.get()
                || !ed.book.with(|b| b.dirty)
                || ed.book.with(|b| b.conflict.is_some())
                || !auth.with(|state| state.token.as_deref() == Some(token.as_str()))
            {
                return;
            }
            let Some(scope) = weak.upgrade() else {
                return;
            };
            #[cfg(target_arch = "wasm32")]
            {
                if !ed
                    .book
                    .with(|book| book.calculation_allows_save(calculation_progress.get()))
                {
                    waiting_for_calculation.revise(|waiting| *waiting = true);
                    return;
                }
                if waiting_for_calculation.get_untracked() {
                    waiting_for_calculation.revise(|waiting| *waiting = false);
                }
            }
            let (content, revision) = ed.book.with(|b| (b.serialize(), b.revision));
            let id = id.clone();
            let token = token.clone();
            let weak = weak.clone();
            let expected_version = version.get();
            *submitted.borrow_mut() = Some(content.clone());
            failed.revise(|value| *value = false);
            saving.revise(|v| *v = true);
            ed.status.revise(|v| *v = "Saving…".into());
            let _ = scope.spawn(async move {
                let outcome = save_document(&id, &content, expected_version, &token).await;
                if weak.upgrade().is_none() {
                    return;
                }
                let outcome = if auth.with(|state| state.token.as_deref().unwrap_or_default() == token.as_str()) {
                    outcome
                } else {
                    DocumentSave::Unconfirmed
                };
                if !matches!(outcome, DocumentSave::Saved(_)) {
                    pending_export.revise(|request| *request = None);
                }
                let mut download = None;
                match outcome {
                    DocumentSave::Saved(next_version) => {
                        if next_version >= version.get() && ed.book.with(|book| book.conflict.is_none()) {
                            ed.book.revise(|book| book.observe_commit(content, Some(revision)));
                            version.revise(|value| *value = next_version);
                            ed.status.revise(|value| {
                                *value = if ed.book.with(|book| book.dirty) { "Unsaved changes" } else { "Saved" }.into();
                            });
                            if let Some((requested, format,sheet)) = pending_export.get()
                                && requested == revision {
                                download = Some((format, next_version,sheet));
                                pending_export.revise(|request| *request = None);
                            }
                        } else {
                            pending_export.revise(|request| *request = None);
                        }
                    }
                    DocumentSave::Changed(snapshot) => {
                        if ed.book.with(|book|book.accepts_version(snapshot.version,version.get(),remote_version.get())) {
                            ed.update_book(|book| {
                                book.apply_snapshot(snapshot.content);
                            });
                            if ed.book.with(|book| book.conflict.is_some()) {
                                remote_version.revise(|value| *value = snapshot.version);
                            } else {
                                version.revise(|value| *value = snapshot.version);
                            }
                        }
                        failed.revise(|value| *value = ed.book.with(|book| book.dirty));
                        ed.status.revise(|value| {
                            *value = ed.book.with(|book| {
                                if book.conflict.is_some() {
                                    "Conflict: local edits preserved. Choose a version before saving.".into()
                                } else if book.dirty {
                                    crate::i18n::t("editor.save_unconfirmed")
                                } else {
                                    "Saved".into()
                                }
                            });
                        });
                    }
                    DocumentSave::Unconfirmed => {
                        failed.revise(|value| *value = true);
                        ed.status.revise(|value| *value = crate::i18n::t("editor.save_unconfirmed"));
                    }
                    DocumentSave::Rejected { status, message } => {
                        let advanced = status == 409 && version.get() > expected_version
                            && ed.book.with(|book| book.conflict.is_none());
                        failed.revise(|value| *value = !advanced);
                        ed.status.revise(|value| {
                            *value = if advanced {
                                if ed.book.with(|book| book.dirty) {
                                    "Concurrent changes merged; saving latest edits.".into()
                                } else {
                                    "Saved".into()
                                }
                            } else {
                                format!("Save failed: {message}. Local changes retained; retry Save or reload.")
                            };
                        });
                    }
                }
                saving.revise(|v| *v = false);
                if let Some((format, confirmed,sheet)) = download
                    && let Err(error) = crate::state::export_sheet(&id, format, confirmed, &token,sheet).await
                    && weak.upgrade().is_some() {
                    ed.status.revise(|v| *v = error);
                }
            });
        }
    });
    #[cfg(target_arch = "wasm32")]
    scope.effect({
        let save = save.clone();
        move || {
            if !waiting_for_calculation.get() || saving.get() {
                return;
            }
            let progress = calculation_progress.get();
            let (valid, ready) = ed.book.with(|book| {
                (
                    book.dirty && book.conflict.is_none(),
                    book.calculation_allows_save(progress),
                )
            });
            if !valid || ready {
                waiting_for_calculation.revise(|waiting| *waiting = false);
                if valid {
                    save();
                }
            }
        }
    });
    #[cfg(target_arch = "wasm32")]
    cell_events::install(&scope, ed, save.clone());
    scope.effect({
        let timer = timer.clone();
        let save = save.clone();
        move || {
            let _revision = ed.book.with(|b| b.revision);
            let busy = saving.get();
            timer.borrow_mut().take();
            if loaded.get()
                && ed.book.with(|b| b.dirty && b.conflict.is_none())
                && !busy
                && !failed.get()
            {
                ed.status.revise(|v| *v = "Unsaved changes".into());
                let save = save.clone();
                *timer.borrow_mut() = Some(Timeout::new(1500, move || save()));
            }
        }
    });
    let _ = scope.on_cleanup({
        let timer = timer.clone();
        move || {
            timer.borrow_mut().take();
        }
    });
    let formula_node = scope.cage(None);
    let formula_reconcile = scope.cage(0_u64);
    scope.effect({
        let weak = scope.downgrade();
        move || {
            let node = formula_node.get();
            if formula_reconcile.get() == 0 {
                return;
            }
            if let (Some(scope), Some(node)) = (weak.upgrade(), node) {
                // Escape can restore the last rendered value within one host tick.
                // Reconcile the native draft after routing, even when the binding
                // sees equal values and therefore does not emit a value patch.
                if let Err(error) = scope.set_input_value(node, ed.formula.get_untracked()) {
                    scope.report_error(error);
                }
            }
        }
    });
    let address = scope.cage("A1".to_owned());
    scope.effect(move || {
        let range = ed.range();
        let active = ed.active.get();
        let value = if range.start == range.end {
            cell_ref(active.0, active.1)
        } else {
            format!(
                "{}:{}",
                cell_ref(range.start.0, range.start.1),
                cell_ref(range.end.0, range.end.1)
            )
        };
        address.revise(|v| *v = value);
    });
    let selection = scope.cage("A1:A1".to_owned());
    let sheet_name = scope.cage("Sheet1".to_owned());
    let last_sheet_name = scope.cage(None::<(usize, String)>);
    scope.effect(move || {
        let index = ed.sheet.get();
        let name = ed
            .book
            .with(|book| book.snapshot.sheets.get(index).cloned().unwrap_or_default());
        let current = (index, name);
        if last_sheet_name.get_untracked().as_ref() != Some(&current) {
            sheet_name.revise(|value| *value = current.1.clone());
            last_sheet_name.revise(|value| *value = Some(current));
        }
    });
    let find = scope.cage(String::new());
    let replace = scope.cage(String::new());
    let clipboard = scope.cage(String::new());
    let show_chart = scope.cage(false);
    let comments_open = scope.cage(false);
    let versions_open = scope.cage(false);
    let ai_open = scope.cage(false);
    let advanced_open = scope.cage(false);
    let clipboard_open = scope.cage(false);
    let find_open = scope.cage(false);
    let selection_open = scope.cage(false);
    let sheets_open = scope.cage(false);
    let metadata_name = scope.cage("Selection".to_owned());
    let threshold = scope.cage("0".to_owned());
    let filter_query = scope.cage(String::new());
    let save_edits: Rc<dyn Fn()> = {
        let save = save.clone();
        Rc::new(move || {
            if ed.finish_edit(false) {
                save();
            }
        })
    };
    let chrome: Vec<Box<dyn Widget>> = vec![
        Box::new(
            link()
                .target("/dashboard")
                .fill(text().content("← Dashboard")),
        ),
        Box::new(text().class("calc-document-name").content(title)),
        Box::new(text().class("save-status").content(ed.status)),
        Box::new(recovery::controls(&scope, auth, ed.status)),
        action("Save", {
            let save = save_edits.clone();
            move || save()
        }),
        Box::new(when(
            scope.bond(move || ed.book.with(|book| book.conflict.is_some())),
            {
                let scope = scope.clone();
                let save = save.clone();
                move || {
                    let save = save.clone();
                    let can_resolve = scope.bond(move || {
                        ed.book
                            .with(|b| b.conflict.as_ref().is_some_and(Native::valid_remote))
                    });
                    row().class("editor-conflict").fill((
                        text().content(scope.bond(move || {
                            ed.book.with(|b| {
                                b.conflict_location
                                    .clone()
                                    .unwrap_or_else(|| "Workbook conflict".into())
                            })
                        })),
                        sapid::button()
                            .theme(crate::components::ui::theme())
                            .label("Download both versions")
                            .on_press(move || {
                                if !ed.finish_edit(false) {
                                    return;
                                }
                                let result = ed
                                    .book
                                    .with(|b| b.recovery_json(version.get(), remote_version.get()))
                                    .and_then(|data| {
                                        crate::state::download_text_file(
                                            "calc-recovery.json",
                                            &data,
                                        )
                                    });
                                if let Err(error) = result {
                                    ed.status.revise(|s| *s = error);
                                }
                            }),
                        sapid::button()
                            .theme(crate::components::ui::theme())
                            .label("Use server version")
                            .enabled(can_resolve)
                            .on_press(move || {
                                let remote = ed.book.with(|book| book.conflict.clone());
                                if let Some(remote) = remote.filter(|_| can_resolve.get()) {
                                    ed.finish_edit(true);
                                    ed.update_book(|book| book.hydrate(remote));
                                    ed.read_active();
                                    version.revise(|value| *value = remote_version.get());
                                    failed.revise(|value| *value = false);
                                    ed.status.revise(|value| *value = "Saved".into());
                                }
                            }),
                        sapid::button()
                            .theme(crate::components::ui::theme())
                            .label("Keep my version")
                            .enabled(can_resolve)
                            .on_press(move || {
                                if !can_resolve.get() {
                                    return;
                                }
                                version.revise(|value| *value = remote_version.get());
                                ed.book.revise(|book| {
                                    book.conflict = None;
                                    book.conflict_location = None;
                                    book.changed();
                                });
                                failed.revise(|value| *value = false);
                                save();
                            }),
                    ))
                }
            },
        )),
        action("Comments", move || comments_open.revise(|v| *v = !*v)),
        action("Version history", move || {
            versions_open.revise(|v| *v = !*v)
        }),
        action("AI assist", move || ai_open.revise(|v| *v = !*v)),
        Box::new(text().content(scope.bond(move || format!("{:?}", connected.get())))),
        Box::new(text().content(
            scope.bond(move || collaborators.with(|v| format!("{} collaborators", v.len()))),
        )),
    ];
    #[cfg(target_arch = "wasm32")]
    let chrome = {
        use calculation_worker::Progress;

        let mut chrome = chrome;
        let progress = calculation.progress;
        chrome.push(Box::new(
            text()
                .class("calc-formula-status")
                .content(scope.bond(move || progress.get().1.message())),
        ));
        chrome.push(Box::new(when(
            scope.bond(move || progress.get().1 == Progress::Pending),
            {
                let calculation = calculation.clone();
                move || {
                    let calculation = calculation.clone();
                    action(&crate::i18n::t("calc.formula_cancel"), move || {
                        calculation.cancel()
                    })
                }
            },
        )));
        chrome.push(Box::new(when(
            scope.bond(move || progress.get().1.allows_raw_save()),
            move || {
                let calculation = calculation.clone();
                action(&crate::i18n::t("calc.formula_retry"), move || {
                    calculation.retry()
                })
            },
        )));
        chrome
    };
    let toolbar: Vec<sapid::OverflowItem> = vec![
        toolbar_action("Bold", move || ed.format(|s| s.bold = !s.bold)),
        toolbar_action("Italic", move || ed.format(|s| s.italic = !s.italic)),
        toolbar_action("Underline", move || {
            ed.format(|s| s.underline = !s.underline)
        }),
        toolbar_action("Align left", move || ed.format(|s| s.align = "left".into())),
        toolbar_action("Align center", move || {
            ed.format(|s| s.align = "center".into())
        }),
        toolbar_action("Align right", move || {
            ed.format(|s| s.align = "right".into())
        }),
        toolbar_action("Currency", move || {
            ed.format(|s| s.number_format = "currency".into())
        }),
        toolbar_action("Percent", move || {
            ed.format(|s| s.number_format = "percent".into())
        }),
        toolbar_action("Merge cells", move || ed.merge(false)),
        toolbar_action("Unmerge cells", move || ed.merge(true)),
        toolbar_action("Insert row", move || ed.row_column(false, false)),
        toolbar_action("Delete row", move || ed.row_column(false, true)),
        toolbar_action("Insert column", move || ed.row_column(true, false)),
        toolbar_action("Delete column", move || ed.row_column(true, true)),
        toolbar_action("Sort ascending", move || ed.sort(false)),
        toolbar_action("Sort descending", move || ed.sort(true)),
        toolbar_action("Fill down", move || ed.fill(true)),
        toolbar_action("Fill right", move || ed.fill(false)),
        toolbar_action("Clear cells", move || ed.clear_selection(true)),
        toolbar_action(
            "Copy selection",
            clipboard_command(scope.downgrade(), ed, ClipboardCommand::Copy),
        ),
        toolbar_action(
            "Cut selection",
            clipboard_command(scope.downgrade(), ed, ClipboardCommand::Cut),
        ),
        toolbar_action(
            "Paste selection",
            clipboard_command(scope.downgrade(), ed, ClipboardCommand::Paste),
        ),
        toolbar_action("Chart selection", move || {
            ed.metadata(|content, si, range| {
                let row = range.start.0.min(NUM_ROWS - 1 - 12);
                let col = (range.end.1 + 2).min(NUM_COLS - 1 - 8);
                append_array_entry(
                    &mut content["sheets"][si],
                    "charts",
                    serde_json::json!({
                        "id":uuid::Uuid::new_v4(),"title":"Chart","chart_type":"Bar",
                        "source":{"Selection":{"start":{"row":range.start.0,"col":range.start.1},"end":{"row":range.end.0,"col":range.end.1}}},
                        "anchor_start":{"row":row,"col":col},
                        "anchor_end":{"row":row+12,"col":col+8}
                    }),
                );
            });
            show_chart.revise(|v| *v = !*v);
        }),
        toolbar_action("All borders", move || {
            ed.format(|s| {
                s.border_details = serde_json::Value::Null;
                s.borders = CellBorders {
                    top: true,
                    right: true,
                    bottom: true,
                    left: true,
                }
            })
        }),
        toolbar_action("Clear borders", move || {
            ed.format(|s| {
                s.borders = CellBorders::default();
                s.border_details = serde_json::Value::Null;
            })
        }),
    ];
    let mut formats: Vec<Box<dyn Widget>> = vec![
        Box::new(format_control(&scope, ed, "Font size", "14", move |v| {
            if v.parse::<f64>().is_ok_and(f64::is_finite) {
                ed.format(|s| s.font_size = v.clone());
            }
        })),
        Box::new(format_control(
            &scope,
            ed,
            "Font family",
            "sans-serif",
            move |v| ed.format(|s| s.font_family = v.clone()),
        )),
        Box::new(format_control(
            &scope,
            ed,
            "Text color (#rrggbb)",
            "#172033",
            move |v| {
                if color(&v).is_some() {
                    ed.format(|s| s.text_color = v.clone());
                }
            },
        )),
        Box::new(format_control(
            &scope,
            ed,
            "Fill color (#rrggbb)",
            "#ffffff",
            move |v| {
                if color(&v).is_some() {
                    ed.format(|s| s.fill_color = v.clone());
                }
            },
        )),
        Box::new(format_control(
            &scope,
            ed,
            "Number format",
            "general",
            move |v| ed.format(|s| s.number_format = v.clone()),
        )),
        Box::new(format_control(
            &scope,
            ed,
            "Column width",
            "80",
            move |value| {
                let Some(width) = value
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && (24.0..=800.0).contains(v))
                else {
                    return;
                };
                let col = ed.active.get().1.to_string();
                ed.metadata(|content, si, _| {
                    if !content["sheets"][si]["column_widths"].is_object() {
                        content["sheets"][si]["column_widths"] = serde_json::json!({});
                    }
                    content["sheets"][si]["column_widths"][col] = serde_json::json!(width);
                });
            },
        )),
        Box::new(format_control(
            &scope,
            ed,
            "Row height",
            "24",
            move |value| {
                let Some(height) = value
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && (18.0..=400.0).contains(v))
                else {
                    return;
                };
                let row = ed.active.get().0.to_string();
                ed.metadata(|content, si, _| {
                    if !content["sheets"][si]["row_heights"].is_object() {
                        content["sheets"][si]["row_heights"] = serde_json::json!({});
                    }
                    content["sheets"][si]["row_heights"][row] = serde_json::json!(height);
                });
            },
        )),
    ];
    let extra_formats = formats.split_off(2);
    scope.effect(move || {
        if let Some((revision, _, _)) = pending_export.get()
            && ed
                .book
                .with(|book| book.conflict.is_some() || book.revision != revision)
        {
            pending_export.revise(|request| *request = None);
        }
    });
    let export: Vec<Box<dyn Widget>> = syntra_core::types::DocumentType::Calc
        .exports()
        .server
        .iter()
        .copied()
        .map(|format| {
            let id = id.clone();
            let token = token.clone();
            let weak = scope.downgrade();
            let save = save.clone();
            action(&format!("Export {format}"), move || {
                if !loaded.get()
                    || ed.book.with(|book| book.conflict.is_some())
                    || !auth.with(|state| state.token.as_deref() == Some(token.as_str()))
                    || !ed.finish_edit(false)
                {
                    return;
                }
                let sheet = if format == "csv" {
                    let Some(id) = ed
                        .book
                        .with(|b| b.snapshot.cells.ids().get(ed.sheet.get()).copied())
                    else {
                        return;
                    };
                    Some(id)
                } else {
                    None
                };
                if ed.book.with(|book| book.dirty) {
                    let revision = ed.book.with(|book| book.revision);
                    pending_export.revise(|request| *request = Some((revision, format, sheet)));
                    save();
                    return;
                }
                let Some(scope) = weak.upgrade() else {
                    return;
                };
                let id = id.clone();
                let token = token.clone();
                let confirmed = version.get();
                let _ = scope.spawn(async move {
                    if let Err(error) =
                        crate::state::export_sheet(&id, format, confirmed, &token, sheet).await
                    {
                        ed.status.revise(|v| *v = error);
                    }
                });
            })
        })
        .collect();
    let file_save = save_edits;
    let menu_bar = row().class("menubar calc-menubar").fill((
        sapid::dropdown_menu("calc-file")
            .theme(crate::components::ui::theme())
            .label(crate::i18n::t("menubar.file"))
            .item(
                sapid::menu_item("save")
                    .label(crate::i18n::t("menu.file.save"))
                    .on_activate(move || file_save()),
            )
            .item(
                sapid::menu_item("open")
                    .label(crate::i18n::t("menu.file.open"))
                    .on_activate(|| crate::components::ui::go("/files")),
            )
            .item(
                sapid::menu_item("print")
                    .label(crate::i18n::t("menu.file.print"))
                    .on_activate(move || {
                        #[cfg(target_arch = "wasm32")]
                        if ed.finish_edit(false)
                            && let Some(window) = web_sys::window()
                        {
                            let _ = window.print();
                        }
                    }),
            )
            .item(
                sapid::menu_item("close")
                    .label(crate::i18n::t("menu.file.close"))
                    .on_activate(|| crate::components::ui::go("/dashboard")),
            ),
        sapid::dropdown_menu("calc-edit")
            .theme(crate::components::ui::theme())
            .label(crate::i18n::t("menubar.edit"))
            .item(
                sapid::menu_item("undo")
                    .label(crate::i18n::t("menu.edit.undo"))
                    .on_activate(move || ed.history(false)),
            )
            .item(
                sapid::menu_item("redo")
                    .label(crate::i18n::t("menu.edit.redo"))
                    .on_activate(move || ed.history(true)),
            )
            .item(
                sapid::menu_item("copy")
                    .label(crate::i18n::t("menu.edit.copy"))
                    .on_activate(clipboard_command(
                        scope.downgrade(),
                        ed,
                        ClipboardCommand::Copy,
                    )),
            )
            .item(
                sapid::menu_item("cut")
                    .label(crate::i18n::t("menu.edit.cut"))
                    .on_activate(clipboard_command(
                        scope.downgrade(),
                        ed,
                        ClipboardCommand::Cut,
                    )),
            )
            .item(
                sapid::menu_item("paste")
                    .label(crate::i18n::t("menu.edit.paste"))
                    .on_activate(clipboard_command(
                        scope.downgrade(),
                        ed,
                        ClipboardCommand::Paste,
                    )),
            )
            .item(
                sapid::menu_item("clipboard")
                    .label("Clipboard")
                    .on_activate(move || clipboard_open.revise(|value| *value = !*value)),
            )
            .item(
                sapid::menu_item("find")
                    .label(crate::i18n::t("menu.edit.find"))
                    .on_activate(move || find_open.revise(|value| *value = !*value)),
            ),
        sapid::dropdown_menu("calc-view")
            .theme(crate::components::ui::theme())
            .label(crate::i18n::t("menubar.view"))
            .item(
                sapid::menu_item("selection-tools")
                    .label("Selection tools")
                    .on_activate(move || selection_open.revise(|value| *value = !*value)),
            )
            .item(
                sapid::menu_item("sheet-tools")
                    .label("Sheet tools")
                    .on_activate(move || sheets_open.revise(|value| *value = !*value)),
            )
            .item(
                sapid::menu_item("freeze-rows")
                    .label(crate::i18n::t("menu.view.freeze_rows"))
                    .on_activate(move || {
                        ed.metadata(|content, si, range| {
                            let frozen = content["sheets"][si]["frozen_rows"].as_u64().unwrap_or(0);
                            content["sheets"][si]["frozen_rows"] =
                                serde_json::json!(if frozen > 0 { 0 } else { range.start.0 + 1 });
                        })
                    }),
            )
            .item(
                sapid::menu_item("freeze-cols")
                    .label(crate::i18n::t("menu.view.freeze_cols"))
                    .on_activate(move || {
                        ed.metadata(|content, si, range| {
                            let frozen = content["sheets"][si]["frozen_cols"].as_u64().unwrap_or(0);
                            content["sheets"][si]["frozen_cols"] =
                                serde_json::json!(if frozen > 0 { 0 } else { range.start.1 + 1 });
                        })
                    }),
            ),
        sapid::dropdown_menu("calc-insert")
            .theme(crate::components::ui::theme())
            .label(crate::i18n::t("menubar.insert"))
            .item(
                sapid::menu_item("row")
                    .label(crate::i18n::t("menu.insert.row_above"))
                    .on_activate(move || ed.row_column(false, false)),
            )
            .item(
                sapid::menu_item("column")
                    .label(crate::i18n::t("menu.insert.col_left"))
                    .on_activate(move || ed.row_column(true, false)),
            )
            .item(
                sapid::menu_item("sheet")
                    .label(crate::i18n::t("menu.insert.sheet"))
                    .on_activate(move || {
                        ed.sheet_command(SheetEdit::Add);
                    }),
            ),
        sapid::dropdown_menu("calc-format")
            .theme(crate::components::ui::theme())
            .label(crate::i18n::t("menubar.format"))
            .item(
                sapid::menu_item("bold")
                    .label("Bold")
                    .on_activate(move || ed.format(|style| style.bold = !style.bold)),
            )
            .item(
                sapid::menu_item("italic")
                    .label("Italic")
                    .on_activate(move || ed.format(|style| style.italic = !style.italic)),
            )
            .item(
                sapid::menu_item("merge")
                    .label("Merge cells")
                    .on_activate(move || ed.merge(false)),
            )
            .item(
                sapid::menu_item("unmerge")
                    .label("Unmerge cells")
                    .on_activate(move || ed.merge(true)),
            ),
        sapid::dropdown_menu("calc-tools")
            .theme(crate::components::ui::theme())
            .label(crate::i18n::t("menubar.tools"))
            .item(
                sapid::menu_item("data")
                    .label("Data tools")
                    .on_activate(move || advanced_open.revise(|value| *value = !*value)),
            )
            .item(
                sapid::menu_item("comments")
                    .label("Comments")
                    .on_activate(move || comments_open.revise(|value| *value = !*value)),
            )
            .item(
                sapid::menu_item("history")
                    .label("Version history")
                    .on_activate(move || versions_open.revise(|value| *value = !*value)),
            )
            .item(
                sapid::menu_item("ai")
                    .label("AI assist")
                    .on_activate(move || ai_open.revise(|value| *value = !*value)),
            ),
    ));
    col().class("editor-layout calc-editor")
        .fill(crate::components::navbar::Navbar(scope.clone(),auth))
        .fill(row().class("editor-navbar").fill(chrome))
        .fill(menu_bar)
        .fill((
        row().class("calc-ribbon").fill((row().class("calc-format-toolbar").fill(formats),
        sapid::overflow_list("calc-toolbar")
            .theme(crate::components::ui::theme())
            .size(sapid::Size::Small)
            .class("calc-toolbar")
            .initial_visible(8)
            .gap(3.)
            .overflow_label("More tools")
            .items(toolbar))),
        row().class("metadata-toolbar").style(advanced_open.map(|open|Style::new().display(if *open { Display::Flex } else { Display::None }))).fill((
            row().class("calc-advanced-formats").fill(extra_formats),
            control("Named range name",metadata_name,move|v|metadata_name.revise(|s|*s=v)),
            sapid::button().theme(crate::components::ui::theme()).label("Define named range").on_press(move||{
                let name=metadata_name.get();if name.trim().is_empty(){return;}
                ed.metadata(|content,si,range|{
                    let sheet_id=content["sheets"][si]["id"].clone();
                    append_array_entry(content,"named_ranges",serde_json::json!({"name":name,"sheet_id":sheet_id,
                        "start":{"row":range.start.0,"col":range.start.1},"end":{"row":range.end.0,"col":range.end.1}}));
                });
            }),
            control("Conditional threshold",threshold,move|v|threshold.revise(|s|*s=v)),
            sapid::button().theme(crate::components::ui::theme()).label("Highlight greater than").on_press(move||{
                let Ok(limit)=threshold.get().parse::<f64>()else{return;};
                ed.metadata(|content,si,range|{
                    let format=style_to_json(&CellStyle{fill_color:"#fff3bf".into(),..Default::default()});
                    append_array_entry(&mut content["sheets"][si],"conditional_formats",serde_json::json!({
                        "range_start":{"row":range.start.0,"col":range.start.1},"range_end":{"row":range.end.0,"col":range.end.1},
                        "rule":{"GreaterThan":limit},"format":format
                    }));
                });
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Validate numbers only").on_press(move||ed.metadata(|content,si,range|{
                append_array_entry(&mut content["sheets"][si],"data_validations",serde_json::json!({
                    "range_start":{"row":range.start.0,"col":range.start.1},"range_end":{"row":range.end.0,"col":range.end.1},
                    "rule":{"DecimalBetween":[-1000000000000000.0,1000000000000000.0]},"error_message":"Enter a number"
                }));
            })),
            sapid::button().theme(crate::components::ui::theme()).label("Freeze rows").on_press(move||ed.metadata(|content,si,range|{
                let current=content["sheets"][si]["frozen_rows"].as_u64().unwrap_or(0);
                content["sheets"][si]["frozen_rows"]=serde_json::json!(if current>0{0}else{range.start.0+1});
            })),
            sapid::button().theme(crate::components::ui::theme()).label("Freeze columns").on_press(move||ed.metadata(|content,si,range|{
                let current=content["sheets"][si]["frozen_cols"].as_u64().unwrap_or(0);
                content["sheets"][si]["frozen_cols"]=serde_json::json!(if current>0{0}else{range.start.1+1});
            })),
            sapid::button().theme(crate::components::ui::theme()).label("Refresh pivot").on_press(move||{
                if !ed.finish_edit(false) { return; }
                let si = ed.sheet.get();
                let range = ed.range();
                match ed.book.revise(|book| book.refresh_pivots(si,range)) {
                    Ok(target) => {
                        ed.sheet.revise(|v| *v = target);
                        ed.activate((0,0));
                    }
                    Err(message) => ed.status.revise(|v| *v=message),
                }
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Pivot summary").on_press(move||{
                if !ed.finish_edit(false) { return; }
                let si = ed.sheet.get();
                let range = ed.range().normalized();
                match ed.book.revise(|book| book.add_pivot(si,range)) {
                    Ok(target) => {
                        ed.sheet.revise(|v| *v = target);
                        ed.activate((0,0));
                    }
                    Err(message) => ed.status.revise(|v| *v=crate::i18n::t(message)),
                }
            }),
        )),
        row().class("formula-bar").fill((
            control("Cell address or named range", address, move |v| {
                address.revise(|s| *s = v)
            }),
            sapid::button().theme(crate::components::ui::theme()).name("Go to cell").label("↵").on_press(move || {
                ed.go_to(&address.get());
            }),
            sapid::button().theme(crate::components::ui::theme())
                .class("formula-icon")
                .label("f(x)")
                .on_press({
                    let weak = scope.downgrade();
                    move || {
                        let formula = ed.formula.get();
                        if !formula.starts_with('=') {
                            ed.edit_formula(format!("={formula}"));
                        }
                        if let (Some(scope), Some(node)) = (weak.upgrade(), formula_node.get()) {
                            let _ = scope.action(glory::render::Action::Focus(node));
                        }
                    }
                }),
            input()
                .name("Formula")
                .class("calc-formula-input formula-input")
                .value(ed.formula)
                .node_ref(formula_node)
                .semantics(Some(Box::new(Semantics {
                    id: Some(SemanticId::new("calc-formula-input").expect("static id")),
                    ..Default::default()
                })))
                .on(EventKind::ValueChanged, move |event| {
                    if let glory::render::Event::ValueChanged { value, .. } = event {
                        ed.edit_formula(value);
                    }
                })
                .on(EventKind::Commit, move |event| {
                    if let glory::render::Event::Commit { value, .. } = event {
                        ed.commit(value);
                    }
                })
                .on(EventKind::Keyboard, move |event| {
                    if let glory::render::Event::Keyboard { command, .. } = event {
                        match command {
                            glory::render::KeyboardCommand::Submit => {
                                if ed.finish_edit(false) {
                                    ed.step(1,0,false);
                                }
                            }
                            glory::render::KeyboardCommand::Dismiss => {
                                ed.finish_edit(true);
                                ed.activate(ed.active.get());
                                formula_reconcile.revise(|revision| {
                                    *revision = revision.wrapping_add(1);
                                });
                            }
                            _ => {}
                        }
                    }
                }),
            sapid::button().theme(crate::components::ui::theme())
                .name("Apply formula").label("✓")
                .on_press(move || ed.apply_formula()),
        )),
        row().class("clipboard-toolbar").style(clipboard_open.map(|open|Style::new().display(if *open { Display::Flex } else { Display::None }))).fill((
            sapid::text_field().theme(crate::components::ui::theme()).name("Selection data (tab separated)").multiline(true).value(clipboard)
                .on_value_change(move|value|clipboard.revise(|v|*v=value)),
            sapid::button().theme(crate::components::ui::theme()).label("Load selection data").on_press(move||clipboard.revise(|v|*v=selection_text(ed))),
            sapid::button().theme(crate::components::ui::theme()).label("Paste selection data").on_press(move|| {
                #[cfg(target_arch = "wasm32")]
                clipboard_events::request_paste_text(ed, clipboard.get());
            }),
        )),
        col().style(selection_open.map(|open|Style::new().display(if *open { Display::Flex } else { Display::None })))
        .fill(row().class("selection-toolbar").fill((
            control("Selection range", selection, move |v| {
                selection.revise(|s| *s = v)
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Select range").on_press(move || {
                let value = selection.get();
                let mut parts = value.split(':');
                if let Some(a) = parts.next().and_then(parse_cell_ref) {
                    let z = parts.next().and_then(parse_cell_ref).unwrap_or(a);
                    ed.select_range(MergedRange {start:a,end:z});
                }
            }),
            sapid::checkbox().theme(crate::components::ui::theme())
                .label("Extend selection")
                .checked(ed.extend)
                .on_checked_change({
                    move |value| {
                        ed.extend.revise(|v| *v = value);
                    }
                }),
            sapid::checkbox().theme(crate::components::ui::theme()).label("Add cells to selection").checked(ed.additive)
                .on_checked_change(move|value|ed.additive.revise(|v|*v=value)),
            control("Column filter",filter_query,move|value| {
                ed.filter_error.revise(String::clear);
                filter_query.revise(|v|*v=value);
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Filter column").on_press(move||{
                let text = filter_query.get();
                ed.change_filter(if text.is_empty() {FilterEdit::ClearColumn} else {FilterEdit::Set(FilterRule::contains(&text))});
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Filter dates").on_press(move||ed.date_column(&filter_query.get())),
            sapid::button().theme(crate::components::ui::theme()).label("Filter fill").on_press(move||ed.color_column(false, &filter_query.get())),
            sapid::button().theme(crate::components::ui::theme()).label("Filter font").on_press(move||ed.color_column(true, &filter_query.get())),
            sapid::button().theme(crate::components::ui::theme()).label("Top N or %").on_press(move||ed.rank_column(true,&filter_query.get())),
            sapid::button().theme(crate::components::ui::theme()).label("Bottom N or %").on_press(move||ed.rank_column(false,&filter_query.get())),
            sapid::button().theme(crate::components::ui::theme()).label("Clear filter").on_press(move||{
                filter_query.revise(String::clear);
                ed.change_filter(FilterEdit::ClearAll);
            }),
        ))).fill(text().class("filter-error").content(ed.filter_error)),
        when(loaded, {
            let weak = scope.downgrade();
            move || {
                let weak = weak.clone();
                each(scope_bond(&weak, move || vec![ed.grid_shape()]))
                    .key(|shape| shape.clone())
                    .children(move |row| {
                        widget(move|scope| grid_context(scope,ed,row.value.get()).build(scope))
                    })
            }
        }),
        row().class("sheet-tabs").fill((
            each(
                scope.bond(move || {
                    ed.book.with(|b| {
                        b.snapshot
                            .sheets
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| b.content.visibility(*i).is_visible())
                            .map(|(i, n)| (i, n.clone()))
                            .collect::<Vec<_>>()
                    })
                }))
                .key(|(i, _)| *i)
                .children(move |row| {
                    let sheet = row.value;
                    let index = sheet.get().0;
                    sapid::button().theme(crate::components::ui::theme())
                        .variant(sapid::ButtonVariant::Secondary).size(sapid::Size::Small)
                        .class(ed.sheet.map(move |active|if *active==index { "sheet-tab active".to_string() } else { "sheet-tab".to_string() }))
                        .label(scope_label(sheet)).on_press(move || {
                        ed.sheet.revise(|v| *v = index);
                        ed.activate((0, 0));
                    })
                }),
            sapid::button().theme(crate::components::ui::theme()).name("Add sheet").label("+").class("sheet-tab-add").on_press(move || {
                ed.sheet_command(SheetEdit::Add);
            }),
            row().class("sheet-management").style(sheets_open.map(|open|Style::new().display(if *open { Display::Flex } else { Display::None }))).fill((
            sapid::button().theme(crate::components::ui::theme()).label("Duplicate sheet").on_press(move||ed.duplicate_sheet()),
            sapid::button().theme(crate::components::ui::theme()).label("Move sheet left").on_press(move||ed.move_sheet(false)),
            sapid::button().theme(crate::components::ui::theme()).label("Move sheet right").on_press(move||ed.move_sheet(true)),
            control("Sheet name", sheet_name, move |v| {
                sheet_name.revise(|n| *n = v)
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Rename sheet")
                .on_press(move || ed.rename_sheet(sheet_name.get())),
            sapid::button().theme(crate::components::ui::theme()).label("Hide sheet").on_press(move || {
                ed.sheet_command(SheetEdit::Visibility(SheetVisibility::Hidden));
            }),
            each(scope.bond(move || ed.book.with(|b| {
                b.snapshot.sheets.iter().enumerate()
                    .filter(|(i, _)| b.content.visibility(*i) == SheetVisibility::Hidden)
                    .map(|(i, name)| (i, format!("Unhide {name}")))
                    .collect::<Vec<_>>()
            }))).key(|(i,_)| *i).children(move |row| {
                let index = row.value.get().0;
                sapid::button().theme(crate::components::ui::theme()).label(scope_label(row.value))
                    .on_press(move || ed.sheet_command_at(index, SheetEdit::Visibility(SheetVisibility::Visible)))
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Delete sheet").on_press(move || {
                ed.sheet_command(SheetEdit::Delete);
            }),)),
        )),
        row().class("find-toolbar").style(find_open.map(|open|Style::new().display(if *open { Display::Flex } else { Display::None }))).fill((
            control("Find", find, move |v| find.revise(|s| *s = v)),
            control("Replace with", replace, move |v| replace.revise(|s| *s = v)),
            sapid::button().theme(crate::components::ui::theme()).label("Find next").on_press(move || {
                let query = find.get();
                if query.is_empty() {
                    return;
                }
                let si = ed.sheet.get();
                let active = ed.active.get();
                let found = ed.book.with(|b| {
                    b.snapshot.cells.sheet(si)
                        .filter(|(_, value)| value.contains(&query))
                        .map(|((_, row, col), _)| (row, col))
                        .min_by_key(|point| (*point <= active, *point))
                });
                if let Some(point) = found {
                    ed.activate(point);
                } else {
                    ed.status.revise(|v| *v = "No matches".into());
                }
            }),
            sapid::button().theme(crate::components::ui::theme()).label("Replace all").on_press(move || {
                let query = find.get();
                let replacement = replace.get();
                if !query.is_empty() {
                    ed.book.revise(|b| {
                        let keys: Vec<_> = b.snapshot.cells.sheet(ed.sheet.get())
                            .filter(|(_, v)| v.contains(&query)).map(|(k, _)| k).collect();
                        if keys.is_empty() { return; }
                        let replacements:Vec<_>=keys.iter().map(|key|b.snapshot.cells[key].replace(&query,&replacement)).collect();
                        if let Err(error)=b.validate_edits(keys.iter().copied().zip(replacements.iter().map(String::as_str))){
                            ed.status.revise(|s|*s=error);
                            return;
                        }
                        b.checkpoint_cells(keys.iter().copied());
                        for (key,value) in keys.into_iter().zip(replacements) {
                            b.snapshot.cells.insert(key,value);
                        }
                    });
                }
            }),
        )),
        when(show_chart, move || widget(move|scope|chart_view(scope,ed).build(scope))),
        group().fill((crate::components::comments_pane::CommentsPane(scope.clone(),auth,id.clone(),comments_open),
        crate::components::version_history::VersionHistory(scope.clone(),auth,id.clone(),versions_open, version),
        when(ai_open,{let id=id.clone();move||{let id=id.clone();widget(move|scope|crate::components::ai_assist::AiAssist(scope.clone(),auth,id.clone()).build(scope))}}),)),
        row().class("status-bar").fill((
            when(scope.bond(move || ed.book.with(|b| b.undo.notice.or(b.redo.notice).is_some())), move || {
                text().class("calc-history-notice").content(ed.book.map(|b| {
                    b.undo.notice.or(b.redo.notice).map(crate::i18n::t).unwrap_or_default()
                }))
            }),
            text().content(scope.bond(move || {
                let _ = ed.calculation_epoch.get();
                let (r, c) = ed.active.get();
                let si = ed.sheet.get();
                let selected = ed.selected();
                ed.book.with(|b| {
                    let values: Vec<_> = selected
                        .iter()
                        .filter_map(|(r, c)| {
                            b.numeric(si, *r, *c)
                        })
                        .collect();
                    let sum: f64 = values.iter().sum();
                    let avg = if values.is_empty() {
                        0.0
                    } else {
                        sum / values.len() as f64
                    };
                    format!(
                        "Cell: {} · Sum: {} · Average: {} · Count: {}",
                        cell_ref(r, c),
                        format_number_default(sum),
                        format_number_default(avg),
                        values.len()
                    )
                })
            })),
            row().fill(export),
        )),
    ))
}

fn scope_bond<T: 'static>(weak: &glory::ui::WeakScope, read: impl Fn() -> T + 'static) -> Bond<T> {
    weak.upgrade().expect("live workbook scope").bond(read)
}
fn scope_label(sheet: Cage<(usize, String)>) -> Vary<String> {
    // Each owns this Cage; read through its runtime owner for live tab renames.
    sheet.map(|(_, name)| name.clone()).into()
}

fn selection_text(ed: Editor) -> String {
    let si = ed.sheet.get();
    let range = MergedRange {
        start: ed.anchor.get(),
        end: ed.end.get(),
    }
    .normalized();
    ed.book.with(|b| {
        (range.start.0..=range.end.0)
            .map(|r| {
                (range.start.1..=range.end.1)
                    .map(|c| {
                        b.snapshot
                            .cells
                            .get(&(si, r, c))
                            .cloned()
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn color(value: &str) -> Option<Color> {
    let value = value.strip_prefix('#')?;
    if value.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(value, 16).ok()?;
    Some(Color((n >> 16) as u8, (n >> 8) as u8, n as u8, 255))
}
use syntra_doc_engine::calc::{SheetEdit, SheetVisibility, sheet_name_taken};
impl Book {
    fn layout_fields(&self) -> serde_json::Value {
        let mut root = self.content.metadata();
        root["sheets"] = serde_json::Value::Array(
            (0..self.snapshot.sheets.len())
                .map(|si| self.sheet_fields(si))
                .collect(),
        );
        root
    }
    fn commit_structure(&mut self, change: StructuralChange) -> bool {
        if !self
            .undo
            .structure(&mut self.snapshot, &mut self.content, change)
        {
            return false;
        }
        self.redo.clear();
        self.changed();
        true
    }
    // The engine validates and edits sheet geometry and references. The cell
    // store stays resident and applies the same coordinate transform in place.
    fn edit_sheet(&mut self, index: usize, edit: SheetEdit) -> Result<usize, String> {
        if let SheetEdit::MoveTo(to) = edit
            && self.content["sheets"]
                .as_array()
                .is_some_and(|a| a.len() == self.snapshot.sheets.len())
        {
            if index >= self.snapshot.sheets.len() || to >= self.snapshot.sheets.len() {
                return Err(crate::i18n::t("calc.invalid_sheet_edit"));
            }
            if index != to {
                let stamp = snapshot_merge::stamp(self, index, snapshot_merge::Op::Move(to));
                self.undo.move_sheet(
                    &mut self.snapshot,
                    Rc::make_mut(&mut self.content),
                    index,
                    to,
                    Some(stamp),
                );
                self.redo.clear();
                self.changed();
            }
            return Ok(to);
        }
        let (active, change) = self.prepare_structure(index, edit)?;
        if !self.commit_structure(change) {
            return Err(crate::i18n::t("calc.undo_budget"));
        }
        Ok(active)
    }

    fn prepare_structure(
        &self,
        index: usize,
        edit: SheetEdit,
    ) -> Result<(usize, StructuralChange), String> {
        use syntra_doc_engine::calc::{Sheet, Workbook};
        let mut content = if matches!(edit, SheetEdit::Axis(_)) {
            self.content.axis_metadata(index)
        } else {
            self.content.metadata()
        };
        let mut model = Workbook::new(String::new());
        model.sheets.clear();
        // Only hydrate geometry whose references can move. Never load image bytes or chart caches.
        let target = self.snapshot.cells.ids().get(index).copied();
        let delete = matches!(edit, SheetEdit::Delete);
        let affected = delete || matches!(edit, SheetEdit::Axis(_));
        let dependent = |id: &uuid::Uuid| {
            let target = target?;
            if !affected || *id == target {
                return None;
            }
            self.content.drawings.get(id).filter(|d| {
                d.chart_sheets.contains(&target) || (delete && d.chart_scopes.contains(&target))
            })
        };
        // Axis changes patch other validation references separately.
        for si in 0..self.snapshot.sheets.len() {
            if si != index
                && matches!(edit, SheetEdit::Axis(_))
                && self.content["sheets"].get(si).is_some()
            {
                let mut shell = Sheet::new(self.snapshot.sheets[si].clone());
                shell.id = self.snapshot.cells.ids()[si];
                if let Some(bundle) = dependent(&shell.id) {
                    shell.charts =
                        Vec::deserialize(&bundle.geometry["charts"]).map_err(|e| e.to_string())?;
                }
                model.sheets.push(shell);
                continue;
            }
            let mut fields = self.sheet_fields(si);
            if si == index && matches!(edit, SheetEdit::Axis(_) | SheetEdit::Duplicate) {
                self.content.attach(si, &mut fields, false);
            } else if let Some(bundle) = self.snapshot.cells.ids().get(si).and_then(dependent) {
                fields["charts"] = bundle.geometry["charts"].clone();
            }
            if fields.get("id").is_none() || fields.get("frozen_rows").is_none() {
                let mut defaults = serde_json::json!(Sheet::new(String::new()));
                defaults
                    .as_object_mut()
                    .unwrap()
                    .append(fields.as_object_mut().ok_or("invalid sheet")?);
                fields = defaults;
            }
            model
                .sheets
                .push(serde_json::from_value(fields).map_err(|e| e.to_string())?);
        }
        let axis = if let SheetEdit::Axis(axis) = &edit {
            if self
                .content
                .records
                .arrays(index)
                .any(|(point, a)| !a.permits(&point, *axis))
            {
                return Err("Cannot split an array formula".into());
            }
            let keys = self
                .snapshot
                .cells
                .sheet(index)
                .map(|(k, _)| k)
                .chain(self.snapshot.styles.sheet(index).map(|(k, _)| k))
                .map(|(_, r, c)| syntra_doc_engine::CellRef::new(r, c));
            if !axis.fits_cells(keys) {
                return Err(crate::i18n::t("editor.calc.insert_exceeds_bounds"));
            }
            Some((index, *axis))
        } else {
            None
        };
        let duplicate = matches!(edit, SheetEdit::Duplicate);
        let rename = matches!(edit, SheetEdit::Rename(_));
        if let Some(value) = content.get_mut("pivot_tables") {
            model.pivot_tables = serde_json::from_value(value.take()).map_err(|e| e.to_string())?;
        }
        if let Some(value) = content.get("named_ranges") {
            model.named_ranges = Vec::deserialize(value).map_err(|e| e.to_string())?;
        }
        let id = model.sheets.get(index).ok_or("missing active sheet")?.id;
        let ids = model.sheets.iter().map(|s| s.id).collect::<Vec<_>>();
        let active = model.edit_sheet(id, edit).map_err(|err| {
            use syntra_doc_engine::calc::SheetEditError::*;
            crate::i18n::t(match err {
                OutOfBounds => "editor.calc.insert_exceeds_bounds",
                PivotConflict => "calc.pivot_edit_conflict",
                InvalidName => "editor.calc.invalid_sheet_name",
                DuplicateName => "editor.calc.duplicate_sheet_name",
                MissingSheet | InvalidPosition => "calc.invalid_sheet_edit",
                LastSheet => "calc.last_visible_sheet",
            })
        })?;
        if duplicate {
            model.sheets[index].images.clear();
            model.sheets[index].charts.clear();
        }
        content["sheets"] = serde_json::Value::Array(
            model
                .sheets
                .iter()
                .enumerate()
                .map(|(si, s)| {
                    let mut fields = if axis.is_some()
                        && si != index
                        && self.content["sheets"].get(si).is_some()
                    {
                        serde_json::json!({"id":s.id,"name":s.name})
                    } else {
                        serde_json::json!(s)
                    };
                    if let Some(bundle) = dependent(&s.id) {
                        fields["charts"] = serde_json::json!(s.charts);
                        if let Some(images) = bundle.geometry.get("images") {
                            fields["images"] = images.clone();
                        }
                    }
                    fields
                })
                .collect(),
        );
        if content.get("pivot_tables").is_some() {
            content["pivot_tables"] = serde_json::json!(model.pivot_tables);
        }
        if (duplicate || delete) && content.get("named_ranges").is_some() {
            content["named_ranges"] = serde_json::json!(model.named_ranges);
        } else if let Some(names) = content
            .get_mut("named_ranges")
            .and_then(|n| n.as_array_mut())
        {
            for (raw, range) in names.iter_mut().zip(&model.named_ranges) {
                let before = raw.clone();
                merge_visible_delta(raw, &before, &serde_json::json!(range));
            }
        }
        let mut change = StructuralChange::new(self, content, axis);
        let positions: HashMap<_, _> = model
            .sheets
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id, i))
            .collect();
        change.targets = ids.iter().map(|id| positions.get(id).copied()).collect();
        if duplicate {
            change.duplicate(self, index, active);
        } else if rename || delete || axis.is_some() {
            if delete {
                change.mark_delete(self, index);
            }
            change.rewrite(self, index);
        }
        Ok((active, change))
    }
}

fn axis_hidden(sheet: &serde_json::Value, column: bool, index: u32) -> bool {
    sheet[if column {
        "hidden_columns"
    } else {
        "hidden_rows"
    }]
    .as_array()
    .is_some_and(|hidden| {
        hidden
            .binary_search_by_key(&u64::from(index), |v| v.as_u64().unwrap_or(u64::MAX))
            .is_ok()
    })
}

fn sheet_axis_size(sheet: &serde_json::Value, column: bool, index: u32) -> f64 {
    if axis_hidden(sheet, column, index) {
        return 0.;
    }
    let (key, default, maximum) = if column {
        (
            "column_widths",
            sheet["default_column_width"].as_f64().unwrap_or(80.0),
            2048.0,
        )
    } else {
        (
            "row_heights",
            sheet["default_row_height"].as_f64().unwrap_or(24.),
            400.0,
        )
    };
    sheet[key][index.to_string()]
        .as_f64()
        .filter(|value| value.is_finite())
        .unwrap_or(default)
        .clamp(24.0, maximum)
}

fn cell_style(style: &CellStyle) -> Style {
    let mut out = Style::new()
        .width(Length::Percent(100.0))
        .min_height(Length::Px(24.0));
    if style.bold {
        out = out.font_weight(700.0);
    }
    if let Some(value) = color(&style.text_color) {
        out = out.color(value);
    }
    if let Some(value) = style
        .font_size
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
    {
        out = out.font_size(value.clamp(6.0, 96.0) * 96. / 72.);
    }
    if !style.font_family.is_empty() {
        out = out.font_family(vec![Family::Named(style.font_family.clone())]);
    }
    out = out.white_space(if style.wrap_text.unwrap_or_default() {
        WhiteSpace::PreWrap
    } else {
        WhiteSpace::Pre
    });
    out = out.line_height(style.font_size.parse::<f64>().unwrap_or(11.) * 96. / 72. * 1.2);
    out
}
fn grid_context(scope: &Scope, ed: Editor, shape: GridShape) -> impl Widget {
    let mut menu = sapid::context_menu("calc-context")
        .theme(crate::components::ui::theme())
        .size(sapid::Size::Small)
        .name("Cell actions")
        .label("Cell actions")
        .target_name("Spreadsheet actions")
        .target(grid(scope, ed, shape));
    #[cfg(target_arch = "wasm32")]
    {
        for (key, label, cut) in [("copy", "Copy", false), ("cut", "Cut", true)] {
            let weak = scope.downgrade();
            menu = menu.item(sapid::menu_item(key).label(label).on_activate(move || {
                if let Some(scope) = weak.upgrade() {
                    clipboard_events::request_copy(&scope, ed, cut);
                }
            }));
        }
        let weak = scope.downgrade();
        menu = menu
            .item(
                sapid::menu_item("paste")
                    .label("Paste")
                    .on_activate(move || {
                        if let Some(scope) = weak.upgrade() {
                            clipboard_events::request_paste(&scope, ed);
                        }
                    }),
            )
            .separator("clipboard");
    }
    menu = menu
        .item(
            sapid::menu_item("undo")
                .label("Undo")
                .on_activate(move || ed.history(false)),
        )
        .item(
            sapid::menu_item("redo")
                .label("Redo")
                .on_activate(move || ed.history(true)),
        )
        .item(
            sapid::menu_item("clear")
                .label("Clear cells")
                .on_activate(move || {
                    ed.finish_edit(true);
                    ed.clear_selection(false);
                }),
        )
        .separator("structure")
        .item(
            sapid::menu_item("insert-row")
                .label("Insert row")
                .on_activate(move || ed.row_column(false, false)),
        )
        .item(
            sapid::menu_item("insert-column")
                .label("Insert column")
                .on_activate(move || ed.row_column(true, false)),
        )
        .item(
            sapid::menu_item("delete-row")
                .label("Delete row")
                .on_activate(move || ed.row_column(false, true)),
        )
        .item(
            sapid::menu_item("delete-column")
                .label("Delete column")
                .on_activate(move || ed.row_column(true, true)),
        );
    view().class("calc-grid-workspace").fill(menu)
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GridShape {
    rich: Vec<(u32, u32)>,
    si: usize,
    window: MergedRange,
    ranges: Vec<MergedRange>,
    rows: Vec<u32>,
    columns: Vec<u32>,
}

fn grid(scope: &Scope, ed: Editor, shape: GridShape) -> impl Widget {
    let GridShape {
        rich,
        si,
        window,
        ranges,
        rows,
        columns,
    } = shape;
    let mut head = sapid::table_row("head").cell(
        sapid::table_header_cell("corner")
            .class("corner-cell row-header")
            .content(move || {
                glory::ui::button()
                    .class("calc-grid-header calc-select-all")
                    .name("Select all cells")
                    .label("◢")
                    .on(EventKind::Activate, move |_| ed.select_range(window))
            }),
    );
    for &c in &columns {
        head = head.cell(
            sapid::table_header_cell(format!("h{c}"))
                .style(scope.bond(move || {
                    ed.book.with(|book| {
                        let sheet = book.content.fields(si);
                        let width = ed.dimension(sheet, true, c);
                        let mut style = Style::new()
                            .width(Length::Px(width))
                            .min_width(Length::Px(width));
                        if (c as u64) < sheet["frozen_cols"].as_u64().unwrap_or(0) {
                            style = style.position(Position::Sticky);
                            style = style.left(Length::Px(
                                80.0 + (window.start.1..c)
                                    .map(|prior| ed.dimension(sheet, true, prior))
                                    .sum::<f64>(),
                            ));
                        }
                        style
                    })
                }))
                .class("col-header")
                .content(move || {
                    group().fill((
                        glory::ui::button()
                            .class("calc-grid-header calc-column-header")
                            .name(format!("Select column {}", col_letter(c)))
                            .label(col_letter(c))
                            .on(EventKind::Activate, move |_| {
                                ed.select_range(MergedRange {
                                    start: (window.start.0, c),
                                    end: (window.end.0, c),
                                })
                            }),
                        glory::ui::button()
                            .class("calc-column-resize")
                            .name(format!("Resize column {}", col_letter(c)))
                            .label("")
                            .focus(glory::render::FocusMode::Programmatic),
                    ))
                }),
        );
    }
    let mut nodes = HashMap::new();
    let mut body = sapid::table_body();
    for &r in &rows {
        let mut row = sapid::table_row(format!("r{r}")).cell(
            sapid::table_row_header(format!("rh{r}"))
                .class("row-header")
                .style(scope.bond(move || {
                    ed.book.with(|book| {
                        let sheet = book.content.fields(si);
                        let mut style = Style::new();
                        if (r as u64) < sheet["frozen_rows"].as_u64().unwrap_or(0) {
                            let mask = book.filter_mask(si);
                            let preceding_height: f64 = (window.start.0..r)
                                .filter(|&prior| !mask.as_ref().is_some_and(|m| m.hidden(prior)))
                                .map(|prior| ed.dimension(sheet, false, prior))
                                .sum();
                            style = style.position(Position::Sticky);
                            style = style.top(Length::Px(24.0 + preceding_height));
                        }
                        style
                    })
                }))
                .content(move || {
                    group().fill((
                        glory::ui::button()
                            .class("calc-grid-header calc-row-header")
                            .name(format!("Select row {}", r + 1))
                            .label((r + 1).to_string())
                            .on(EventKind::Activate, move |_| {
                                ed.select_range(MergedRange {
                                    start: (r, window.start.1),
                                    end: (r, window.end.1),
                                })
                            }),
                        glory::ui::button()
                            .class("calc-row-resize")
                            .name(format!("Resize row {}", r + 1))
                            .label("")
                            .focus(glory::render::FocusMode::Programmatic),
                    ))
                }),
        );
        for &c in &columns {
            let merged = ranges
                .iter()
                .find(|range| range.contains((r, c)))
                .map(|range| {
                    let top = rows.partition_point(|&i| i < range.start.0);
                    let left = columns.partition_point(|&i| i < range.start.1);
                    (
                        MergedRange {
                            start: (rows[top], columns[left]),
                            end: (window.end.0.min(range.end.0), window.end.1.min(range.end.1)),
                        },
                        rows.partition_point(|&i| i <= range.end.0) - top,
                        columns.partition_point(|&i| i <= range.end.1) - left,
                    )
                });
            if merged.is_some_and(|(range, _, _)| range.start != (r, c)) {
                continue;
            }
            let spans = merged.map(|(_, height, width)| (height, width));
            let merged = merged.map(|(range, _, _)| range);
            let node = scope.cage(None);
            nodes.insert((r, c), node);
            let name = cell_ref(r, c);
            let has_runs = rich.binary_search(&(r, c)).is_ok();
            let cell_scope = scope.downgrade();
            let mut cell = sapid::table_cell(format!("c{c}"))
                .style(scope.bond(move || {
                    let _ = ed.calculation_epoch.get();
                    ed.book.with(|b| {
                        let sheet = b.content.fields(si);
                        let width = ed.dimension(sheet, true, c);
                        let height = ed.dimension(sheet, false, r);
                        let mut style = Style::new()
                            .width(Length::Px(width))
                            .min_width(Length::Px(width))
                            .height(Length::Px(height));
                        let base = b
                            .snapshot
                            .styles
                            .get(&(si, r, c))
                            .cloned()
                            .unwrap_or_default();
                        let effective = b
                            .conditional_style(si, r, c)
                            .map(|diff| merge_conditional_style(base.clone(), diff))
                            .unwrap_or(base);
                        if let Some(fill) = color(&effective.fill_color) {
                            style = style.background(fill);
                        }
                        if (r as u64) < sheet["frozen_rows"].as_u64().unwrap_or(0) {
                            style = style.position(Position::Sticky);
                            let mask = b.filter_mask(si);
                            let preceding_height: f64 = (window.start.0..r)
                                .filter(|&prior| !mask.as_ref().is_some_and(|m| m.hidden(prior)))
                                .map(|prior| ed.dimension(sheet, false, prior))
                                .sum();
                            style = style.top(Length::Px(24.0 + preceding_height));
                        }
                        if (c as u64) < sheet["frozen_cols"].as_u64().unwrap_or(0) {
                            style = style.position(Position::Sticky);
                            let preceding_width: f64 = (window.start.1..c)
                                .map(|prior| ed.dimension(sheet, true, prior))
                                .sum();
                            style = style.left(Length::Px(80.0 + preceding_width));
                        }
                        style
                    })
                }))
                .class(scope.bond(move || {
                    let active = ed.active.get() == (r, c);
                    let selected = in_selection((r, c), ed.anchor.get(), ed.end.get())
                        || ed.extra.with(|v| v.contains(&(r, c)));
                    let _ = ed.calculation_epoch.get();
                    let extra = ed.book.with(|b| {
                        let style = b
                            .snapshot
                            .styles
                            .get(&(si, r, c))
                            .cloned()
                            .unwrap_or_default();
                        let mut classes = format!(
                            "{}{}{}{}{}{}{}{}",
                            if style.bold { " cell-bold" } else { "" },
                            if style.italic { " cell-italic" } else { "" },
                            if style.underline {
                                " cell-underline"
                            } else {
                                ""
                            },
                            if style.borders.top { " border-t" } else { "" },
                            if style.borders.right { " border-r" } else { "" },
                            if style.borders.bottom {
                                " border-b"
                            } else {
                                ""
                            },
                            if style.borders.left { " border-l" } else { "" },
                            b.alignment_class((si, r, c), &style.align)
                        );
                        classes.push_str(if style.wrap_text.unwrap_or_default() {
                            " cell-wrap"
                        } else {
                            " cell-nowrap"
                        });
                        classes.push_str(match style.vertical_align.as_deref() {
                            Some("top") => " cell-valign-top",
                            Some("middle" | "center") => " cell-valign-middle",
                            _ => " cell-valign-bottom",
                        });
                        if style.borders.top
                            || style.borders.right
                            || style.borders.bottom
                            || style.borders.left
                        {
                            classes.push_str(" calc-custom-border");
                        }
                        classes
                    });
                    let range = ed.range();
                    let mut edges = String::new();
                    if selected {
                        if r == range.start.0 {
                            edges.push_str(" selection-top");
                        }
                        if r == range.end.0 {
                            edges.push_str(" selection-bottom");
                        }
                        if c == range.start.1 {
                            edges.push_str(" selection-left");
                        }
                        if c == range.end.1 {
                            edges.push_str(" selection-right");
                        }
                    }
                    if ed
                        .fill_preview
                        .get()
                        .is_some_and(|range| range.contains((r, c)))
                    {
                        edges.push_str(" calc-fill-preview");
                    }
                    format!(
                        "cell{}{}{}{}",
                        if active { " active" } else { "" },
                        if selected { " selected" } else { "" },
                        extra,
                        edges
                    )
                }))
                .content(move || {
                    let scope = cell_scope.upgrade().expect("live spreadsheet cell");
                    let value = scope.bond(move || {
                        let _ = ed.calculation_epoch.get();
                        ed.book.with(|b| {
                            let value = b.display(si, r, c);
                            let style = b
                                .snapshot
                                .styles
                                .get(&(si, r, c))
                                .cloned()
                                .unwrap_or_default();
                            syntra_doc_engine::calc::format_display_in_system(
                                &value,
                                &style.number_format,
                                b.content["metadata"]["date1904"] == true,
                            )
                            .text
                        })
                    });
                    let input_name = format!("Edit {name}");
                    let name = name.clone();
                    let handle_visible = scope.bond(move || {
                        let range = ed.range();
                        ed.extra.with(Vec::is_empty)
                            && ed.editing.get().is_none()
                            && range.end == (r, c)
                            && !ed.book.with(|b| {
                                b.snapshot.merged_cells.get(&si).is_some_and(|ranges| {
                                    ranges.iter().any(|merged| merged.overlaps(range))
                                })
                            })
                    });
                    let button_scope = scope.clone();
                    let content = when(
                        ed.editing.map(move |target| *target == Some((si, r, c))),
                        move || {
                            let input_name = input_name.clone();
                            widget(move |scope| {
                                let edit_node = scope.cage(None);
                                let weak = scope.downgrade();
                                scope.effect(move || {
                                    if let (Some(scope), Some(node)) =
                                        (weak.upgrade(), edit_node.get())
                                    {
                                        // Focus in the same host commit that mounts the input,
                                        // so fast typing never falls between two focus targets.
                                        let _ = scope.action(glory::render::Action::Focus(node));
                                        let end = ed.formula.get_untracked().encode_utf16().count();
                                        let _ = scope.set_input_selection(
                                            node,
                                            glory::render::TextSelection {
                                                start: end,
                                                end,
                                                ..Default::default()
                                            },
                                        );
                                    }
                                });
                                input()
                                    .name(input_name.clone())
                                    .node_ref(edit_node)
                                    .class("calc-cell-input")
                                    .value(ed.formula)
                                    .on(EventKind::ValueChanged, move |event| {
                                        if let glory::render::Event::ValueChanged { value, .. } =
                                            event
                                            && ed.editing.get() == Some((si, r, c))
                                        {
                                            ed.formula.revise(|v| *v = value);
                                        }
                                    })
                                    .on(EventKind::Commit, move |event| {
                                        if ed.editing.get() == Some((si, r, c))
                                            && let glory::render::Event::Commit { value, .. } =
                                                event
                                        {
                                            ed.formula.revise(|v| *v = value);
                                            ed.finish_edit(false);
                                        }
                                    })
                                    .build(scope)
                            })
                        },
                    )
                    .otherwise(move || {
                        let button = glory::ui::button();
                        let button = if has_runs {
                            button.fill(
                                each(button_scope.bond(move || {
                                    let display = value.get();
                                    let runs = ed.book.with(|b| b.text_runs((si, r, c)));
                                    if runs.is_empty() || !TextRun::valid(&display, &runs) {
                                        return vec![(0, display, None)];
                                    }
                                    TextRun::parts(&display, &runs)
                                        .enumerate()
                                        .map(|(i, (part, color))| (i, part.to_owned(), color.css()))
                                        .collect()
                                }))
                                .key(|(i, ..)| *i)
                                .children(|row| {
                                    text()
                                        .class("calc-text-run")
                                        .content(row.value.map(|v| v.1.clone()))
                                        .style(row.value.map(|v| {
                                            match v.2.as_deref().and_then(color) {
                                                Some(rgb) => Style::new().color(rgb),
                                                None => Style::new(),
                                            }
                                        }))
                                }),
                            )
                        } else {
                            button.label(value)
                        };
                        button
                            .name(name.clone())
                            .class("cell-button")
                            .node_ref(node)
                            .style(button_scope.bond(move || {
                                let _ = ed.calculation_epoch.get();
                                ed.book.with(|b| {
                                    let base = b
                                        .snapshot
                                        .styles
                                        .get(&(si, r, c))
                                        .cloned()
                                        .unwrap_or_default();
                                    let raw = b
                                        .snapshot
                                        .cells
                                        .get(&(si, r, c))
                                        .map(String::as_str)
                                        .unwrap_or("");
                                    let style = b
                                        .conditional_style(si, r, c)
                                        .map(|differential| {
                                            merge_conditional_style(base.clone(), differential)
                                        })
                                        .unwrap_or(base);
                                    let mut result = cell_style(&style);
                                    if let Some(formatted_color) =
                                        syntra_doc_engine::calc::format_display_value(
                                            raw,
                                            &style.number_format,
                                        )
                                        .color
                                        .and_then(|v| color(&v))
                                    {
                                        result = result.color(formatted_color);
                                    }
                                    result
                                })
                            }))
                            .on(EventKind::Activate, move |_| {
                                ed.select_point((r, c), false, false)
                            })
                    });
                    group().fill((
                        content,
                        image()
                            .class("calc-cell-border")
                            .alt("")
                            .source(scope.bond(move || {
                                ed.book.with(|book| {
                                    let mut style = book
                                        .snapshot
                                        .styles
                                        .get(&(si, r, c))
                                        .cloned()
                                        .unwrap_or_default();
                                    if let Some(range) = merged {
                                        use syntra_doc_engine::calc::{
                                            CellBorders as NativeBorders, CellRef,
                                            MergedRange as NativeRange, merged_cell_borders,
                                        };
                                        let native = NativeRange {
                                            start: CellRef::new(range.start.0, range.start.1),
                                            end: CellRef::new(range.end.0, range.end.1),
                                        };
                                        let border = serde_json::from_value::<NativeBorders>(
                                            style_to_value(&style)["borders"].clone(),
                                        )
                                        .unwrap_or_default();
                                        let edges =
                                            merged_cell_borders(&native, border, |row, col| {
                                                book.snapshot.styles.get(&(si, row, col)).and_then(
                                                    |style| {
                                                        serde_json::from_value::<NativeBorders>(
                                                            style_to_value(style)["borders"]
                                                                .clone(),
                                                        )
                                                        .ok()
                                                    },
                                                )
                                            });
                                        style.border_details = serde_json::to_value(&edges)
                                            .unwrap_or(serde_json::Value::Null);
                                        style.borders = CellBorders {
                                            top: edges.top.is_some(),
                                            right: edges.right.is_some(),
                                            bottom: edges.bottom.is_some(),
                                            left: edges.left.is_some(),
                                        };
                                    }
                                    let sheet = book.content.fields(si);
                                    let width = merged
                                        .map(|m| {
                                            (m.start.1..=m.end.1)
                                                .map(|c| ed.dimension(sheet, true, c))
                                                .sum()
                                        })
                                        .unwrap_or_else(|| ed.dimension(sheet, true, c));
                                    let height = merged
                                        .map(|m| {
                                            (m.start.0..=m.end.0)
                                                .map(|r| ed.dimension(sheet, false, r))
                                                .sum()
                                        })
                                        .unwrap_or_else(|| ed.dimension(sheet, false, r));
                                    cell_border_image(&style, width, height)
                                })
                            })),
                        when(handle_visible, || {
                            glory::ui::button()
                                .name("Drag to fill")
                                .label("+")
                                .class("calc-fill-handle")
                                .focus(glory::render::FocusMode::Programmatic)
                        }),
                    ))
                });
            if let Some((height, width)) = spans {
                cell = cell.row_span(height as u16).column_span(width as u16);
            }
            row = row.cell(cell);
        }
        if ranges.is_empty() {
            row = row.class(scope.bond(move || {
                if ed.filtered_out(si, r) {
                    "calc-filtered-row".to_owned()
                } else {
                    String::new()
                }
            }));
        }
        body = body.row(row);
    }
    let nodes = Rc::new(nodes);
    let focus_nodes = nodes.clone();
    let focus_scope = scope.downgrade();
    scope.effect(move || {
        if let Some(point) = ed.pending_focus.get()
            && let Some(node) = focus_nodes.get(&point).and_then(|node| node.get())
            && let Some(scope) = focus_scope.upgrade()
        {
            ed.pending_focus.revise(|v| *v = None);
            let _ = scope.action(glory::render::Action::Focus(node));
        }
    });
    let weak = scope.downgrade();
    view()
        .role(Role::Grid)
        .semantics(Some(Box::new(Semantics {
            grid_navigation: Some(glory::render::Direction::Ltr),
            grid_multiple: true,
            ..Default::default()
        })))
        .on(EventKind::GridNavigate, move |event| {
            if let glory::render::Event::GridNavigate { command, .. } = event {
                let (r, c) = ed.active.get();
                let step = match command {
                    GridCommand::Left => Some((0, -1)),
                    GridCommand::Right => Some((0, 1)),
                    GridCommand::Up => Some((-1, 0)),
                    GridCommand::Down => Some((1, 0)),
                    _ => None,
                };
                let target = match command {
                    GridCommand::Left => (r, c.saturating_sub(1)),
                    GridCommand::Right => (r, (c + 1).min(NUM_COLS - 1)),
                    GridCommand::Up => (r.saturating_sub(1), c),
                    GridCommand::Down => ((r + 1).min(NUM_ROWS - 1), c),
                    GridCommand::FirstInRow => (r, 0),
                    GridCommand::LastInRow => (r, NUM_COLS - 1),
                    GridCommand::PreviousPage => (r.saturating_sub(10), c),
                    GridCommand::NextPage => ((r + 10).min(NUM_ROWS - 1), c),
                    GridCommand::PreviousLargePage => (0, c),
                    GridCommand::NextLargePage => (NUM_ROWS - 1, c),
                };
                if let Some((dr, dc)) = step {
                    ed.step(dr, dc, false);
                } else {
                    ed.activate(target);
                }
                if let (Some(scope), Some(node)) = (
                    weak.upgrade(),
                    nodes.get(&ed.active.get()).and_then(|n| n.get()),
                ) {
                    let _ = scope.action(glory::render::Action::Focus(node));
                }
            }
        })
        .class("sheet-scroll spreadsheet")
        .style(Style::new().overflow_x(Overflow::Auto))
        .fill(
            view().class("calc-sheet-surface").fill((
                sapid::table("workbook")
                    .theme(crate::components::ui::theme())
                    .class("sheet-grid")
                    .style(scope.bond(move || {
                        ed.book.with(|book| {
                            let sheet = book.content.fields(si);
                            let width: f64 = 80.0
                                + (window.start.1..=window.end.1)
                                    .map(|column| ed.dimension(sheet, true, column))
                                    .sum::<f64>();
                            Style::new().width(Length::Px(width))
                        })
                    }))
                    .name("Spreadsheet")
                    .bordered(true)
                    .head(sapid::table_head().row(head))
                    .body(body),
                image()
                    .class("calc-sheet-drawings")
                    .alt("Worksheet drawings")
                    .source(scope.bond(move || {
                        let _ = ed.calculation_epoch.get();
                        ed.book.with(|book| sheet_drawing_image(book, si, window))
                    })),
            )),
        )
}
fn svg_image(svg: String) -> String {
    use base64::Engine;
    format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg)
    )
}
fn svg_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn cell_border_image(style: &CellStyle, width: f64, height: f64) -> String {
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
    );
    for (edge, enabled) in [
        ("top", style.borders.top),
        ("right", style.borders.right),
        ("bottom", style.borders.bottom),
        ("left", style.borders.left),
    ] {
        if !enabled {
            continue;
        }
        let border = &style.border_details[edge];
        let stroke = border["color"]
            .as_str()
            .filter(|v| color(v).is_some())
            .unwrap_or("#000000");
        let kind = border["style"].as_str().unwrap_or("Thin");
        let weight = match kind {
            "Medium" => 2.7,
            "Thick" => 4.,
            "Double" => 4.,
            _ => 1.3,
        };
        let inset = weight / 2.;
        let (x1, y1, x2, y2) = match edge {
            "top" => (0., inset, width, inset),
            "bottom" => (0., height - inset, width, height - inset),
            "left" => (inset, 0., inset, height),
            _ => (width - inset, 0., width - inset, height),
        };
        let dash = match kind {
            "Dashed" => " stroke-dasharray=\"6 4\"",
            "Dotted" => " stroke-dasharray=\"1.5 2.5\"",
            _ => "",
        };
        svg.push_str(&format!(
            "<path d=\"M{x1} {y1}L{x2} {y2}\" stroke=\"{stroke}\" stroke-width=\"{weight}\"{dash}/>"
        ));
        if kind == "Double" {
            svg.push_str(&format!(
                "<path d=\"M{x1} {y1}L{x2} {y2}\" stroke=\"white\" stroke-width=\"1.3\"/>"
            ));
        }
    }
    svg.push_str("</svg>");
    svg_image(svg)
}
fn sheet_drawing_image(book: &Book, si: usize, window: MergedRange) -> String {
    use serde::Deserialize;
    use syntra_doc_engine::calc::{MAX_SHEET_DRAWINGS, Sheet};
    if book.content.drawing(si).is_none() {
        return svg_image("<svg xmlns=\"http://www.w3.org/2000/svg\"/>".into());
    }
    let mut raw = book.sheet_fields(si);
    book.content.attach(si, &mut raw, true);
    // Only geometry and drawings are needed here. The live cell values are in
    // the editor's revision-scoped cache, including changes not yet saved.
    let fields = raw
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| key.as_str() != "cells")
        .map(|(key, value)| (key.as_str(), value));
    let Ok(sheet) = Sheet::deserialize(serde::de::value::MapDeserializer::new(fields)) else {
        return svg_image("<svg xmlns=\"http://www.w3.org/2000/svg\"/>".into());
    };
    let layout = sheet.drawing_layout_with_filter(book.filter_mask(si).unwrap_or_default());
    let x = layout.column_offset(window.start.1);
    let y = layout.row_offset(window.start.0);
    let width = layout.column_offset(window.end.1 + 1) - x;
    let height = layout.row_offset(window.end.0 + 1) - y;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{x} {y} {width} {height}">"#
    );
    for (i, picture) in sheet.images.iter().take(MAX_SHEET_DRAWINGS).enumerate() {
        if ![
            "data:image/png;base64,",
            "data:image/jpeg;base64,",
            "data:image/gif;base64,",
        ]
        .iter()
        .any(|prefix| picture.data_url.starts_with(prefix))
        {
            continue;
        }
        let (x, y, w, h) = layout.drawing_bounds(&picture.anchor_start, &picture.drawing);
        let [left, top, right, bottom] = picture.crop.map(|v| f64::from(v).clamp(0., 0.99));
        let iw = w / (1. - left - right).max(0.01);
        let ih = h / (1. - top - bottom).max(0.01);
        let rotation = if picture.rotation.is_finite() {
            f64::from(picture.rotation)
        } else {
            0.
        };
        svg.push_str(&format!("<title>{}</title><defs><clipPath id=\"picture{i}\"><rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"/></clipPath></defs><g transform=\"rotate({rotation} {} {})\"><g clip-path=\"url(#picture{i})\"><image href=\"{}\" x=\"{}\" y=\"{}\" width=\"{iw}\" height=\"{ih}\" preserveAspectRatio=\"none\"/></g></g>",svg_escape(&picture.name),x+w/2.,y+h/2.,svg_escape(&picture.data_url),x-iw*left,y-ih*top));
    }
    for chart in sheet
        .charts
        .iter()
        .take(MAX_SHEET_DRAWINGS.saturating_sub(sheet.images.len().min(MAX_SHEET_DRAWINGS)))
    {
        let (x, y, w, h) = layout.chart_bounds(chart);
        let Some(data) = worksheet_chart_data(book, si, chart) else {
            continue;
        };
        svg.push_str(&format!("<rect class=\"worksheet-chart-background\" x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"#FFFFFF\"/>"));
        svg.push_str(&syntra_doc_engine::chart_render::render_chart_svg(
            &serde_json::json!({"chart_type":chart.chart_type,"data":data,"title":chart.title}),
            x,
            y,
            w,
            h,
        ));
    }
    svg.push_str("</svg>");
    svg_image(svg)
}

fn worksheet_chart_data(
    book: &Book,
    si: usize,
    chart: &syntra_doc_engine::calc::SheetChart,
) -> Option<syntra_doc_engine::slides::ChartData> {
    book.ensure_calculated();
    let cache = book.calculation.borrow();
    let values = &cache.as_ref().expect("calculated").values;
    let pending_source = std::cell::Cell::new(false);
    let data = chart
        .data_with(
            book.content["metadata"]["date1904"] == true,
            100_000,
            |scope, name| book.content.chart_name(scope, name),
            |id| match id {
                Some(id) => book.snapshot.cells.ids().iter().position(|i| *i == id),
                None => Some(si),
            },
            |owner, r, c| {
                let key = (owner, r, c);
                let value = values.get(&key);
                if value.is_none()
                    && book
                        .snapshot
                        .cells
                        .get(&key)
                        .is_some_and(|s| s.starts_with('='))
                {
                    pending_source.set(true);
                }
                value.map(|value| {
                    (
                        value,
                        book.snapshot
                            .styles
                            .get(&key)
                            .map(|style| style.number_format.as_str()),
                    )
                })
            },
        )
        .ok()?
        .data;
    // A pending/cancelled worker has supplied no value for this binding yet.
    // Literal/cache-only charts never depend on those bindings and stay visible.
    (!pending_source.get()).then_some(data)
}
fn chart_view(scope: &Scope, ed: Editor) -> impl Widget {
    let theme = crate::components::ui::theme();
    let config = kartis::ChartConfig {
        title: "Selection chart".into(),
        theme: kartis::Theme {
            colors: theme.series.to_vec(),
            background: theme.surface,
            text: theme.foreground,
            grid: theme.border,
            ..Default::default()
        },
        ..Default::default()
    };
    let scene = scope.bond(move || {
        let range = MergedRange {
            start: ed.anchor.get(),
            end: ed.end.get(),
        }
        .normalized();
        let si = ed.sheet.get();
        let _ = ed.calculation_epoch.get();
        ed.book.with(|b| {
            let (categories, values): (Vec<_>, Vec<_>) = (range.start.0..=range.end.0)
                .take(128)
                .map(|r| {
                    let label = b.display(si, r, range.start.1);
                    // Kartis uses the category label as its ID. Include the row
                    // so repeated cell contents still produce distinct bars.
                    let row = (r + 1).to_string();
                    let label = if label.trim().is_empty() {
                        row
                    } else {
                        format!("{row}: {label}")
                    };
                    let label: String = label
                        .replace(['\n', '\r', '\0'], " ")
                        .chars()
                        .scan(0usize, |bytes, ch| {
                            *bytes += ch.len_utf8();
                            (*bytes <= 256).then_some(ch)
                        })
                        .collect();
                    let value = b
                        .numeric(si, r, range.end.1)
                        .filter(|value| value.is_finite() && value.abs() <= 1_000_000_000_000.);
                    (label, value)
                })
                .unzip();
            kartis::bar(
                &config,
                &categories,
                &[kartis::BarSeries::new("Values", values)],
                &Default::default(),
            )
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "Could not lay out the selection chart");
                config.scene().expect("valid selection chart configuration")
            })
        })
    });
    kartis::chart(scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_sheet_keeps_ids_stable_and_uses_an_available_name() {
        let mut book = Book::default();
        book.snapshot.sheets = vec!["Sheet1".into(), "sheet3".into()];
        let index = book.edit_sheet(0, SheetEdit::Add).unwrap();
        assert_eq!(index, 2);
        assert_eq!(book.snapshot.sheets[index], "Sheet4");
        let ids = book.serialize()["sheets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sheet| sheet["id"].clone())
            .collect::<Vec<_>>();
        assert!(ids.iter().all(|id| {
            id.as_str()
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        }));
        book.snapshot
            .cells
            .insert((index, 0, 0), "New value".into());
        let after = book.serialize()["sheets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sheet| sheet["id"].clone())
            .collect::<Vec<_>>();
        assert_eq!(ids, after);
        assert_eq!(book.undo.entries.len(), 1);
        assert!(book.dirty);
    }

    #[test]
    fn frozen_dimensions_follow_resized_axes_and_clamp_invalid_sizes() {
        let sheet = serde_json::json!({"column_widths":{"0":125,"1":64,"2":-4},"row_heights":{"0":47,"1":29,"2":8}});
        let left = 80.0
            + (0..2)
                .map(|column| sheet_axis_size(&sheet, true, column))
                .sum::<f64>();
        let top = 24.0
            + (0..2)
                .map(|row| sheet_axis_size(&sheet, false, row))
                .sum::<f64>();
        assert_eq!(left, 269.0);
        assert_eq!(top, 100.0);
        assert_eq!(sheet_axis_size(&sheet, true, 2), 24.0);
        assert_eq!(sheet_axis_size(&sheet, false, 2), 24.0);
        assert_eq!(sheet_axis_size(&sheet, true, 3), 80.0);
        assert_eq!(sheet_axis_size(&sheet, false, 3), 24.0);
    }

    #[test]
    fn workbook_save_preserves_ids_metadata_and_format_only_cells() {
        let mut book = Book::default();
        book.hydrate(serde_json::json!({
            "name":"Budget", "named_ranges":[{"name":"Revenue"}],
            "sheets":[{"id":"stable-sheet", "name":"Sheet1", "cells":[],
                "column_widths":{"0":180}, "frozen_rows":2,
                "conditional_formats":[{"rule":"IsEmpty"}], "charts":[{"title":"Sales"}]}]
        }));
        book.snapshot.cells.insert((0, 0, 0), "=SUM(A2:A3)".into());
        book.snapshot.styles.insert(
            (0, 3, 2),
            CellStyle {
                bold: true,
                ..Default::default()
            },
        );
        let output = book.serialize();
        assert_eq!(output["sheets"][0]["id"], "stable-sheet");
        assert_eq!(output["sheets"][0]["column_widths"]["0"], 180);
        assert_eq!(output["sheets"][0]["frozen_rows"], 2);
        assert_eq!(output["sheets"][0]["charts"][0]["title"], "Sales");
        assert_eq!(output["named_ranges"][0]["name"], "Revenue");
        let (_, cells, styles, _) = hydrate_workbook(&Native::from_doc(output));
        assert_eq!(cells[&(0, 0, 0)], "=SUM(A2:A3)");
        assert!(styles[&(0, 3, 2)].bold);
    }

    #[test]
    fn merged_workbook_grid_mounts_through_semantic_controls() {
        let app = App::memory();
        app.mount(widget(move |scope| {
            let mut book = Book::default();
            book.snapshot.cells.insert((0, 0, 0), "=SUM(A2:A3)".into());
            book.snapshot.merged_cells.insert(
                0,
                vec![MergedRange {
                    start: (0, 0),
                    end: (1, 1),
                }],
            );
            let ed = Editor {
                book: scope.cage(book),
                calculation_epoch: scope.cage(0),
                sheet: scope.cage(0),
                active: scope.cage((0, 0)),
                window: scope.cage(MergedRange::INITIAL_WINDOW),
                pending_focus: scope.cage(None),
                anchor: scope.cage((0, 0)),
                end: scope.cage((0, 0)),
                extra: scope.cage(Vec::new()),
                extend: scope.cage(false),
                additive: scope.cage(false),
                formula: scope.cage(String::new()),
                formula_draft: scope.cage(None),
                editing: scope.cage(None),
                fill_preview: scope.cage(None),
                resize_preview: scope.cage(None),
                filter_error: scope.cage(String::new()),
                status: scope.cage(String::new()),
            };
            grid(scope, ed, ed.grid_shape()).build(scope)
        }))
        .expect("valid merged grid and keyboard boundary");
        assert!(app.stats().nodes > 1300);
        app.clear().expect("grid disposes its Owners");
        assert_eq!(app.stats().nodes, 0);
    }

    #[test]
    fn distant_cells_round_trip_and_navigation_keeps_the_grid_bounded() {
        let app = App::memory();
        app.mount(widget(|scope| {
            let mut book = Book::default();
            book.hydrate(serde_json::json!(syntra_doc_engine::Workbook::new(
                "Sparse".into()
            )));
            let ed = fill_test_editor(scope, book);
            ed.go_to("Z50");
            ed.step(0, 1, false);
            ed.step(1, 0, false);
            assert_eq!(ed.active.get(), (50, 26));
            assert!(ed.window.get().contains((50, 26)));
            ed.go_to("aa60");
            assert_eq!(ed.active.get(), (59, 26));
            ed.commit("7".into());
            ed.go_to("XFD1048576");
            let last = (NUM_ROWS - 1, NUM_COLS - 1);
            assert_eq!(ed.active.get(), last);
            assert_eq!(cell_ref(last.0, last.1), "XFD1048576");
            assert_eq!(ed.window.get().end, last);
            assert_eq!(ed.window.get().col_span(), WINDOW_COLS);
            assert_eq!(ed.window.get().row_span(), WINDOW_ROWS);
            ed.commit("42".into());
            ed.history(false);
            assert_eq!(ed.formula.get(), "");
            ed.history(true);
            assert_eq!(ed.formula.get(), "42");
            let mut reopened = Book::default();
            reopened.hydrate(ed.book.with(|b| b.serialize()));
            assert_eq!(reopened.snapshot.cells.len(), 2);
            assert_eq!(reopened.snapshot.cells[&(0, 59, 26)], "7");
            assert_eq!(reopened.snapshot.cells[&(0, last.0, last.1)], "42");
            ed.go_to("XFE1");
            ed.go_to("A1048577");
            ed.select_range(MergedRange {
                start: (0, 0),
                end: last,
            });
            assert_eq!(ed.active.get(), last);
            assert_eq!(ed.selected(), [last]);
            grid(scope, ed, ed.grid_shape()).build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn filtered_pivot_refresh_extends_all_reports_atomically_with_undo() {
        use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
        let mut model = xlsx_to_workbook(include_bytes!(
            "../../../../export/tests/fixtures/report-pivots.xlsx"
        ))
        .unwrap();
        model.sheets[0].set_cell(9, 0, CellValue::Text("North".into()));
        model.sheets[0].set_cell(9, 1, CellValue::Number(9.));
        model.sheets[0].set_cell(9, 2, CellValue::Text("Web".into()));
        model.sheets[0].set_cell(9, 3, CellValue::Text("Paid".into()));
        let mut book = Book::default();
        book.hydrate(serde_json::json!(model));
        let range = MergedRange {
            start: (0, 0),
            end: (9, 3),
        };
        book.snapshot.cells.insert((3, 6, 1), "Other".into());
        let before = book.serialize();
        assert!(book.refresh_pivots(0, range).is_err());
        assert_eq!(book.serialize(), before);
        book.snapshot.cells.remove(&(3, 6, 1));
        let before = book.serialize();
        assert_eq!(book.refresh_pivots(0, range), Ok(1));
        let after = book.serialize();
        let result = serde_json::from_value(after.clone()).unwrap();
        let restored = xlsx_to_workbook(&workbook_to_xlsx(&result).unwrap()).unwrap();
        for (i, p) in restored.pivot_tables.iter().enumerate() {
            assert_eq!((p.output_rows, p.source_end.row), (3, 9));
            assert!(
                matches!(&restored.sheets[i+1].get_cell(5,0).unwrap().value,CellValue::Text(s) if s=="North")
            );
        }
        book.travel(false);
        assert_eq!(book.serialize(), before);
        book.travel(true);
        assert_eq!(book.serialize(), after);
    }

    #[test]
    fn worksheet_filter_follows_native_axis_history_and_xlsx_reopen() {
        use syntra_export::xlsx::{workbook_to_xlsx, xlsx_to_workbook};
        let mut book = Book::default();
        book.hydrate(serde_json::json!(
            xlsx_to_workbook(include_bytes!(
                "../../../../export/tests/fixtures/filtered.xlsx"
            ))
            .unwrap()
        ));
        let before = book.serialize_raw()["sheets"][0]["auto_filter"].clone();
        for edit in [
            AxisEdit::insert(SheetAxis::Row, 1, 1),
            AxisEdit::insert(SheetAxis::Column, 2, 1),
        ] {
            book.edit_sheet(0, SheetEdit::Axis(edit)).unwrap();
        }
        let after = book.auto_filter(0).unwrap();
        assert_eq!(after.range.start.to_a1(), "B3");
        assert_eq!(after.range.end.to_a1(), "E10");
        assert!(after.columns.keys().copied().eq([1, 3]));
        for _ in 0..2 {
            book.travel(false);
        }
        assert_eq!(book.serialize_raw()["sheets"][0]["auto_filter"], before);
        for _ in 0..2 {
            book.travel(true);
        }
        let model = serde_json::from_value(book.serialize()).unwrap();
        let restored = xlsx_to_workbook(&workbook_to_xlsx(&model).unwrap()).unwrap();
        let sheet = &restored.sheets[0];
        assert!(sheet.filter_mask(false).hidden_rows().eq([4, 5, 9]));
        assert!(sheet.hidden_rows.iter().copied().eq([6, 11]));
        assert_eq!(
            serde_json::json!(sheet.auto_filter),
            serde_json::json!(after)
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn worksheet_filter_recalculates_and_never_overwrites_manual_hiding() {
        let app = App::memory();
        app.mount(widget(|scope| {
            let model = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
                "../../../../export/tests/fixtures/filtered.xlsx"
            ))
            .unwrap();
            let mut book = Book::default();
            book.hydrate(serde_json::json!(model));
            let ed = fill_test_editor(scope, book);
            let visible = |row| ed.grid_shape().rows.contains(&row) && !ed.filtered_out(0, row);
            assert!(visible(2) && !visible(3) && !visible(5));
            ed.activate((2, 2));
            ed.commit("=A1+10".into());
            assert!(visible(2));
            ed.activate((0, 0));
            ed.commit("20".into());
            assert!(!visible(2));
            ed.history(false);
            assert!(visible(2));
            ed.activate((2, 1));
            ed.change_filter(FilterEdit::Set(FilterRule::contains("West")));
            assert_eq!(ed.active.get(), (1, 1));
            assert!(!visible(2) && visible(3) && !visible(5));
            let mut reopened = Book::default();
            reopened.hydrate(ed.book.with(|b| b.serialize()));
            let ed = fill_test_editor(scope, reopened);
            ed.change_filter(FilterEdit::ClearAll);
            assert!(
                ed.grid_shape()
                    .rows
                    .into_iter()
                    .take_while(|&r| r <= 11)
                    .eq((0..=11).filter(|&r| r != 5 && r != 10))
            );
            ed.history(false);
            assert!(ed.filtered_out(0, 2));
            assert!(!ed.filtered_out(0, 3));
            view().build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn distant_filter_and_sort_use_sparse_rows_and_keep_offscreen_columns_attached() {
        let app = App::memory();
        app.mount(widget(|scope| {
            let mut book = Book::default();
            let far = NUM_ROWS - 1;
            let right = NUM_COLS - 1;
            for (row, col, value) in [
                (0, 0, "2"),
                (1, 0, "1"),
                (1, right, "moved"),
                (far, 0, "Match"),
            ] {
                book.snapshot.cells.insert((0, row, col), value.into());
            }
            book.snapshot.styles.entry((0, 1, right)).or_default().bold = true;
            let ed = fill_test_editor(scope, book);
            ed.sort(false);
            ed.book.with(|book| {
                assert_eq!(book.snapshot.cells[&(0, 0, right)], "moved");
                assert!(book.snapshot.styles[&(0, 0, right)].bold);
                assert_eq!(book.snapshot.cells[&(0, far, 0)], "Match");
            });
            ed.change_filter(FilterEdit::Set(FilterRule::contains("match")));
            ed.step(1, 0, false);
            assert_eq!(ed.active.get(), (far, 0));
            assert_eq!(ed.window.get().end.0, far);
            ed.step(-1, 0, false);
            assert_eq!(ed.active.get(), (0, 0));
            assert_eq!(ed.window.get(), MergedRange::INITIAL_WINDOW);
            view().build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn formula_drafts_stay_with_their_cell_on_selection_and_can_be_cancelled() {
        let app = App::memory();
        app.mount(widget(|scope| {
            let ed = fill_test_editor(scope, Book::default());
            ed.edit_formula("Draft A1".into());
            ed.read_active();
            assert_eq!(ed.formula.get(), "Draft A1");
            ed.activate((0, 1));
            assert_eq!(
                ed.book.with(|book| book.snapshot.cells[&(0, 0, 0)].clone()),
                "Draft A1"
            );
            assert!(ed.formula_draft.get().is_none());
            ed.edit_formula("Cancel B1".into());
            ed.finish_edit(true);
            ed.activate((0, 0));
            assert!(
                !ed.book
                    .with(|book| book.snapshot.cells.contains_key(&(0, 0, 1)))
            );
            view().build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    fn fill_test_editor(scope: &Scope, book: Book) -> Editor {
        Editor {
            book: scope.cage(book),
            calculation_epoch: scope.cage(0),
            sheet: scope.cage(0),
            active: scope.cage((0, 0)),
            window: scope.cage(MergedRange::INITIAL_WINDOW),
            pending_focus: scope.cage(None),
            anchor: scope.cage((0, 0)),
            end: scope.cage((0, 0)),
            extra: scope.cage(Vec::new()),
            extend: scope.cage(false),
            additive: scope.cage(false),
            formula: scope.cage(String::new()),
            formula_draft: scope.cage(None),
            editing: scope.cage(None),
            fill_preview: scope.cage(None),
            resize_preview: scope.cage(None),
            filter_error: scope.cage(String::new()),
            status: scope.cage(String::new()),
        }
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn hidden_sheet_navigation_tracks_identity_after_history_and_remote_replacement() {
        let app = App::memory();
        app.mount(widget(|scope| {
            let ed = fill_test_editor(scope, Book::default());
            let mut book = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
                "../../../../export/tests/fixtures/visibility.xlsx"
            ))
            .unwrap();
            ed.update_book(|b| {
                assert!(b.apply_snapshot(serde_json::json!(book)));
            });
            assert_eq!(ed.sheet.get(), 1);
            ed.go_to("SecretInput");
            assert_eq!(ed.sheet.get(), 1);
            assert!(ed.status.get().contains("Unknown"));
            book.sheets.swap(1, 3);
            ed.update_book(|b| {
                assert!(b.apply_snapshot(serde_json::json!(book)));
            });
            assert_eq!(ed.sheet.get(), 3);
            ed.sheet_command(SheetEdit::Visibility(SheetVisibility::Hidden));
            assert_eq!(ed.sheet.get(), 1);
            ed.sheet_command(SheetEdit::Delete);
            assert!(!ed.status.get().is_empty());
            ed.history(false);
            assert_eq!(
                ed.book.with(|b| b.content.visibility(3)),
                SheetVisibility::Visible
            );
            ed.history(true);
            assert_eq!(
                ed.book.with(|b| b.content.visibility(3)),
                SheetVisibility::Hidden
            );
            ed.sheet_command_at(0, SheetEdit::Visibility(SheetVisibility::Visible));
            assert_eq!(ed.sheet.get(), 0);
            ed.history(false);
            assert_eq!(ed.sheet.get(), 1);
            assert_eq!(
                ed.book.with(|b| b.content.visibility(0)),
                SheetVisibility::Hidden
            );
            ed.history(true);
            assert_eq!(
                ed.book.with(|b| b.content.visibility(0)),
                SheetVisibility::Visible
            );
            assert_eq!(ed.book.with(|b| b.numeric(3, 0, 1)), Some(18.));
            view().build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn renaming_a_sheet_updates_typed_and_pending_formulas_and_can_be_undone() {
        use serde_json::json;
        let app = App::memory();
        app.mount(widget(|scope| {
            let mut book = Book::default();
            book.hydrate(json!({"sheets":[
                {"name":"Data","cells":[[{"row":0,"col":0},{"value":{"type":"Number","value":4}}]]},
                {"name":"Report","cells":[
                    [{"row":0,"col":0},{"formula":"Data!A1","value":{"type":"Number","value":-8},"comment":"legacy"}],
                    [{"row":1,"col":0},{"value":{"type":"Text","value":"=Data!A1"}}],
                    [{"row":2,"col":0},{"value":{"type":"Text","value":"='Sam''s Data'!A1+1"}}]
                ]}
            ]}));
            let ed = fill_test_editor(scope, book);
            ed.rename_sheet("rEpOrT".into());
            assert!(!ed.status.get().is_empty());
            assert!(ed.book.with(|b| !b.dirty && b.undo.entries.is_empty()));
            assert!(ed.commit_at((1,2,0), "=Data!A1+1".into()));
            ed.active.revise(|p| *p=(0,1));
            ed.edit_formula("=Data!A1*2".into());
            ed.rename_sheet("Sam's Data".into());
            assert_eq!(ed.formula.get(), "='Sam''s Data'!A1*2");
            assert!(ed.formula_draft.get().is_none());
            let saved = ed.book.with(Book::serialize);
            let cells = workbook_cells(&saved);
            assert_eq!(cells[&(0,0,1)]["value"]["value"], 8.);
            assert_eq!(cells[&(1,0,0)]["formula"], "'Sam''s Data'!A1");
            assert_eq!(cells[&(1,0,0)]["comment"], "legacy");
            assert_eq!(cells[&(1,0,0)]["value"]["value"], 4.);
            assert!(cells[&(1,1,0)]["formula"].is_null());
            assert_eq!(cells[&(1,1,0)]["value"]["value"], "=Data!A1");
            assert_eq!(cells[&(1,2,0)]["formula"], "='Sam''s Data'!A1+1");
            assert_eq!(cells[&(1,2,0)]["value"]["value"], 5.);
            let mut reopened = Book::default();
            reopened.hydrate(saved.clone());
            assert_eq!(reopened.serialize(), saved);
            ed.history(false);
            assert_eq!(ed.book.with(|b| b.snapshot.sheets[0].clone()), "Data");
            assert_eq!(ed.formula.get(), "=Data!A1*2");
            ed.history(true);
            assert_eq!(ed.book.with(Book::serialize), saved);
            ed.duplicate_sheet();
            ed.sheet.revise(|v| *v = 0);
            ed.duplicate_sheet();
            assert_eq!(ed.book.with(|b| b.snapshot.sheets.clone()), ["Sam's Data","Report","Sam's Data copy","Sam's Data copy 2"]);
            view().build(scope)
        })).unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn drawings_read_live_workbook_values_and_defer_only_unfinished_bindings() {
        use syntra_doc_engine::{CellRef, CellValue, Workbook, calc::SheetChart};
        let mut model = Workbook::new("Charts".into());
        let inputs = &mut model.sheets[0];
        inputs.name = "Inputs".into();
        inputs.set_cell(0, 0, CellValue::Number(3.));
        let sheet = model.add_sheet("Chart".into());
        sheet.set_formula(1, 0, "=Inputs!A1/10".into());
        sheet
            .cells
            .get_mut(&CellRef::new(1, 0))
            .unwrap()
            .format
            .number_format = Some("0%".into());
        sheet.set_formula(1, 1, "=Inputs!A1+1".into());
        let mut chart: SheetChart = serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4(),"title":"Revenue","chart_type":"Bar",
            "source":{"Selection":{"start":{"row":0,"col":0},"end":{"row":1,"col":1}}},
            "anchor_start":{"row":3,"col":1},"anchor_end":{"row":6,"col":3}
        }))
        .unwrap();
        sheet.charts.push(chart.clone());
        let mut book = Book::default();
        book.hydrate(serde_json::to_value(model).unwrap());
        let data = worksheet_chart_data(&book, 1, &chart).unwrap();
        assert_eq!(data.labels, ["30%"]);
        assert_eq!(data.datasets[0].values, [4.]);
        let initial_image = sheet_drawing_image(&book, 1, MergedRange::INITIAL_WINDOW);
        book.checkpoint_cells([(0, 0, 0)]);
        book.snapshot.cells.insert((0, 0, 0), "7".into());
        let updated = worksheet_chart_data(&book, 1, &chart).unwrap();
        assert_eq!(updated.labels, ["70%"]);
        assert_eq!(updated.datasets[0].values, [8.]);
        assert_ne!(
            sheet_drawing_image(&book, 1, MergedRange::INITIAL_WINDOW),
            initial_image
        );
        book.calculation
            .borrow_mut()
            .as_mut()
            .unwrap()
            .values
            .remove(&(1, 1, 1));
        assert!(worksheet_chart_data(&book, 1, &chart).is_none());
        // An imported chart with only literal series still has usable data
        // when an unrelated formula is pending or its worker was cancelled.
        chart.source = syntra_doc_engine::calc::ChartSource::Series(vec![]);
        chart.cached_data = Some(data);
        let literal = worksheet_chart_data(&book, 1, &chart).unwrap();
        assert_eq!(literal.datasets[0].values, [4.]);
    }

    pub(super) fn validation_fixture() -> Book {
        use serde_json::json;
        let mut model = syntra_doc_engine::Workbook::new("Book".into());
        model.sheets[0].name = "Input".into();
        model.add_sheet("Other".into());
        let mut raw = json!(model);
        let mut rules: Vec<_> = (0..10_000)
            .map(|_| json!({"rule":{"CustomFormula":"=A1>0"}}))
            .collect();
        rules.push(json!({"rule":{"CustomFormula":"='Input'!A1+Input!A1>0"}}));
        rules.push(json!({"rule":{"CustomFormula":"=Input!B2>0"}}));
        raw["sheets"][1]["data_validations"] = serde_json::Value::Array(rules);
        let mut b = Book::default();
        b.hydrate(raw);
        b
    }

    #[test]
    fn validation_index_tracks_deleted_references_and_history() {
        let mut b = validation_fixture();
        let id = b.snapshot.cells.ids()[1];
        let candidates = |book: &Book| {
            book.content
                .referencing_validations(id, "input")
                .map(|(i, _)| i)
                .collect::<Vec<_>>()
        };
        assert_eq!(candidates(&b), [10000, 10001]);
        let before = b.content.clone();
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 0, 1)))
            .unwrap();
        assert_eq!(candidates(&b), [10001]);
        assert_eq!(before.referencing_validations(id, "input").count(), 2);
        b.travel(false);
        assert_eq!(candidates(&b), [10000, 10001]);
        assert_eq!(b.content.validations(1), before.validations(1));
        b.travel(true);
        assert_eq!(candidates(&b), [10001]);
    }

    #[test]
    fn axis_edit_moves_inactive_layout_and_rewrites_only_referencing_validations() {
        let mut model = syntra_doc_engine::Workbook::new("Book".into());
        model.sheets[0].name = "Input".into();
        let other = model.add_sheet("Other".into());
        other.row_heights.extend((0..10_000).map(|row| (row, 42.0)));
        let mut raw = serde_json::json!(model);
        let sheet = &mut raw["sheets"][1];
        sheet["extension"] = serde_json::json!({"preserve":true});
        sheet["merged_cells"] =
            serde_json::json!([{"start":{"row":2,"col":1},"end":{"row":3,"col":2}}]);
        sheet["data_validations"] = serde_json::json!([{
            "range_start":{"row":0,"col":0},"range_end":{"row":1,"col":1},
            "rule":{"CustomFormula":"=Input!A1>0"},"input_message":null,"error_message":null
        }]);
        sheet["data_validations"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"rule":{"List":["a","b"]},"opaque":true}));
        let mut b = Book::default();
        b.hydrate(raw);
        let unrelated = b.content.validations(1).unwrap()[1].clone();
        let before = b.serialize_raw();
        let ptr =
            |b: &Book| &b.content.fields(1)["row_heights"]["9999"] as *const serde_json::Value;
        let address = ptr(&b);
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        let mut expected = before["sheets"][1].clone();
        expected["data_validations"][0]["rule"]["CustomFormula"] = "=Input!A2>0".into();
        assert_eq!(b.serialize_raw()["sheets"][1], expected);
        assert_eq!(ptr(&b), address);
        assert!(Rc::ptr_eq(
            &unrelated,
            &b.content.validations(1).unwrap()[1]
        ));
        b.travel(false);
        assert_eq!(b.serialize_raw()["sheets"][1], before["sheets"][1]);
        b.travel(true);
        assert_eq!(ptr(&b), address);
        assert!(Rc::ptr_eq(
            &unrelated,
            &b.content.validations(1).unwrap()[1]
        ));
        assert_eq!(b.serialize_raw()["sheets"][1], expected);
    }

    #[test]
    fn structure_edits_rewrite_typed_formulas_and_names_across_sheets_and_history() {
        use serde_json::json;
        let app = App::memory();
        app.mount(widget(move |scope| {
            let cell = |formula: Option<&str>, value| json!({"formula":formula,"value":value,"comment":"retain"});
            let text = |s: &str| json!({"type":"Text","value":s});
            let point = json!({"row":1,"col":1});
            let content = json!({
                "sheets":[
                    {"id":"00000000-0000-4000-8000-000000000001","name":"Budget FY","cells":[
                        [{"row":0,"col":0},cell(Some("$B$2+1"),json!({"type":"Number","value":8}))],
                        [{"row":1,"col":0},cell(None,text("=B2"))],
                        [{"row":1,"col":1},cell(None,json!({"type":"Number","value":7}))]
                    ]},
                    {"id":"00000000-0000-4000-8000-000000000002","name":"Report","cells":[
                        [{"row":0,"col":0},cell(Some("'Budget FY'!$B$2+B2"),text(""))],
                        [{"row":0,"col":1},cell(Some("=B2"),text(""))],
                        [{"row":0,"col":2},cell(None,text("='Budget FY'!$B$3"))]
                    ]}
                ],
                "named_ranges":[
                    {"name":"Target","sheet_id":"00000000-0000-4000-8000-000000000001","start":{"row":1,"col":1,"legacy":17},"end":point,"note":"preserve"},
                    {"name":"Other","sheet_id":"00000000-0000-4000-8000-000000000002","start":point,"end":point},
                    {"name":"Lost","sheet_id":"00000000-0000-4000-8000-000000000001","start":point,"end":point,"invalid_reference":true}
                ]
            });
            let mut book = Book::default();
            book.hydrate(content);
            let ed = fill_test_editor(scope, book);
            // This pending edit rewrites to exactly the original literal in C1.
            assert!(ed.commit_at((1,0,2), "='Budget FY'!$B$2".into()));
            assert!(ed.commit_at((1,0,3), "='Budget FY'!B2".into()));
            ed.active.revise(|p| *p = (1,0));
            let before = ed.book.with(Book::serialize_raw);
            ed.row_column(false, false);
            let inserted = ed.book.with(Book::serialize);
            let cells = workbook_cells(&inserted);
            assert_eq!(cells[&(0,0,0)]["formula"], "$B$3+1");
            assert_eq!(cells[&(0,2,0)]["value"], text("=B2"));
            assert!(cells[&(0,2,0)]["formula"].is_null());
            assert_eq!(cells[&(1,0,0)]["formula"], "'Budget FY'!$B$3+B2");
            assert_eq!(cells[&(1,0,1)]["formula"], "=B2");
            assert_eq!(cells[&(1,0,2)]["formula"], "='Budget FY'!$B$3");
            assert_eq!(cells[&(1,0,2)]["comment"], "retain");
            assert_eq!(cells[&(1,0,3)]["formula"], "='Budget FY'!B3");
            assert_eq!(ed.formula.get(), "", "the inserted selection is empty");
            let names = &inserted["named_ranges"];
            assert_eq!(names[0]["start"], json!({"row":2,"col":1,"legacy":17}));
            assert_eq!(names[0]["note"], "preserve");
            assert_eq!(names[1], before["named_ranges"][1]);
            assert_eq!(names[2], before["named_ranges"][2]);
            let mut reopened = Book::default();
            reopened.hydrate(inserted.clone());
            assert_eq!(reopened.serialize(), inserted);
            assert_eq!(resolve_named_range(&Native::from_doc(inserted.clone()), 0, "Target").unwrap().1.start, (2,1));
            assert!(resolve_named_range(&Native::from_doc(inserted.clone()), 0, "Lost").is_none());
            ed.history(false);
            assert_eq!(ed.book.with(Book::serialize_raw), before);
            ed.history(true);
            assert_eq!(ed.book.with(Book::serialize), inserted);
            ed.history(false);
            ed.row_column(false,true);
            let deleted = ed.book.with(Book::serialize_raw);
            assert_eq!(workbook_cells(&deleted)[&(0,0,0)]["formula"], "#REF!+1");
            assert_eq!(deleted["named_ranges"][0]["invalid_reference"], true);
            assert!(resolve_named_range(&Native::from_doc(deleted.clone()), 0, "Target").is_none());
            assert!(resolve_named_range(&Native::from_doc(deleted.clone()), 0, "Other").is_some());
            ed.history(false);
            assert_eq!(ed.book.with(Book::serialize_raw), before);
            ed.edit_formula("=B2+3".into());
            ed.row_column(true,false);
            let inserted_column = ed.book.with(Book::serialize);
            assert_eq!(workbook_cells(&inserted_column)[&(0,1,1)]["formula"], "=C2+3");
            assert_eq!(workbook_cells(&inserted_column)[&(0,1,1)]["value"]["value"], 10.0);
            assert_eq!(resolve_named_range(&Native::from_doc(inserted_column.clone()), 0, "Target").unwrap().1.start, (1,2));
            ed.history(false);
            assert_eq!(ed.formula.get(), "=B2+3");
            ed.history(true);
            assert_eq!(ed.book.with(Book::serialize), inserted_column);
            view().build(scope)
        })).unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn structure_edits_preserve_typed_offscreen_cells_and_other_sheets() {
        use syntra_doc_engine::{CellRef, CellValue, Workbook};
        let app = App::memory();
        app.mount(widget(move |scope| {
            for column in [false, true] {
                for delete in [false, true] {
                    let mut original = Workbook::new("Sparse".into());
                    let sheet = &mut original.sheets[0];
                    for (row, col) in [(0, 0), (49, 25), (59, 26)] {
                        sheet.set_cell(row, col, CellValue::Text("001".into()));
                        let cell = sheet.cells.get_mut(&CellRef::new(row, col)).unwrap();
                        cell.format.bold = true;
                        sheet.set_comment(row, col, "Lee".into(), "Original comment".into());
                    }
                    sheet
                        .merged_cells
                        .push(syntra_doc_engine::calc::MergedRange {
                            start: CellRef::new(59, 26),
                            end: CellRef::new(60, 27),
                        });
                    original
                        .add_sheet("Untouched".into())
                        .set_cell(59, 26, CellValue::Number(42.));
                    let mut book = Book::default();
                    book.hydrate(serde_json::to_value(original).unwrap());
                    let ed = fill_test_editor(scope, book);
                    ed.row_column(column, delete);
                    let saved = ed.book.with(|b| b.serialize());
                    let mut reopened = Book::default();
                    reopened.hydrate(saved);
                    let workbook: Workbook = serde_json::from_value(reopened.serialize()).unwrap();
                    let sheet = &workbook.sheets[0];
                    assert_eq!(sheet.cells.len(), if delete { 2 } else { 3 });
                    for (row, col) in [(49, 25), (59, 26)] {
                        let delta = if delete { -1 } else { 1 };
                        let (r, c) = if column {
                            (row, col + delta)
                        } else {
                            (row + delta, col)
                        };
                        let cell = sheet.get_cell(r as u32, c as u32).unwrap();
                        assert!(matches!(&cell.value, CellValue::Text(s) if s == "001"));
                        assert!(cell.format.bold);
                        let note = cell.note().unwrap();
                        assert_eq!(note.author, "Lee");
                        assert_eq!(note.text, "Original comment");
                    }
                    let expected = if column {
                        (59, if delete { 25 } else { 27 })
                    } else {
                        (if delete { 58 } else { 60 }, 26)
                    };
                    assert_eq!(
                        sheet.merged_cells[0].start,
                        CellRef::new(expected.0, expected.1)
                    );
                    assert!(matches!(
                        workbook.sheets[1].get_cell(59, 26).unwrap().value,
                        CellValue::Number(42.)
                    ));
                }
            }
            view().build(scope)
        }))
        .expect("structure edit in a mounted Calc editor");
        app.clear().unwrap();
    }

    #[test]
    fn toolbar_row_and_column_edits_round_trip_the_same_geometry_as_the_sheet() {
        use syntra_doc_engine::{CellRef, Workbook};
        let app = App::memory();
        app.mount(widget(|scope| {
            for column in [false, true] {
                for delete in [false, true] {
                    let mut workbook = Workbook::new("Geometry".into());
                    let sheet = &mut workbook.sheets[0];
                    sheet.merged_cells.push(ModelMergedRange {
                        start: CellRef::new(2, 1),
                        end: CellRef::new(5, 4),
                    });
                    sheet.column_widths.extend([(3, 200.), (6, 150.)]);
                    sheet.row_heights.extend([(3, 70.), (6, 45.)]);
                    let shape = serde_json::json!({"offset_x":2., "offset_y":3., "width":90., "height":80.});
                    let start = CellRef::new(3, 3);
                    let end = CellRef::new(6, 6);
                    sheet.images = serde_json::from_value(serde_json::json!([{
                        "id": sheet.id, "name":"Picture", "data_url":"data:image/png;base64,",
                        "anchor_start":start, "drawing":shape
                    }])).unwrap();
                    sheet.charts = serde_json::from_value(serde_json::json!([{
                        "id": sheet.id, "title":"Sales", "chart_type":"Bar", "drawing":shape,
                        "anchor_start":start, "anchor_end":end,
                        "source":{"Series":[{"values":{"kind":"Cells","start":start,"end":end},"labels":{"kind":"Cells","start":start,"end":end}}]}
                    }])).unwrap();
                    let mut book = Book::default();
                    book.hydrate(serde_json::to_value(&workbook).unwrap());
                    let before = book.serialize_raw();
                    let ed = fill_test_editor(scope, book);
                    ed.activate(if column { (0, 3) } else { (3, 0) });
                    ed.row_column(column, delete);

                    let sheet = &mut workbook.sheets[0];
                    match (column, delete) {
                        (false, false) => sheet.insert_rows(3, 1),
                        (false, true) => sheet.delete_rows(3, 1),
                        (true, false) => sheet.insert_cols(3, 1),
                        (true, true) => sheet.delete_cols(3, 1),
                    }
                    let native = serde_json::to_value(sheet).unwrap();
                    let saved = ed.book.with(Book::serialize_raw);
                    for field in ["merged_cells", "row_heights", "column_widths", "images", "charts"] {
                        assert_eq!(saved["sheets"][0][field], native[field], "{field}");
                    }
                    let sizes = if column {
                        "column_widths"
                    } else {
                        "row_heights"
                    };
                    assert_eq!(
                        native[sizes][if delete { "5" } else { "7" }],
                        if column { 150. } else { 45. }
                    );
                    let coord = if column { "col" } else { "row" };
                    let drawing = &native["charts"][0];
                    for point in [&native["images"][0]["anchor_start"],
                        &drawing["anchor_start"], &drawing["source"]["Series"][0]["values"]["start"]] {
                        assert_eq!(point[coord], if delete { 3 } else { 4 });
                    }
                    for point in [&drawing["anchor_end"],
                        &drawing["source"]["Series"][0]["values"]["end"], &drawing["source"]["Series"][0]["labels"]["end"]] {
                        assert_eq!(point[coord], if delete { 5 } else { 7 });
                    }
                    ed.history(false);
                    assert_eq!(ed.book.with(Book::serialize_raw), before);
                    ed.history(true);
                    assert_eq!(ed.book.with(Book::serialize_raw), saved);
                }
            }
            view().build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn axis_edits_relocate_pivot_fields_and_rule_ranges_with_undo() {
        use syntra_doc_engine::calc::{
            CellFormat, ConditionalFormat, DataValidation, ValidationRule,
        };
        use syntra_doc_engine::{CellRef, Workbook};
        let app = App::memory();
        app.mount(widget(|scope| {
            let mut workbook = Workbook::new("Sales".into());
            let sheet = &mut workbook.sheets[0];
            sheet.set_cell(0,0,CellValue::Text("Group".into()));
            sheet.set_cell(0,1,CellValue::Text("Amount".into()));
            sheet.set_cell(1,0,CellValue::Text("North".into()));
            sheet.set_cell(1,1,CellValue::Number(4.));
            sheet.conditional_formats.push(ConditionalFormat {
                range_start:CellRef::new(1,1),range_end:CellRef::new(2,1),
                rule:ConditionalRule::GreaterThan(1.),format:CellFormat::default()
            });
            sheet.data_validations.push(DataValidation {
                range_start:CellRef::new(1,1),range_end:CellRef::new(1,1),
                rule:ValidationRule::CustomFormula("=B2>0".into()),input_message:None,error_message:None
            });
            let mut book = Book::default();
            book.hydrate(serde_json::json!(workbook));
            book.add_pivot(0,MergedRange{start:(0,0),end:(1,1)}).unwrap();
            let before = book.serialize_raw();
            let ed = fill_test_editor(scope,book);
            ed.row_column(false,false);
            ed.row_column(true,false);
            let saved = ed.book.with(Book::serialize_raw);
            let mut native: Workbook = serde_json::from_value(before.clone()).unwrap();
            let source = native.sheets[0].id;
            assert!(native.apply_axis_edit(source,AxisEdit::insert(SheetAxis::Row,0,1)));
            assert!(native.apply_axis_edit(source,AxisEdit::insert(SheetAxis::Column,0,1)));
            let sheet = &native.sheets[0];
            assert_eq!(sheet.conditional_formats[0].range_start,CellRef::new(2,2));
            assert_eq!(sheet.data_validations[0].range_end,CellRef::new(2,2));
            assert!(matches!(&sheet.data_validations[0].rule,ValidationRule::CustomFormula(f) if f=="=C3>0"));
            assert_eq!(saved["pivot_tables"],serde_json::json!(native.pivot_tables));
            for field in ["conditional_formats","data_validations"] {
                assert_eq!(saved["sheets"][0][field],serde_json::json!(sheet)[field]);
            }
            ed.activate((0,2));
            ed.row_column(true,true);
            assert_eq!(ed.book.with(Book::serialize_raw),saved);
            ed.history(false);
            ed.history(false);
            assert_eq!(ed.book.with(Book::serialize_raw),before);
            ed.history(true);
            ed.history(true);
            assert_eq!(ed.book.with(Book::serialize_raw),saved);
            view().build(scope)
        })).unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn insertion_at_a_full_worksheet_edge_preserves_typed_cells() {
        let app = App::memory();
        app.mount(widget(move |scope| {
            let mut book = Book::default();
            book.hydrate(serde_json::json!({"sheets":[{"name":"Boundary","cells":[
                [{"row":1048575,"col":26},{"value":{"type":"Text","value":"001"},"comment":"edge"}],
                [{"row":59,"col":26},{"value":{"type":"Boolean","value":true}}]
            ]}]}));
            let ed = fill_test_editor(scope, book);
            ed.row_column(false, false);
            ed.book.with(|book| {
                assert!(!book.dirty);
                assert!(book.undo.entries.is_empty());
                let saved = workbook_cells(&book.serialize());
                assert_eq!(saved[&(0, 1_048_575, 26)]["comment"], "edge");
                assert_eq!(saved[&(0, 59, 26)]["value"]["type"], "Boolean");
            });
            view().build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn drag_fill_copies_formula_and_styles_as_one_undo_transaction() {
        let app = App::memory();
        app.mount(widget(move |scope| {
            let mut book = Book {
                content: Native::from_doc(serde_json::json!({"sheets":[{"id":"stable-sheet","name":"Sheet1","cells":[],"column_widths":{"0":125}}]})).into(),
                ..Default::default()
            };
            book.snapshot.cells.extend([
                ((0, 0, 0), "7".into()),
                ((0, 0, 1), "=A1+$D$1".into()),
                ((0, 0, 3), "100".into()),
                ((0, 1, 0), "99".into()),
                ((0, 1, 1), "old target".into()),
            ]);
            let source_style = CellStyle { bold: true, fill_color: "#dbeafe".into(), ..Default::default() };
            let formula_style = CellStyle { italic: true, align: "right".into(), ..Default::default() };
            book.snapshot.styles.insert((0, 0, 0), source_style.clone());
            book.snapshot.styles.insert((0, 0, 1), formula_style.clone());
            book.snapshot.styles.insert((0, 1, 0), CellStyle { underline: true, ..Default::default() });
            let original_snapshot = book.snapshot.clone();
            let original_content = book.content.clone();
            book.undo.capture(&original_snapshot,[(0,0,0)]);
            book.redo.capture(&original_snapshot,[(0,0,0)]);
            let ed = fill_test_editor(scope, book);
            let source = MergedRange { start: (0, 0), end: (0, 1) };
            let extent = MergedRange { start: (0, 0), end: (2, 1) };
            assert!(ed.drag_fill(source, extent));
            ed.book.with(|book| {
                assert_eq!(book.undo.entries.len(), 2, "one drop creates exactly one checkpoint");
                assert!(book.redo.entries.is_empty());
                assert_eq!(book.snapshot.cells[&(0, 1, 0)], "7");
                assert_eq!(book.snapshot.cells[&(0, 2, 1)], "=A3+$D$1");
                assert_eq!(book.snapshot.styles[&(0, 2, 0)], source_style);
                assert_eq!(book.snapshot.styles[&(0, 2, 1)], formula_style);
                assert_eq!(book.snapshot.cells[&(0, 0, 0)], "7");
                assert_eq!(book.snapshot.cells[&(0, 0, 1)], "=A1+$D$1");
                assert_eq!(book.snapshot.cells[&(0, 0, 3)], "100");
                assert!(book.dirty);
            });
            ed.history(false);
            ed.book.with(|book| {
                assert!(book.snapshot == original_snapshot, "undo restores all values and styles");
                assert_eq!(book.content, original_content);
                assert_eq!(book.undo.entries.len(), 1);
                assert_eq!(book.redo.entries.len(), 1);
            });
            view().build(scope)
        })).expect("fill transaction runs in an active editor Owner");
        app.clear().expect("dispose test editor");
    }

    #[test]
    fn custom_validation_checks_proposed_batch_and_relative_references() {
        let app = App::memory();
        app.mount(widget(move |scope| {
            let mut workbook = syntra_doc_engine::Workbook::new("Rules".into());
            workbook.sheets[0].set_cell(0, 0, CellValue::Number(100.));
            workbook.sheets[0].set_cell(1, 0, CellValue::Number(5.));
            workbook
                .add_sheet("Limits".into())
                .set_cell(0, 0, CellValue::Number(2.));
            let mut doc = serde_json::to_value(workbook).unwrap();
            doc["sheets"][0]["data_validations"] = serde_json::json!([{
                "range_start":{"row":0,"col":1},"range_end":{"row":2,"col":1},
                "rule":{"CustomFormula":"=B1>$A1+Limits!$A$1"},"error_message":"Too small"
            }]);
            let mut book = Book::default();
            book.hydrate(doc);
            let ed = fill_test_editor(scope, book);
            assert!(!ed.commit_at((0, 1, 1), "7".into()));
            assert_eq!(ed.status.get(), "Too small");
            ed.book.with(|b| {
                assert!(b.undo.entries.is_empty());
                assert!(
                    b.validate_edits([((0, 1, 1), "6"), ((0, 1, 0), "3")])
                        .is_ok()
                );
                assert!(
                    b.validate_edits([((0, 1, 1), "8"), ((0, 1, 0), "9")])
                        .is_err()
                );
                assert!(b.validate_edits([((0, 1, 1), "=1/0")]).is_err());
                assert_eq!(b.display(0, 1, 0), "5");
            });
            assert!(ed.commit_at((0, 1, 1), "=A2+3".into()));
            ed.book.with(|b| assert_eq!(b.display(0, 1, 1), "8"));
            view().build(scope)
        }))
        .unwrap();
        app.clear().unwrap();
    }

    #[test]
    fn drag_fill_validation_rejects_the_entire_batch_before_checkpointing() {
        let app = App::memory();
        app.mount(widget(move |scope| {
            let mut book = Book {
                content: Native::from_doc(serde_json::json!({"sheets":[{"id":"validated-sheet","name":"Sheet1","cells":[],"data_validations":[{
                "range_start":{"row":2,"col":0},"range_end":{"row":2,"col":0},
                "rule":{"WholeNumberBetween":[0,10]},"error_message":"Numbers 0 through 10 only"
            }]}]})).into(),
                ..Default::default()
            };
            book.snapshot.cells.extend([
                ((0, 0, 0), "text seed".into()),
                ((0, 1, 0), "untouched first target".into()),
                ((0, 2, 0), "5".into()),
            ]);
            book.snapshot.styles.insert((0, 0, 0), CellStyle { bold: true, ..Default::default() });
            book.snapshot.styles.insert((0, 1, 0), CellStyle { italic: true, ..Default::default() });
            let original_snapshot = book.snapshot.clone();
            let original_content = book.content.clone();
            let revision = book.revision;
            let ed = fill_test_editor(scope, book);
            assert!(!ed.drag_fill(
                MergedRange { start: (0, 0), end: (0, 0) },
                MergedRange { start: (0, 0), end: (3, 0) },
            ));
            ed.book.with(|book| {
                assert!(book.snapshot == original_snapshot, "no earlier target or source is partially overwritten");
                assert_eq!(book.content, original_content);
                assert!(book.undo.entries.is_empty());
                assert!(book.redo.entries.is_empty());
                assert_eq!(book.revision, revision);
                assert!(!book.dirty);
            });
            assert_eq!(ed.status.get(), "Numbers 0 through 10 only");
            view().build(scope)
        })).expect("validation runs in an active editor Owner");
        app.clear().expect("dispose test editor");
    }
}

#[cfg(test)]
mod review_regressions {
    use super::*;
    fn book() -> Book {
        let mut workbook = syntra_doc_engine::Workbook::new("Review".into());
        let sheet = &mut workbook.sheets[0];
        sheet.set_cell(
            0,
            0,
            syntra_doc_engine::calc::CellValue::Text("00123".into()),
        );
        sheet.set_cell(0, 1, syntra_doc_engine::calc::CellValue::Boolean(true));
        sheet.set_cell(
            0,
            2,
            syntra_doc_engine::calc::CellValue::Date("2026-11-09".into()),
        );
        sheet.set_cell(
            0,
            3,
            syntra_doc_engine::calc::CellValue::Error("#N/A".into()),
        );
        let mut book = Book::default();
        book.hydrate(serde_json::to_value(workbook).unwrap());
        book
    }
    #[test]
    fn row_permutation_restores_native_values_and_structure_stamp() {
        let mut b = book();
        let base = b.serialize_raw();
        let swap = HashMap::from([(0, 1), (1, 0)]);
        b.permute_rows(0, swap);
        assert!(b.undo.bytes < 128);
        let sorted = b.serialize_raw();
        assert!(sorted["collaboration_structure"][0]["op"]["Rows"].is_object());
        assert_eq!(
            workbook_cells(&sorted)[&(0, 1, 0)],
            workbook_cells(&base)[&(0, 0, 0)]
        );
        b.travel(false);
        assert_eq!(b.serialize_raw(), base);
        b.travel(true);
        assert_eq!(b.serialize_raw(), sorted);
    }
    #[test]
    fn merge_history_is_sheet_local_and_interleaves_with_cells() {
        let mut b = book();
        let range = MergedRange {
            start: (2, 0),
            end: (2, 1),
        };
        let key = (0, 3, 1);
        b.change_merge(0, range, true);
        assert!(b.undo.entries.is_empty());
        b.change_merge(0, range, false);
        assert!(b.undo.bytes < 32);
        b.checkpoint_cells([key]);
        b.snapshot.cells.insert(key, "pending".into());
        b.change_merge(0, range, true);
        let backing = b.content.clone();
        b.travel(false);
        assert_eq!(b.snapshot.merged_cells[&0], vec![range]);
        b.travel(false);
        assert!(!b.snapshot.cells.contains_key(&key));
        b.travel(false);
        assert!(b.snapshot.merged_cells.get(&0).is_none_or(Vec::is_empty));
        for _ in 0..3 {
            b.travel(true);
        }
        assert_eq!(b.snapshot.cells[&key], "pending");
        assert!(!b.snapshot.merged_cells.contains_key(&0));
        assert!(Rc::ptr_eq(&backing, &b.content));
    }
    #[test]
    fn undo_after_save_and_remote_merge_preserves_typed_preimage() {
        let mut b = book();
        let key = (0, 0, 0);
        b.checkpoint_cells([key]);
        b.snapshot.cells.insert(key, "42".into());
        let mut remote = b.serialize();
        b.observe_commit(remote.clone(), Some(b.revision));
        b.checkpoint_cells([(0, 1, 1)]);
        b.snapshot.cells.insert((0, 1, 1), "pending".into());
        remote["sheets"][0]["cells"][1][1]["value"]["value"] = false.into();
        assert!(b.apply_snapshot(remote));
        b.travel(false);
        b.travel(false);
        let cells = workbook_cells(&b.serialize_raw());
        assert_eq!(
            cells[&key]["value"],
            serde_json::json!({"type":"Text","value":"00123"})
        );
        assert_eq!(cells[&(0, 0, 1)]["value"]["value"], false);
    }
    #[test]
    fn unrelated_edit_preserves_native_types_and_formula_cache() {
        let mut book = book();
        let before = workbook_cells(&book.content.document());
        book.checkpoint_cells([(0, 1, 0), (0, 1, 1)]);
        book.snapshot.cells.insert((0, 1, 0), "7".into());
        book.snapshot.cells.insert((0, 1, 1), "=A2+1".into());
        let content = book.serialize();
        let after = workbook_cells(&content);
        for col in 0..4 {
            assert_eq!(before[&(0, 0, col)], after[&(0, 0, col)]);
        }
        assert_eq!(
            after[&(0, 1, 1)]["value"],
            serde_json::json!({"type":"Number","value":8.0})
        );
        assert_eq!(book.display(0, 1, 1), "8");
        let imported_format = &mut Rc::make_mut(
            Rc::make_mut(&mut book.content)
                .records
                .get_mut(&(0, 0, 0))
                .unwrap(),
        )["format"];
        imported_format["wrap_text"] = serde_json::json!(true);
        imported_format["vertical_align"] = serde_json::json!("Middle");
        book.snapshot.styles.insert(
            (0, 0, 0),
            CellStyle {
                bold: true,
                ..Default::default()
            },
        );
        let styled = book.serialize();
        let styled_cells = workbook_cells(&styled);
        assert_eq!(styled_cells[&(0, 0, 0)]["format"]["wrap_text"], true);
        assert_eq!(
            styled_cells[&(0, 0, 0)]["format"]["vertical_align"],
            "Middle"
        );
        assert_eq!(styled_cells[&(0, 0, 0)]["format"]["bold"], true);
        book.checkpoint_cells([(0, 1, 0), (0, 1, 1)]);
        book.snapshot.cells.insert((0, 1, 0), "9".into());
        assert_eq!(book.display(0, 1, 1), "10");
    }
}

#[cfg(test)]
mod snapshot_merge_regressions {
    use super::*;
    pub(super) fn book() -> Book {
        let workbook = syntra_doc_engine::Workbook::new("Merge".into());
        let mut book = Book::default();
        book.hydrate(serde_json::to_value(workbook).unwrap());
        book
    }
    pub(super) fn edit(book: &mut Book, row: u32, col: u32, value: &str) {
        book.checkpoint_cells([(0, row, col)]);
        book.snapshot.cells.insert((0, row, col), value.into());
    }
    fn peer(base: &serde_json::Value, row: u32, col: u32, value: &str) -> serde_json::Value {
        let mut book = Book::default();
        book.hydrate(base.clone());
        edit(&mut book, row, col, value);
        book.serialize()
    }
    #[test]
    fn clearing_and_cutting_use_one_sparse_transaction() {
        for cut in [false, true] {
            let mut b = book();
            edit(&mut b, 2, 3, "abc");
            b.snapshot.styles.insert(
                (0, 2, 3),
                CellStyle {
                    bold: true,
                    ..Default::default()
                },
            );
            b.snapshot.styles.insert(
                (0, 4, 3),
                CellStyle {
                    bold: true,
                    ..Default::default()
                },
            );
            b.clear_cells(0, vec![(2, 3), (3, 3), (4, 3)], cut).unwrap();
            assert_eq!(b.undo.entries.len(), 2);
            assert_eq!(b.display(0, 2, 3), "");
            assert_eq!(b.snapshot.styles.contains_key(&(0, 4, 3)), !cut);
            b.travel(false);
            assert_eq!(b.display(0, 2, 3), "abc");
            assert!(b.snapshot.styles[&(0, 2, 3)].bold && b.snapshot.styles[&(0, 4, 3)].bold);
            b.travel(true);
            assert_eq!(b.display(0, 2, 3), "");
        }
    }
    #[test]
    fn clean_snapshot_rejects_duplicates_keyed_maps_and_invalid_runs() {
        let mut local = book();
        let snapshot = local.serialize_raw();
        let mut remote = peer(&snapshot, 1, 0, "peer");
        let cells = &mut remote["sheets"][0]["cells"];
        let pair = cells[0].clone();
        for invalid in [
            serde_json::json!([pair, pair]),
            serde_json::json!({"A1":pair[1]}),
            serde_json::json!([[{"row":0,"col":0},{"value":{"type":"Text","value":"x"},"text_runs":[{"end":2,"color":"Automatic"}]}]]),
        ] {
            let mut next = remote.clone();
            next["sheets"][0]["cells"] = invalid;
            assert!(serde_json::from_value::<syntra_doc_engine::Workbook>(next.clone()).is_err());
            assert!(!local.apply_snapshot(next));
            assert_eq!(local.serialize_raw(), snapshot);
            assert!(
                local
                    .conflict_location
                    .as_ref()
                    .unwrap()
                    .contains("Invalid server workbook")
            );
            local.conflict = None;
        }
    }

    #[test]
    fn duplicate_remote_coordinates_are_not_collapsed() {
        let mut b = book();
        edit(&mut b, 2, 0, "local");
        let mut remote = peer(&b.baseline.document(), 1, 0, "peer");
        let pairs = remote["sheets"][0]["cells"].as_array_mut().unwrap();
        pairs.push(pairs[0].clone());
        assert!(!b.apply_snapshot(remote.clone()));
        assert_eq!(b.conflict, Some(remote));
        assert_eq!(b.display(0, 2, 0), "local");
    }
    #[test]
    fn indexed_formulas_follow_edits_without_visiting_unrelated_inputs() {
        let mut model = syntra_doc_engine::Workbook::new("targets".into());
        model.sheets[0].name = "O'Brien".into();
        let other = model.add_sheet("Other".into());
        for row in 0..5000 {
            other.set_formula(row, 0, format!("=B{}+1", row + 1));
        }
        other.set_formula(0, 1, "=SUM('o''brien'!A2:A4)+B3".into());
        other.set_formula(1, 1, "=\"'O''Brien'!A2\"".into());
        other.set_formula(2, 1, "='[book.xlsx]O''Brien'!A2".into());
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        let indexed = |b: &Book| {
            b.snapshot
                .cells
                .referencing(0, &b.snapshot.sheets[0], true)
                .map(|(k, _)| k)
                .collect::<Vec<_>>()
        };
        assert_eq!(indexed(&b), [(1, 0, 1)]);
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        assert_eq!(b.snapshot.cells[&(1, 0, 1)], "=SUM('o''brien'!A3:A5)+B3");
        b.edit_sheet(0, SheetEdit::Rename("New".into())).unwrap();
        b.permute_rows(1, HashMap::from([(0, 3), (3, 0)]));
        assert_eq!(indexed(&b), [(1, 3, 1)]);
        b.checkpoint_cells([(1, 3, 1)]);
        b.snapshot.cells.insert((1, 3, 1), "=A9".into());
        assert!(indexed(&b).is_empty());
        for _ in 0..4 {
            b.travel(false);
        }
        assert_eq!(indexed(&b), [(1, 0, 1)]);
        assert_eq!(b.snapshot.cells[&(1, 0, 1)], "=SUM('o''brien'!A2:A4)+B3");
        for _ in 0..4 {
            b.travel(true);
        }
        assert!(indexed(&b).is_empty());
    }

    #[test]
    fn shared_media_is_charged_once_until_the_last_history_owner_leaves() {
        let mut model = syntra_doc_engine::Workbook::new("media".into());
        model.add_sheet("other".into());
        let mut raw = serde_json::to_value(model).unwrap();
        raw["sheets"][0]["images"] = serde_json::json!([{
            "id":uuid::Uuid::new_v4(),"name":"image","anchor_start":{"row":1,"col":1},
            "drawing":{"offset_x":0,"offset_y":0,"width":48,"height":48}
        }]);
        let size = 11 * 1024 * 1024;
        raw["sheets"][0]["images"][0]["data_url"] = "x".repeat(size).into();
        let mut b = Book::default();
        b.hydrate(raw);
        let copy = b.edit_sheet(0, SheetEdit::Duplicate).unwrap();
        b.edit_sheet(copy, SheetEdit::Delete).unwrap();
        b.edit_sheet(0, SheetEdit::Delete).unwrap();
        assert_eq!(b.undo.entries.len(), 3);
        assert!((size..size + 32_768).contains(&b.undo.bytes));
        b.travel(false);
        assert!(b.undo.bytes >= size);
        b.travel(false);
        assert!(b.undo.bytes < 32_768);
        b.travel(true);
        b.travel(true);
        assert_eq!(b.snapshot.sheets.len(), 1);
        for row in 0..99 {
            edit(&mut b, row, 0, "evict");
        }
        assert!((size..size + 32_768).contains(&b.undo.bytes));
        edit(&mut b, 99, 0, "last");
        assert!(b.undo.bytes < 32_768);
    }

    #[test]
    fn named_index_history_rebases_independent_area_owners() {
        use syntra_doc_engine::calc::{ChartBinding, ChartSource, NamedRange};
        let mut model = syntra_export::xlsx::xlsx_to_workbook(include_bytes!(
            "../../../../export/tests/fixtures/index-series.xlsx"
        ))
        .unwrap();
        for (name, definition) in [
            ("WindowAlias", "WindowData"),
            (
                "WindowData",
                "INDEX(PrimaryData,1):INDEX(PrimaryData,COUNT(Flags))",
            ),
            ("PrimaryData", "'Q1''s Data'!B2:B8"),
            ("Flags", "Places!B2:B8"),
        ] {
            model
                .named_ranges
                .push(NamedRange::parse(name, definition, &model.sheets).unwrap());
        }
        let report = &mut model.sheets[0];
        report.set_formula(0, 9, "=SUM(WindowAlias)".into());
        let mut chart = report.charts[0].clone();
        let ChartSource::Series(sources) = &mut chart.source else {
            panic!()
        };
        sources[0].values = ChartBinding::Named {
            scope_sheet_id: None,
            name: "WindowAlias".into(),
        };
        let mut data = Book::default();
        data.hydrate(serde_json::to_value(model).unwrap());
        let mut labels = data.clone();
        let check = |b: &Book| {
            assert_eq!(b.numeric(0, 0, 9), Some(30.));
            let dynamic = worksheet_chart_data(b, 0, &chart).unwrap();
            assert_eq!(dynamic.datasets[0].values, [10., 20.]);
            let chart =
                serde_json::from_value(b.content.drawing(0).unwrap().full()["charts"][0].clone())
                    .unwrap();
            let projection = worksheet_chart_data(b, 0, &chart).unwrap();
            assert_eq!(projection.datasets[0].values, [10., 20.]);
            assert_eq!(projection.datasets[1].values, [1., 2., 3.]);
            assert_eq!(projection.labels, ["East", "West", "South"]);
        };
        check(&data);
        data.edit_sheet(
            1,
            SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 1, 1)),
        )
        .unwrap();
        labels
            .edit_sheet(2, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 2)))
            .unwrap();
        check(&data);
        check(&labels);
        let left = data.serialize_raw();
        let right = labels.serialize_raw();
        assert!(
            data.apply_snapshot(right.clone()),
            "{:?}",
            data.conflict_location
        );
        assert!(
            labels.apply_snapshot(left.clone()),
            "{:?}",
            labels.conflict_location
        );
        let names = data.serialize_raw()["named_ranges"].clone();
        assert_eq!(names, labels.serialize_raw()["named_ranges"]);
        for (b, peer) in [(&mut data, right), (&mut labels, left)] {
            check(b);
            b.travel(false);
            assert_eq!(b.serialize_raw()["named_ranges"], peer["named_ranges"]);
            check(b);
            b.travel(true);
            assert_eq!(b.serialize_raw()["named_ranges"], names);
            check(b);
        }
    }

    #[test]
    fn linked_chart_rebases_two_sources_and_undo_keeps_the_other_users_change() {
        use syntra_export::xlsx::xlsx_to_workbook;
        let model = xlsx_to_workbook(include_bytes!(
            "../../../../export/tests/fixtures/linked-series.xlsx"
        ))
        .unwrap();
        let mut inputs = Book::default();
        inputs.hydrate(serde_json::to_value(model).unwrap());
        let mut labels = inputs.clone();
        inputs
            .edit_sheet(
                1,
                SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 1, 1)),
            )
            .unwrap();
        labels
            .edit_sheet(2, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        let left = inputs.serialize_raw();
        let right = labels.serialize_raw();
        assert!(
            inputs.apply_snapshot(right.clone()),
            "{:?}",
            inputs.conflict_location
        );
        assert!(
            labels.apply_snapshot(left.clone()),
            "{:?}",
            labels.conflict_location
        );
        let joined = inputs.serialize_raw()["sheets"].clone();
        assert_eq!(joined, labels.serialize_raw()["sheets"]);
        let series = &joined[0]["charts"][0]["source"]["Series"][1];
        assert_eq!(
            series["values"]["start"],
            serde_json::json!({"row":1,"col":3})
        );
        assert_eq!(
            series["labels"]["start"],
            serde_json::json!({"row":2,"col":0})
        );
        for (b, remote) in [(&mut inputs, right), (&mut labels, left)] {
            b.travel(false);
            assert_eq!(b.serialize_raw()["sheets"], remote["sheets"]);
            b.travel(true);
            assert_eq!(b.serialize_raw()["sheets"], joined);
        }
    }

    #[test]
    fn cross_sheet_chart_history_moves_only_the_referenced_coordinates() {
        use syntra_export::xlsx::xlsx_to_workbook;
        for source in [
            include_bytes!("../../../../export/tests/fixtures/linked-series.xlsx").as_slice(),
            include_bytes!("../../../../export/tests/fixtures/named-series.xlsx").as_slice(),
        ] {
            let model = xlsx_to_workbook(source).unwrap();
            let mut b = Book::default();
            b.hydrate(serde_json::to_value(model).unwrap());
            let start = b.serialize_raw();
            let original = b.content.clone();
            let data = |b: &Book| {
                let chart = serde_json::from_value(
                    b.content.drawing(0).unwrap().full()["charts"][0].clone(),
                )
                .unwrap();
                worksheet_chart_data(b, 0, &chart).unwrap()
            };
            assert_eq!(data(&b).datasets[1].values, [1., 2., 3.]);
            b.edit_sheet(1, SheetEdit::Rename("Input's new".into()))
                .unwrap();
            b.edit_sheet(1, SheetEdit::MoveTo(2)).unwrap();
            b.edit_sheet(
                2,
                SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 1, 1)),
            )
            .unwrap();
            b.edit_sheet(2, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 3, 1)))
                .unwrap();
            b.edit_sheet(1, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 3, 1)))
                .unwrap();
            let edited = b.serialize_raw();
            for _ in 0..2 {
                let live = data(&b);
                assert_eq!(live.datasets[0].name, "Sales");
                assert_eq!(live.datasets[0].values, [10., 20.]);
                assert_eq!(live.datasets[1].values, [1., 2.]);
                assert_eq!(live.labels, ["East", "West"]);
                let base = original.drawing(0).unwrap();
                let next = b.content.drawing(0).unwrap();
                assert_eq!(
                    base.geometry["charts"][0]["anchor_start"],
                    next.geometry["charts"][0]["anchor_start"]
                );
                assert!(Rc::ptr_eq(
                    base.payloads.values().next().unwrap(),
                    next.payloads.values().next().unwrap()
                ));
                for _ in 0..5 {
                    b.travel(false);
                }
                assert_eq!(b.serialize_raw(), start);
                for _ in 0..5 {
                    b.travel(true);
                }
                assert_eq!(b.serialize_raw(), edited);
            }
            b.edit_sheet(2, SheetEdit::Delete).unwrap();
            assert!(data(&b).datasets[0].values.is_empty());
            b.travel(false);
            assert_eq!(b.serialize_raw(), edited);
            assert_eq!(data(&b).datasets[1].values, [1., 2.]);
        }
    }

    #[test]
    fn large_drawing_payloads_stay_shared_through_anchor_and_sheet_edits() {
        let mut model = syntra_doc_engine::Workbook::new("media".into());
        model.add_sheet("other".into());
        let mut doc = serde_json::json!(model);
        let img = uuid::Uuid::new_v4();
        let chart = uuid::Uuid::new_v4();
        doc["sheets"][0]["images"] = serde_json::json!([{
            "id":img,"name":"large","data_url":format!("data:image/png;base64,{}","A".repeat(2_000_000)),
            "anchor_start":{"row":3,"col":2},"drawing":{"offset_x":0.0,"offset_y":0.0,"width":10.0,"height":12.0},
            "rotation":0.0,"crop":[0.0,0.0,0.0,0.0]
        }]);
        doc["sheets"][0]["charts"] = serde_json::json!([{
            "id":chart,"title":"large","chart_type":"Bar",
            "cached_data":{"labels":["x".repeat(1_000_000)],"datasets":[]},
            "source":{"Selection":{"start":{"row":3,"col":1},"end":{"row":6,"col":1}}},
            "anchor_start":{"row":3,"col":2},"anchor_end":{"row":7,"col":4}
        }]);
        let mut b = Book::default();
        b.hydrate(doc.clone());
        let original = b.content.clone();
        let base = original.drawing(0).unwrap();
        let insert = || SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 1));
        b.edit_sheet(1, insert()).unwrap();
        assert!(std::ptr::eq(base, b.content.drawing(0).unwrap()));
        b.edit_sheet(0, insert()).unwrap();
        b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        for _ in 0..2 {
            let next = b.content.drawing(1).unwrap();
            for k in [(img, "data_url"), (chart, "cached_data")] {
                assert!(Rc::ptr_eq(&base.payloads[&k], &next.payloads[&k]));
            }
            assert_eq!(next.geometry["images"][0]["anchor_start"]["row"], 4);
            assert_eq!(
                next.geometry["charts"][0]["source"]["Selection"]["end"]["row"],
                7
            );
            assert!(b.undo.bytes < 12_000);
            for _ in 0..3 {
                b.travel(false);
            }
            assert_eq!(b.serialize_raw(), doc);
            for _ in 0..3 {
                b.travel(true);
            }
        }
        let end = b.serialize_raw();
        let target = b.edit_sheet(1, SheetEdit::Duplicate).unwrap();
        for _ in 0..2 {
            let copy = b.content.drawing(target).unwrap();
            for payload in base.payloads.values() {
                assert!(
                    copy.payloads
                        .values()
                        .any(|other| Rc::ptr_eq(other, payload))
                );
            }
            b.travel(false);
            assert!(b.redo.bytes < 12_000);
            assert_eq!(b.serialize_raw(), end);
            b.travel(true);
        }
        b.travel(false);
        let media = Rc::downgrade(&b.content.drawings[&b.content.records.ids()[1]]);
        b.edit_sheet(1, SheetEdit::Delete).unwrap();
        assert!(b.undo.bytes > 3_000_000);
        b.travel(false);
        assert!(std::ptr::eq(
            b.content.drawing(1).unwrap(),
            media.upgrade().unwrap().as_ref()
        ));
        assert_eq!(b.serialize_raw(), end);
        b.travel(true);
        for i in 0..100 {
            edit(&mut b, i, 1, "evict");
        }
        assert!(media.upgrade().is_none());
        assert!(b.undo.bytes < 32_000);
        doc["sheets"][0]["images"][0]["data_url"] = "x"
            .repeat(syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES)
            .into();
        b.hydrate(doc);
        let rev = b.revision;
        let original = b.content.clone();
        assert!(b.edit_sheet(0, SheetEdit::Delete).is_err());
        assert_eq!(b.revision, rev);
        assert_eq!(b.snapshot.sheets.len(), 2);
        assert!(b.undo.entries.is_empty());
        assert!(std::ptr::eq(
            b.content.drawing(0).unwrap(),
            original.drawing(0).unwrap()
        ));
        assert_eq!(b.content, original);
    }

    #[test]
    fn native_payloads_are_shared_across_undo_and_partition_edits() {
        let mut model = syntra_doc_engine::Workbook::new("native".into());
        model.sheets[0].set_cell(2, 0, CellValue::Text("typed".into()));
        model
            .add_sheet("Other".into())
            .set_cell(1, 0, CellValue::Boolean(true));
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        let base = b.content.clone();
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        assert!(Rc::ptr_eq(
            &base.records[&(0, 2, 0)],
            &b.content.records[&(0, 3, 0)]
        ));
        assert!(std::ptr::eq(
            &base.records[&(1, 1, 0)],
            &b.content.records[&(1, 1, 0)]
        ));
        b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        assert!(std::ptr::eq(
            &base.records[&(1, 1, 0)],
            &b.content.records[&(0, 1, 0)]
        ));
        b.travel(false);
        b.travel(false);
        assert_eq!(b.serialize_raw(), base.document());
    }
    pub(super) fn saved_peer(b: &mut Book) -> Book {
        let base = b.serialize_raw();
        b.observe_commit(base.clone(), Some(b.revision));
        let mut remote = Book::default();
        remote.hydrate(base);
        remote
    }

    #[test]
    fn saved_sort_carries_deleted_row_identity_across_earlier_axes() {
        for axis in [SheetAxis::Row, SheetAxis::Column] {
            for insert in [false, true] {
                let mut b = book();
                for (r, text) in ["A", "B", "C"].into_iter().enumerate() {
                    edit(&mut b, r as u32 + 1, 1, text);
                }
                let command = if insert {
                    AxisEdit::insert(axis, 0, 1)
                } else {
                    AxisEdit::delete(axis, 0, 1)
                };
                b.edit_sheet(0, SheetEdit::Axis(command)).unwrap();
                let (r, c) = match (axis, insert) {
                    (SheetAxis::Row, true) => (2, 1),
                    (SheetAxis::Row, false) => (0, 1),
                    (SheetAxis::Column, true) => (1, 2),
                    (SheetAxis::Column, false) => (1, 0),
                };
                b.permute_rows(0, HashMap::from([(r, r + 1), (r + 1, r + 2), (r + 2, r)]));
                let mut peer = saved_peer(&mut b);
                peer.edit_sheet(
                    0,
                    SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, r + 1, 1)),
                )
                .unwrap();
                edit(&mut peer, r, c + 1, "peer");
                assert!(b.apply_snapshot(peer.serialize_raw()));
                assert_eq!(b.undo.entries.len(), 4);
                b.travel(false);
                assert_eq!(b.display(0, r, c), "B");
                b.travel(false);
                assert_eq!(b.display(0, 1, 1), "B");
                assert_eq!(b.display(0, 2, 1), "C");
                assert_eq!(b.display(0, 2, 2), "peer");
                b.travel(false);
                b.travel(false);
                assert_eq!(b.display(0, 1, 1), "");
                assert_eq!(b.display(0, 2, 1), "");
                for _ in 0..4 {
                    b.travel(true);
                }
                assert_eq!(b.display(0, r, c), "C");
                assert_eq!(b.display(0, r + 1, c), "B");
                assert_eq!(b.display(0, r, c + 1), "peer");
                assert!(!b.snapshot.cells.iter().any(|(_, value)| value == "A"));
            }
        }
    }

    #[test]
    fn replay_mismatch_keeps_only_safe_suffix_and_explains_cut() {
        let mut b = book();
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 1)))
            .unwrap();
        // Simulate an untracked value in a row the saved inverse would erase.
        b.snapshot.cells.insert((0, 1, 0), "protected".into());
        edit(&mut b, 2, 0, "later");
        let mut peer = saved_peer(&mut b);
        peer.edit_sheet(
            0,
            SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 0, 1)),
        )
        .unwrap();
        edit(&mut peer, 0, 0, "remote");
        assert!(b.apply_snapshot(peer.serialize_raw()));
        assert_eq!(b.undo.notice, Some("calc.history_cells"));
        assert_eq!(b.undo.entries.len(), 1);
        b.travel(false);
        b.travel(false);
        assert_eq!(b.display(0, 1, 1), "protected");
        assert_eq!(b.display(0, 0, 0), "remote");
        assert_eq!(b.display(0, 2, 1), "");
        b.hydrate(peer.serialize_raw());
        assert_eq!(b.undo.notice, None);
    }

    pub(super) fn split_axis_book(axis: SheetAxis, gaps: &[u32]) -> Book {
        let mut b = book();
        edit(&mut b, 5, 5, "40");
        edit(&mut b, 0, 0, "=F6+2");
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(axis, 2, 4)))
            .unwrap();
        let mut remote = saved_peer(&mut b);
        for &at in gaps {
            remote
                .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(axis, at, 1)))
                .unwrap();
            let (r, c) = if axis == SheetAxis::Row {
                (at, 1)
            } else {
                (1, at)
            };
            edit(&mut remote, r, c, &at.to_string());
        }
        assert!(b.apply_snapshot(remote.serialize_raw()));
        b
    }

    #[test]
    fn split_axis_reprojects_redo_and_remote_formula() {
        for axis in [SheetAxis::Row, SheetAxis::Column] {
            let mut b = split_axis_book(axis, &[3, 5]);
            b.travel(false);
            let mut peer = saved_peer(&mut b);
            peer.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(axis, 0, 1)))
                .unwrap();
            edit(
                &mut peer,
                0,
                0,
                if axis == SheetAxis::Row {
                    "=F9+3"
                } else {
                    "=I6+3"
                },
            );
            assert!(b.apply_snapshot(peer.serialize_raw()));
            assert_eq!(b.redo.entries.len(), 1);
            b.travel(true);
            assert_eq!(b.display(0, 0, 0), "43");
            let text = if axis == SheetAxis::Row {
                "=F13+3"
            } else {
                "=M6+3"
            };
            assert_eq!(b.snapshot.cells.get(&(0, 0, 0)).unwrap(), text);
            b.travel(false);
            assert_eq!(b.display(0, 0, 0), "43");
        }
    }

    #[test]
    fn split_axis_keeps_remote_gaps_atomic() {
        for axis in [SheetAxis::Row, SheetAxis::Column] {
            let rows = axis == SheetAxis::Row;
            for gaps in [&[3][..], &[4], &[5], &[5, 3], &[3, 5, 7]] {
                let mut b = split_axis_book(axis, gaps);
                let n = gaps.len() as u32;
                let mut peer: Vec<_> = Vec::new();
                for &gap in gaps {
                    for (at, _) in &mut peer {
                        if *at >= gap {
                            *at += 1;
                        }
                    }
                    peer.push((gap, gap.to_string()));
                }
                peer.sort();
                let before = b.snapshot.clone();
                assert_eq!(b.undo.entries.len(), 3);
                for _ in 0..2 {
                    b.travel(false);
                    assert_eq!(b.redo.entries.len(), 1);
                    for (i, (_, value)) in peer.iter().enumerate() {
                        let at = 2 + i as u32;
                        let (r, c) = if rows { (at, 1) } else { (1, at) };
                        assert_eq!(&b.display(0, r, c), value);
                    }
                    let reference = if rows {
                        format!("=F{}+2", 6 + n)
                    } else {
                        format!("={}6+2", (b'F' + n as u8) as char)
                    };
                    assert_eq!(b.snapshot.cells.get(&(0, 0, 0)), Some(&reference));
                    assert_eq!(b.display(0, 0, 0), "42");
                    b.travel(true);
                    assert!(b.snapshot == before);
                }
                b.travel(false);
                b.travel(false);
                b.travel(false);
                assert_eq!(b.snapshot.cells.iter().count(), gaps.len());
            }
        }
    }

    #[test]
    fn saved_axis_history_survives_peer_edits_on_both_stacks() {
        for axis in [SheetAxis::Row, SheetAxis::Column] {
            let point = |n| {
                if axis == SheetAxis::Row {
                    (n, 0)
                } else {
                    (0, n)
                }
            };
            for insert in [false, true] {
                for redo in [false, true] {
                    let mut b = book();
                    let mut write = |n, value| {
                        let (r, c) = point(n);
                        edit(&mut b, r, c, value);
                    };
                    write(1, "removed");
                    write(3, "original");
                    let command = if insert {
                        AxisEdit::insert(axis, 2, 1)
                    } else {
                        AxisEdit::delete(axis, 2, 1)
                    };
                    b.edit_sheet(0, SheetEdit::Axis(command)).unwrap();
                    if redo {
                        b.travel(false);
                    }
                    let mut remote = saved_peer(&mut b);
                    remote
                        .edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(axis, 1, 1)))
                        .unwrap();
                    remote
                        .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(axis, 0, 2)))
                        .unwrap();
                    edit(&mut remote, 0, 0, "peer");
                    assert!(b.apply_snapshot(remote.serialize_raw()));
                    let value = |b: &Book, n| {
                        let (r, c) = point(n);
                        b.display(0, r, c)
                    };
                    if redo {
                        b.travel(true);
                    }
                    assert_eq!(value(&b, if insert { 5 } else { 3 }), "original");
                    b.travel(false);
                    assert_eq!(value(&b, 4), "original");
                    b.travel(false);
                    assert_eq!(value(&b, 4), "");
                    assert!(b.undo.entries.is_empty());
                    b.travel(true);
                    b.travel(true);
                    assert_eq!(value(&b, 0), "peer");
                    assert_eq!(value(&b, if insert { 5 } else { 3 }), "original");
                    assert!(!b.snapshot.cells.iter().any(|(_, v)| v == "removed"));
                }
            }
        }
    }

    #[test]
    fn split_axis_all_four_row_orders_and_peer_intervals() {
        // Permutation and deletion oracle uses only original row identities.
        for code in 0..24 {
            let mut digits = code;
            let mut sorted = [1u32, 2, 3, 4];
            for i in (1..4).rev() {
                sorted.swap(i, digits % (i + 1));
                digits /= i + 1;
            }
            for first in 0..4 {
                for last in first..4 {
                    let mut b = book();
                    for n in 1..=5 {
                        edit(&mut b, n, 0, &n.to_string());
                    }
                    b.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 2, 1)))
                        .unwrap();
                    b.permute_rows(
                        0,
                        sorted
                            .iter()
                            .enumerate()
                            .map(|(i, &r)| (r, i as u32 + 1))
                            .filter(|(a, b)| a != b)
                            .collect(),
                    );
                    let mut peer = saved_peer(&mut b);
                    peer.edit_sheet(
                        0,
                        SheetEdit::Axis(AxisEdit::delete(
                            SheetAxis::Row,
                            first as u32 + 1,
                            (last - first + 1) as u32,
                        )),
                    )
                    .unwrap();
                    assert!(b.apply_snapshot(peer.serialize_raw()));
                    let end = b.snapshot.clone();
                    let mut order = sorted.to_vec();
                    order.drain(first..=last);
                    if !order.is_sorted() {
                        b.travel(false);
                    }
                    b.travel(false);
                    let mut values: Vec<_> = order
                        .iter()
                        .map(|&r| if r > 1 { r + 1 } else { r })
                        .collect();
                    values.push(2);
                    values.sort();
                    let got: Vec<_> = (1..=values.len())
                        .map(|r| b.display(0, r as u32, 0))
                        .collect();
                    assert_eq!(
                        got,
                        values.iter().map(u32::to_string).collect::<Vec<_>>(),
                        "permutation {sorted:?} delete {first}..={last}"
                    );
                    assert_eq!(b.undo.entries.len(), values.len());
                    for _ in 0..values.len() {
                        b.travel(false);
                    }
                    assert_eq!(b.snapshot.cells.iter().count(), 0);
                    while !b.redo.entries.is_empty() {
                        b.travel(true);
                    }
                    assert!(end == b.snapshot);
                }
            }
        }
    }

    #[test]
    fn split_axis_sort_and_restore_deleted_rows_in_original_order() {
        for deleted in 1..=3 {
            let mut b = book();
            for (i, value) in ["A", "local", "B", "C", "D", "end"].iter().enumerate() {
                edit(&mut b, i as u32 + 1, 0, value);
            }
            edit(&mut b, 0, 2, "=A7");
            b.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 2, 1)))
                .unwrap();
            b.permute_rows(0, HashMap::from([(1, 2), (2, 3), (3, 4), (4, 1)]));
            let mut peer = saved_peer(&mut b);
            peer.edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, deleted, 2)),
            )
            .unwrap();
            assert!(b.apply_snapshot(peer.serialize_raw()));
            let merged = b.snapshot.clone();
            if deleted != 1 {
                b.travel(false);
            }
            b.travel(false);
            let expected = match deleted {
                1 => ["local", "B", "C", "end"],
                2 => ["local", "C", "D", "end"],
                _ => ["A", "local", "D", "end"],
            };
            let actual = [1, 2, 3, 4].map(|r| b.display(0, r, 0));
            assert_eq!(actual, expected, "peer starting at {deleted}");
            assert_eq!(b.snapshot.cells[&(0, 0, 2)], "=A5");
            assert_eq!(b.undo.entries.len(), 5);
            for _ in 0..5 {
                b.travel(false);
            }
            assert_eq!(b.snapshot.cells.iter().count(), 0);
            while !b.redo.entries.is_empty() {
                b.travel(true);
            }
            assert!(merged == b.snapshot);
        }
    }

    #[test]
    fn split_axis_sort_moves_inserted_row_across_peer_deletion() {
        for deleted in 1..=3 {
            let mut b = book();
            edit(&mut b, 1, 0, "A");
            edit(&mut b, 2, 0, "B");
            b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 2, 1)))
                .unwrap();
            edit(&mut b, 2, 0, "local");
            b.permute_rows(0, HashMap::from([(1, 2), (2, 3), (3, 1)]));
            let mut peer = saved_peer(&mut b);
            peer.edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, deleted, 1)),
            )
            .unwrap();
            edit(&mut peer, 1, 1, "peer");
            assert!(b.apply_snapshot(peer.serialize_raw()));
            let merged = b.snapshot.clone();
            if deleted != 1 {
                b.travel(false);
            }
            if deleted != 3 {
                b.travel(false);
                b.travel(false);
            }
            let values = match deleted {
                1 => vec!["A"],
                2 => vec!["B"],
                _ => vec!["A", "B"],
            };
            assert_eq!(b.undo.entries.len(), values.len(), "deleted {deleted}");
            for (i, name) in values.iter().enumerate() {
                assert_eq!(&b.display(0, 1 + i as u32, 0), name);
            }
            let peer_row = if deleted == 3 { 2 } else { 1 };
            assert_eq!(b.display(0, peer_row, 1), "peer");
            for _ in 0..values.len() {
                b.travel(false);
            }
            assert_eq!(b.snapshot.cells.iter().count(), 1);
            while !b.redo.entries.is_empty() {
                b.travel(true);
            }
            assert!(b.snapshot == merged);
        }
    }

    #[test]
    fn split_axis_restores_a_full_history_of_alternating_rows() {
        let count = edit_history::HISTORY_LIMIT as u32;
        let mut b = book();
        for row in 0..=2 * count {
            edit(&mut b, row, 0, &row.to_string());
        }
        for n in (0..count).rev() {
            b.edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 2 * n + 1, 1)),
            )
            .unwrap();
        }
        let mut peer = saved_peer(&mut b);
        peer.edit_sheet(
            0,
            SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 0, count + 1)),
        )
        .unwrap();
        let remote = peer.serialize_raw();
        edit_history::AXIS_REPLAYS.with(|v| v.set(0));
        let started = std::time::Instant::now();
        assert!(b.apply_snapshot(remote));
        let visits = edit_history::AXIS_REPLAYS.with(|v| v.get());
        eprintln!(
            "alternating rows: {visits} axis replays in {:?}",
            started.elapsed()
        );
        assert_eq!(visits, count as usize);
        assert_eq!(b.undo.entries.len(), count as usize);
        for n in 0..count {
            b.travel(false);
            assert_eq!(b.display(0, n, 0), (2 * n + 1).to_string());
        }
        for _ in 0..count {
            b.travel(true);
        }
        assert_eq!(b.snapshot.cells.iter().count(), 0);
    }

    #[test]
    fn split_axis_restores_only_local_deletions_inside_peer_range() {
        for axis in [SheetAxis::Row, SheetAxis::Column] {
            let rows = axis == SheetAxis::Row;
            let point = |n| if rows { (n, 1) } else { (1, n) };
            for nested in [false, true] {
                let mut b = book();
                for n in 1..=7 {
                    let (r, c) = point(n);
                    edit(&mut b, r, c, &n.to_string());
                }
                edit(&mut b, 0, 0, if rows { "=B8+1" } else { "=H2+1" });
                if nested {
                    b.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(axis, 5, 1)))
                        .unwrap();
                }
                b.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(axis, 2, 2)))
                    .unwrap();
                let mut peer = saved_peer(&mut b);
                peer.edit_sheet(
                    0,
                    SheetEdit::Axis(AxisEdit::delete(axis, 1, if nested { 3 } else { 4 })),
                )
                .unwrap();
                assert!(b.apply_snapshot(peer.serialize_raw()));
                let check = |b: &Book, values: &[u32]| {
                    assert_eq!(b.snapshot.cells.iter().count(), values.len() + 1);
                    for (i, value) in values.iter().enumerate() {
                        let (r, c) = point(i as u32 + 1);
                        assert_eq!(b.display(0, r, c), value.to_string());
                    }
                    assert_eq!(b.display(0, 0, 0), "8");
                };
                check(&b, &[7]);
                b.travel(false);
                check(&b, &[2, 3, 7]);
                if nested {
                    b.travel(false);
                    check(&b, &[2, 3, 5, 7]);
                    b.travel(true);
                    check(&b, &[2, 3, 7]);
                }
                b.travel(true);
                check(&b, &[7]);
                while !b.undo.entries.is_empty() {
                    b.travel(false);
                }
                assert_eq!(b.snapshot.cells.iter().count(), 0);
            }
        }
    }

    #[test]
    fn restoring_a_saved_deletion_keeps_only_local_payload_and_rewrites_references() {
        let mut b = book();
        edit(&mut b, 0, 0, "doomed");
        edit(&mut b, 1, 0, "keep");
        edit(&mut b, 2, 0, "=A2");
        edit(&mut b, 3, 0, "=A1");
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 2, 1)))
            .unwrap();
        let mut peer = saved_peer(&mut b);
        peer.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 0, 1)))
            .unwrap();
        assert!(b.apply_snapshot(peer.serialize_raw()));
        b.travel(false);
        assert_eq!(b.display(0, 0, 0), "keep");
        assert_eq!(b.snapshot.cells[&(0, 1, 0)], "=A1");
        assert!(b.snapshot.cells[&(0, 2, 0)].contains("#REF!"));
        assert!(!b.snapshot.cells.iter().any(|(_, v)| v == "doomed"));
        b.travel(true);
        assert!(b.snapshot.cells[&(0, 1, 0)].contains("#REF!"));
    }

    #[test]
    fn remote_removal_of_inserted_rows_elides_redundant_inverse() {
        let mut b = book();
        edit(&mut b, 4, 0, "old");
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 2, 2)))
            .unwrap();
        edit(&mut b, 2, 0, "deleted");
        let mut remote = saved_peer(&mut b);
        remote
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 2, 2)))
            .unwrap();
        assert!(b.apply_snapshot(remote.serialize_raw()));
        assert_eq!(b.undo.entries.len(), 1);
        b.travel(false);
        assert_eq!(b.display(0, 4, 0), "");
        b.travel(true);
        assert_eq!(b.display(0, 4, 0), "old");
        assert_eq!(b.display(0, 2, 0), "");
    }

    #[test]
    fn saved_merge_history_tracks_axis_changes_on_both_stacks() {
        for redo in [false, true] {
            let mut b = book();
            edit(&mut b, 4, 0, "earlier");
            b.change_merge(
                0,
                MergedRange {
                    start: (0, 0),
                    end: (2, 1),
                },
                false,
            );
            if redo {
                b.travel(false);
            }
            let mut remote = saved_peer(&mut b);
            remote
                .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 2)))
                .unwrap();
            assert!(b.apply_snapshot(remote.serialize_raw()));
            if redo {
                b.travel(true);
            }
            assert_eq!(b.snapshot.merged_cells[&0][0].end, (4, 1));
            b.travel(false);
            assert!(!b.snapshot.merged_cells.contains_key(&0));
            b.travel(false);
            assert_eq!(b.display(0, 6, 0), "");
            b.travel(true);
            b.travel(true);
            assert_eq!(b.display(0, 6, 0), "earlier");
            assert_eq!(b.snapshot.merged_cells[&0][0].end, (4, 1));
        }
    }

    #[test]
    fn deleted_merge_and_sort_do_not_revive_removed_records() {
        let mut b = book();
        for (r, v) in ["A", "B", "C"].into_iter().enumerate() {
            edit(&mut b, r as u32, 0, v);
        }
        b.permute_rows(0, HashMap::from([(0, 1), (1, 2), (2, 0)]));
        b.change_merge(
            0,
            MergedRange {
                start: (1, 2),
                end: (1, 3),
            },
            false,
        );
        let mut remote = saved_peer(&mut b);
        remote
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 1, 1)))
            .unwrap();
        edit(&mut remote, 0, 1, "peer");
        assert!(b.apply_snapshot(remote.serialize_raw()));
        assert_eq!(b.undo.entries.len(), 3);
        let values = |b: &Book| [b.display(0, 0, 0), b.display(0, 1, 0)];
        assert_eq!(values(&b), ["C", "B"]);
        b.travel(false);
        assert_eq!(values(&b), ["B", "C"]);
        assert_eq!(b.display(0, 1, 1), "peer");
        b.travel(false);
        assert_eq!(values(&b), ["B", ""]);
        b.travel(false);
        assert_eq!(values(&b), ["", ""]);
        for _ in 0..3 {
            b.travel(true);
        }
        assert_eq!(values(&b), ["C", "B"]);
        assert_eq!(b.display(0, 0, 1), "peer");
        assert!(!b.snapshot.merged_cells.contains_key(&0));
    }

    #[test]
    fn saved_sort_survives_deleting_first_column() {
        let mut b = book();
        edit(&mut b, 1, 1, "old");
        b.permute_rows(0, HashMap::from([(0, 1), (1, 0)]));
        let mut remote = saved_peer(&mut b);
        remote
            .edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::delete(SheetAxis::Column, 0, 1)),
            )
            .unwrap();
        assert!(b.apply_snapshot(remote.serialize_raw()));
        b.travel(false);
        assert_eq!(b.display(0, 1, 0), "old");
        b.travel(false);
        assert_eq!(b.display(0, 1, 0), "");
    }

    #[test]
    fn saved_sort_and_earlier_edits_survive_remote_insert_on_both_stacks() {
        for redo in [false, true] {
            let mut b = book();
            edit(&mut b, 2, 0, "old");
            b.permute_rows(0, HashMap::from([(0, 2), (2, 0)]));
            if redo {
                b.travel(false);
            }
            let base = b.serialize_raw();
            b.observe_commit(base.clone(), Some(b.revision));
            let mut peer = Book::default();
            peer.hydrate(base);
            peer.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 2)))
                .unwrap();
            edit(&mut peer, 1, 0, "inserted");
            edit(&mut peer, if redo { 4 } else { 0 }, 1, "peer");
            assert!(b.apply_snapshot(peer.serialize_raw()));
            if redo {
                b.travel(true);
            }
            assert_eq!(b.display(0, 0, 0), "old");
            b.travel(false);
            assert_eq!(b.display(0, 4, 0), "old");
            assert_eq!(b.display(0, 4, 1), "peer");
            b.travel(false);
            assert_eq!(b.display(0, 4, 0), "");
            assert_eq!(b.display(0, 1, 0), "inserted");
            b.travel(true);
            b.travel(true);
            assert_eq!(b.display(0, 0, 1), "peer");
            assert_eq!(b.display(0, 0, 0), "old");
        }
    }

    #[test]
    fn concurrent_sort_and_insert_converge_and_undo_only_local_commands() {
        let mut sorted = book();
        let mut inserted = sorted.clone();
        edit(&mut sorted, 2, 2, "moved");
        sorted.permute_rows(0, HashMap::from([(0, 2), (2, 0)]));
        edit(&mut sorted, 2, 3, "later");
        inserted
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 2)))
            .unwrap();
        edit(&mut inserted, 1, 0, "new");
        edit(&mut inserted, 4, 1, "peer");
        let left = sorted.serialize_raw();
        let right = inserted.serialize_raw();
        assert!(sorted.apply_snapshot(right.clone()));
        assert!(inserted.apply_snapshot(left.clone()));
        let combined = sorted.serialize_raw();
        assert_eq!(combined["sheets"], inserted.serialize_raw()["sheets"]);
        assert_eq!(sorted.display(0, 0, 1), "peer");
        assert_eq!(sorted.display(0, 1, 0), "new");
        assert_eq!(sorted.display(0, 0, 2), "moved");
        assert_eq!(sorted.display(0, 4, 3), "later");
        for (mut branch, peer) in [(sorted, right), (inserted, left)] {
            for _ in 0..3 {
                branch.travel(false);
            }
            assert_eq!(branch.serialize_raw(), peer);
            for _ in 0..3 {
                branch.travel(true);
            }
            assert_eq!(branch.serialize_raw()["sheets"], combined["sheets"]);
        }
    }

    #[test]
    fn large_sort_replays_across_insert_and_preserves_peer_edits() {
        let mut a = book();
        let mut b = a.clone();
        edit(&mut a, 0, 0, "first");
        a.permute_rows(0, (0..8192).map(|i| (i, 8191 - i)).collect());
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 1)))
            .unwrap();
        edit(&mut b, 1, 0, "added");
        edit(&mut b, 8192, 1, "peer");
        let left = a.serialize_raw();
        let right = b.serialize_raw();
        assert!(a.apply_snapshot(right.clone()));
        assert!(b.apply_snapshot(left));
        assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
        assert_eq!(a.display(0, 8192, 0), "first");
        assert_eq!(a.display(0, 1, 0), "added");
        assert_eq!(a.display(0, 0, 1), "peer");
        a.travel(false);
        a.travel(false);
        assert_eq!(a.serialize_raw(), right);
    }

    #[test]
    fn overlapping_sorts_apply_shared_cycles_once_and_undo_only_private_cycles() {
        for subset in [false, true] {
            let mut a = book();
            for row in 0..6 {
                edit(&mut a, row, 0, &format!("r{row}"));
            }
            a.hydrate(a.serialize_raw());
            let mut b = a.clone();
            a.permute_rows(0, HashMap::from([(0, 1), (1, 0), (2, 3), (3, 2)]));
            let mut rows = HashMap::from([(0, 1), (1, 0)]);
            if !subset {
                rows.extend([(4, 5), (5, 4)]);
            }
            b.permute_rows(0, rows);
            edit(&mut a, 4, 1, "a");
            edit(&mut b, 2, 2, "b");
            let left = a.serialize_raw();
            let right = b.serialize_raw();
            assert!(a.apply_snapshot(right.clone()));
            assert!(b.apply_snapshot(left.clone()));
            assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
            assert_eq!(a.display(0, 0, 0), "r1");
            assert_eq!(a.display(0, 3, 2), "b");
            assert_eq!(a.display(0, if subset { 4 } else { 5 }, 1), "a");
            a.travel(false);
            a.travel(false);
            b.travel(false);
            if !subset {
                b.travel(false);
            }
            assert_eq!(a.serialize_raw(), right);
            assert_eq!(b.serialize_raw(), left);
        }
    }

    #[test]
    fn identical_sorts_keep_pre_and_post_edits_but_cannot_undo_peer_sort() {
        let mut a = book();
        let mut b = a.clone();
        edit(&mut a, 1, 0, "before");
        for branch in [&mut a, &mut b] {
            branch.permute_rows(0, HashMap::from([(0, 1), (1, 0)]));
        }
        edit(&mut a, 2, 0, "after");
        edit(&mut b, 0, 1, "peer");
        let left = a.serialize_raw();
        let right = b.serialize_raw();
        assert!(a.apply_snapshot(right.clone()));
        assert!(b.apply_snapshot(left));
        assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
        assert_eq!(a.display(0, 0, 0), "before");
        a.travel(false);
        assert_eq!(a.display(0, 2, 0), "");
        a.travel(false);
        assert_eq!(a.serialize_raw(), right);
        assert!(a.undo.entries.is_empty());
    }

    fn three_tabs() -> Book {
        let mut model = syntra_doc_engine::Workbook::new("delete".into());
        model.sheets[0].name = "Source".into();
        model.sheets[0].set_cell(0, 0, CellValue::Number(3.0));
        model
            .add_sheet("Report".into())
            .set_formula(0, 0, "Source!A1".into());
        model.add_sheet("Third".into());
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        b
    }

    #[test]
    fn delete_conflicts_with_writes_on_removed_tab_and_changed_dependents() {
        for (si, row, value) in [(0, 2, "lost"), (1, 0, "replacement"), (1, 2, "=Source!A1")] {
            let mut a = three_tabs();
            let mut b = a.clone();
            a.edit_sheet(0, SheetEdit::Delete).unwrap();
            b.checkpoint_cells([(si, row, 0)]);
            b.snapshot.cells.insert((si, row, 0), value.into());
            let left = a.serialize_raw();
            let right = b.serialize_raw();
            assert!(!a.apply_snapshot(right.clone()));
            assert!(!b.apply_snapshot(left.clone()));
            assert_eq!(a.serialize_raw(), left);
            assert_eq!(b.serialize_raw(), right);
            for branch in [&a, &b] {
                let location = branch.conflict_location.as_deref().unwrap();
                assert!(location.contains("delete Source"), "{location}");
                let owner = if si == 0 { "Source" } else { "Report" };
                assert!(
                    location.contains(&format!("{owner}!A{}", row + 1)),
                    "{location}"
                );
            }
            assert_eq!(a.conflict, Some(right));
        }
    }

    #[test]
    fn deleting_one_tab_keeps_unrelated_edits_and_undo_on_both_sides() {
        let mut a = three_tabs();
        let mut b = a.clone();
        a.edit_sheet(0, SheetEdit::Delete).unwrap();
        b.checkpoint_cells([(1, 2, 0)]);
        b.snapshot.cells.insert((1, 2, 0), "peer".into());
        let left = a.serialize_raw();
        let right = b.serialize_raw();
        assert!(a.apply_snapshot(right.clone()));
        assert!(b.apply_snapshot(left.clone()));
        let joined = a.serialize_raw();
        assert_eq!(joined["sheets"], b.serialize_raw()["sheets"]);
        assert_eq!(a.display(0, 2, 0), "peer");
        assert!(b.snapshot.cells[&(0, 0, 0)].contains("#REF!"));
        for (mut branch, peer) in [(a, right), (b, left)] {
            branch.travel(false);
            assert_eq!(branch.serialize_raw(), peer);
            branch.travel(true);
            assert_eq!(branch.serialize_raw()["sheets"], joined["sheets"]);
        }
    }

    #[test]
    fn deleting_a_tab_commutes_with_a_move_or_insertion_on_another_tab() {
        for command in [
            SheetEdit::MoveTo(0),
            SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 2)),
        ] {
            let mut a = three_tabs();
            let mut b = a.clone();
            a.edit_sheet(0, SheetEdit::Delete).unwrap();
            b.edit_sheet(2, command).unwrap();
            let left = a.serialize_raw();
            let right = b.serialize_raw();
            assert!(a.apply_snapshot(right.clone()));
            assert!(b.apply_snapshot(left.clone()));
            assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
            for (mut branch, peer) in [(a, right), (b, left)] {
                branch.travel(false);
                assert_eq!(branch.serialize_raw(), peer);
            }
        }
    }

    #[test]
    fn concurrent_deletes_cannot_remove_the_last_tab() {
        let mut a = three_tabs();
        a.edit_sheet(2, SheetEdit::Delete).unwrap();
        a.observe_commit(a.serialize_raw(), Some(a.revision));
        let mut b = a.clone();
        a.edit_sheet(0, SheetEdit::Delete).unwrap();
        b.edit_sheet(1, SheetEdit::Delete).unwrap();
        let left = a.serialize_raw();
        let right = b.serialize_raw();
        assert!(!a.apply_snapshot(right.clone()));
        assert!(!b.apply_snapshot(left.clone()));
        assert_eq!(a.serialize_raw(), left);
        assert_eq!(b.serialize_raw(), right);
    }

    #[test]
    fn concurrent_deletes_follow_ids_and_never_restore_peer_tab() {
        for second in [0, 2] {
            let mut a = three_tabs();
            let mut b = a.clone();
            a.edit_sheet(0, SheetEdit::Delete).unwrap();
            b.edit_sheet(second, SheetEdit::Delete).unwrap();
            let left = a.serialize_raw();
            let right = b.serialize_raw();
            assert!(a.apply_snapshot(right.clone()));
            assert!(b.apply_snapshot(left.clone()));
            assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
            for (mut branch, peer) in [(a, right), (b, left)] {
                branch.travel(false);
                assert_eq!(branch.serialize_raw(), peer);
            }
        }
    }

    #[test]
    fn disjoint_permutations_merge_but_overlapping_and_invalid_ones_conflict() {
        for (row, expected) in [(2, true), (1, false)] {
            let mut a = book();
            let mut b = a.clone();
            a.permute_rows(0, HashMap::from([(0, 1), (1, 0)]));
            b.permute_rows(0, HashMap::from([(row, 3), (3, row)]));
            let before = a.serialize_raw();
            assert_eq!(a.apply_snapshot(b.serialize_raw()), expected);
            if !expected {
                assert_eq!(a.serialize_raw(), before);
            }
        }
        let mut a = book();
        let mut b = a.clone();
        edit(&mut a, 1, 1, "local");
        b.permute_rows(0, HashMap::from([(0, 1), (1, 0)]));
        let mut bad = b.serialize_raw();
        bad["collaboration_structure"][0]["op"]["Rows"] = serde_json::json!({"0":1,"2":1});
        assert!(!a.apply_snapshot(bad));
        assert_eq!(a.display(0, 1, 1), "local");
    }
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn scoped_names_follow_sheet_identity_through_history_and_worker_recalculation() {
        use super::calculation::{CalculationInput, decode};
        use syntra_export::xlsx::xlsx_to_workbook;
        let model = xlsx_to_workbook(include_bytes!(
            "../../../../export/tests/fixtures/scopes.xlsx"
        ))
        .unwrap();
        let mut book = Book::default();
        book.hydrate(serde_json::json!(model));
        assert_eq!(book.numeric(0, 0, 1), Some(5.));
        assert_eq!(
            book.alignment_class((0, 0, 1), "General"),
            " cell-align-right"
        );
        assert_eq!(book.alignment_class((0, 0, 1), "left"), " cell-align-left");
        book.edit_sheet(1, SheetEdit::MoveTo(0)).unwrap();
        book.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        let copy = book.edit_sheet(1, SheetEdit::Duplicate).unwrap();
        assert_eq!(book.content.named_ranges().len(), 6);
        book.checkpoint_cells([(copy, 0, 0)]);
        book.snapshot.cells.insert((copy, 0, 0), "12".into());
        assert_eq!(book.numeric(copy, 0, 1), Some(15.));
        assert_eq!(book.numeric(1, 0, 1), Some(5.));
        assert_eq!(book.numeric(2, 0, 1), Some(72.));
        let input = CalculationInput::from_workbook(&book.snapshot, &book.content);
        assert!(input.needs_worker());
        let worker = decode::<CalculationInput>(&serde_json::to_vec(&input).unwrap()).unwrap();
        let results: HashMap<_, _> = worker.calculate(4096).unwrap().into_iter().collect();
        assert!(matches!(results[&(0, 1, 1)], CellValue::Number(18.)));
        assert!(matches!(results[&(copy, 0, 2)], CellValue::Number(8.)));
        book.edit_sheet(0, SheetEdit::Delete).unwrap();
        assert_eq!(book.content.named_ranges().len(), 5);
        assert_eq!(book.display(0, 0, 2), "#ERR: #REF!");
        book.travel(false);
        assert_eq!(book.numeric(copy, 0, 2), Some(8.));
        book.travel(true);
        assert_eq!(book.display(0, 0, 2), "#ERR: #REF!");
        for _ in 0..5 {
            book.travel(false);
        }
        assert_eq!(book.numeric(0, 0, 2), Some(8.));
        assert_eq!(book.numeric(1, 0, 1), Some(18.));
        assert_eq!(book.content.named_ranges().len(), 4);
    }

    #[test]
    fn concurrent_axis_deletes_merge_intervals_and_undo_only_private_parts() {
        for axis in [SheetAxis::Row, SheetAxis::Column] {
            let point = |i| {
                if axis == SheetAxis::Row {
                    (0, i, 0)
                } else {
                    (0, 0, i)
                }
            };
            let mut base = book();
            for i in 0..8 {
                base.snapshot.cells.insert(point(i), format!("v{i}"));
            }
            base.hydrate(base.serialize_raw());
            for a in 0..5 {
                for b in 0..5 {
                    for n in 1..=3 {
                        let mut x = base.clone();
                        let mut y = base.clone();
                        x.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(axis, a, 2)))
                            .unwrap();
                        y.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(axis, b, n)))
                            .unwrap();
                        let left = x.serialize_raw();
                        let right = y.serialize_raw();
                        assert!(x.apply_snapshot(right.clone()));
                        assert!(y.apply_snapshot(left.clone()));
                        let joined = x.serialize_raw();
                        assert_eq!(joined["sheets"], y.serialize_raw()["sheets"]);
                        let survivors =
                            (0..8).filter(|i| !(a..a + 2).contains(i) && !(b..b + n).contains(i));
                        for (dest, source) in survivors.enumerate() {
                            assert_eq!(x.snapshot.cells[&point(dest as u32)], format!("v{source}"));
                        }
                        for (mut branch, peer) in [(x, right), (y, left)] {
                            branch.travel(false);
                            assert_eq!(branch.serialize_raw(), peer);
                            branch.travel(true);
                            assert_eq!(branch.serialize_raw()["sheets"], joined["sheets"]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reports_conflict_in_the_actual_prefix_after_an_earlier_insert() {
        let mut a = book();
        let mut b = a.clone();
        a.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 4)))
            .unwrap();
        a.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 5, 3)))
            .unwrap();
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 2, 1)))
            .unwrap();
        assert!(!a.apply_snapshot(b.serialize_raw()));
        let location = a.conflict_location.unwrap();
        assert!(
            location.contains("delete rows 6:8") && location.contains("insert rows 7:7"),
            "{location}"
        );
    }

    #[test]
    fn insert_on_deletion_boundary_survives_but_interior_is_a_conflict() {
        for axis in [SheetAxis::Row, SheetAxis::Column] {
            for at in 0..6 {
                let mut x = book();
                let mut y = x.clone();
                x.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(axis, 1, 3)))
                    .unwrap();
                y.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(axis, at, 1)))
                    .unwrap();
                let point = |i| {
                    if axis == SheetAxis::Row {
                        (0, i, 0)
                    } else {
                        (0, 0, i)
                    }
                };
                y.checkpoint_cells([point(at)]);
                y.snapshot.cells.insert(point(at), "peer".into());
                let left = x.serialize_raw();
                let right = y.serialize_raw();
                let safe = !(2..4).contains(&at);
                assert_eq!(x.apply_snapshot(right.clone()), safe);
                assert_eq!(y.apply_snapshot(left.clone()), safe);
                if !safe {
                    let location = x.conflict_location.as_deref().unwrap();
                    assert!(location.contains(&x.snapshot.sheets[0]));
                    assert!(
                        location.contains(if axis == SheetAxis::Row {
                            "delete rows 2:4"
                        } else {
                            "delete columns B:D"
                        }),
                        "{location}"
                    );
                    assert_eq!(x.serialize_raw(), left);
                    assert_eq!(y.serialize_raw(), right);
                    continue;
                }
                assert_eq!(x.serialize_raw()["sheets"], y.serialize_raw()["sheets"]);
                assert_eq!(
                    x.snapshot.cells[&point(if at >= 4 { at - 3 } else { at })],
                    "peer"
                );
                x.travel(false);
                assert_eq!(x.serialize_raw(), right);
                y.travel(false);
                y.travel(false);
                assert_eq!(y.serialize_raw(), left);
            }
        }
    }

    #[test]
    fn deletion_checks_peer_writes_in_the_transformed_coordinates() {
        for (row, text, safe) in [
            (3, "lost", false),
            (4, "survivor", true),
            (5, "=A4", false),
            (5, "=A5", true),
            (5, "=\"A4\"", true),
        ] {
            let mut a = book();
            let mut b = a.clone();
            a.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 1, 1)))
                .unwrap();
            b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 2)))
                .unwrap();
            edit(&mut b, row, 1, text);
            let left = a.serialize_raw();
            let right = b.serialize_raw();
            assert_eq!(a.apply_snapshot(right.clone()), safe, "{text}");
            assert_eq!(b.apply_snapshot(left.clone()), safe, "{text}");
            if safe {
                assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
                assert_eq!(
                    a.snapshot.cells[&(0, row - 1, 1)],
                    if text == "=A5" { "=A4" } else { text }
                );
                a.travel(false);
                assert_eq!(a.serialize_raw(), right);
            } else {
                assert_eq!(a.serialize_raw(), left);
                assert_eq!(b.serialize_raw(), right);
            }
        }
    }

    #[test]
    fn concurrent_insertions_project_formulas_and_local_history() {
        for (local, remote) in [(1, 4), (4, 1)] {
            let mut b = book();
            let mut other = b.clone();
            edit(&mut b, 6, 0, "local");
            b.edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, local, 1)),
            )
            .unwrap();
            edit(&mut b, local, 1, "mine");
            other
                .edit_sheet(
                    0,
                    SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, remote, 1)),
                )
                .unwrap();
            edit(&mut other, remote, 2, "peer");
            edit(&mut other, 7, 3, "=A8");
            let saved = other.serialize();
            assert!(b.apply_snapshot(saved.clone()));
            assert!(b.dirty);
            assert_eq!(b.display(0, 8, 0), "local");
            assert_eq!(b.display(0, local + u32::from(remote < local), 1), "mine");
            assert_eq!(b.display(0, remote + u32::from(local < remote), 2), "peer");
            assert_eq!(b.snapshot.cells[&(0, 8, 3)], "=A9");
            let combined = b.serialize_raw();
            for _ in 0..3 {
                b.travel(false);
            }
            assert_eq!(b.serialize(), saved);
            for _ in 0..3 {
                b.travel(true);
            }
            assert_eq!(b.serialize_raw(), combined);
        }
    }
    #[test]
    fn remote_move_preserves_local_insert_across_two_merges() {
        let mut model = syntra_doc_engine::Workbook::new("cross".into());
        model.add_sheet("Other".into());
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        let mut other = b.clone();
        b.edit_sheet(
            0,
            SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 0, 1)),
        )
        .unwrap();
        other.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        edit(&mut other, 1, 0, "other");
        assert!(b.apply_snapshot(other.serialize()));
        other.checkpoint_cells([(1, 2, 1)]);
        other.snapshot.cells.insert((1, 2, 1), "peer".into());
        assert!(b.apply_snapshot(other.serialize()));
        assert_eq!(b.display(0, 1, 0), "other");
        assert_eq!(b.display(1, 2, 2), "peer");
        b.travel(false);
        assert_eq!(b.serialize(), other.serialize());
    }
    #[test]
    fn remote_insert_keeps_literal_and_formula_preimages_distinct() {
        let mut model = syntra_doc_engine::Workbook::new("types".into());
        model.sheets[0].set_cell(0, 0, CellValue::Text("=A5".into()));
        model.sheets[0].set_formula(0, 1, "=A5".into());
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        let mut other = b.clone();
        edit(&mut b, 0, 0, "edited literal");
        edit(&mut b, 0, 1, "edited formula");
        other
            .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        assert!(b.apply_snapshot(other.serialize()));
        b.travel(false);
        b.travel(false);
        let cells = workbook_cells(&b.serialize_raw());
        assert_eq!(cells[&(0, 1, 0)]["value"]["value"], "=A5");
        assert!(cells[&(0, 1, 0)]["formula"].is_null());
        assert_eq!(b.snapshot.cells[&(0, 1, 1)], "=A6");
    }
    #[test]
    fn insert_merge_keeps_pending_cells_on_either_branch() {
        for remote_insert in [false, true] {
            let mut b = book();
            let mut other = b.clone();
            edit(&mut b, 3, 0, "local");
            edit(&mut other, 3, 1, "peer");
            let inserting = if remote_insert { &mut other } else { &mut b };
            inserting
                .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 2, 2)))
                .unwrap();
            assert!(b.apply_snapshot(other.serialize()));
            assert_eq!(b.display(0, 5, 0), "local");
            assert_eq!(b.display(0, 5, 1), "peer");
            if !remote_insert {
                b.travel(false);
            }
            b.travel(false);
            assert_eq!(b.serialize(), other.serialize());
        }
    }
    #[test]
    fn structural_history_reports_branch_and_replay_bounds() {
        let mut b = book();
        let mut peer = b.clone();
        edit(&mut b, 0, 0, "local");
        peer.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 2, 1)))
            .unwrap();
        let source = peer.serialize_raw();
        let single = source["collaboration_structure"][0].clone();
        let verify = |stamp: serde_json::Value, expected: &str| {
            let mut ours = b.clone();
            let mut remote = source.clone();
            remote["collaboration_structure"] = stamp;
            assert!(!ours.apply_snapshot(remote));
            let message = ours.conflict_location.unwrap();
            assert!(
                message.contains("server")
                    && message.contains(expected)
                    && message.contains("unknown"),
                "{message}"
            );
            assert_eq!(ours.snapshot.cells[&(0, 0, 0)], "local");
        };
        verify(serde_json::json!([]), "missing structural history");
        verify(serde_json::json!([null]), "invalid structural step 1");
        verify(
            serde_json::json!(vec![single.clone(); 101]),
            "101 steps exceed limit 100",
        );
        let mut wrong = single.clone();
        wrong["parent"] = serde_json::json!(uuid::Uuid::new_v4());
        verify(serde_json::json!([wrong]), "missing common version");
        let sort = (0..65538).map(|i| (i, i ^ 1)).collect();
        verify(
            snapshot_merge::sort_stamp(&peer, 0, &sort),
            "65538 rows, limit 65536",
        );
        let mut oversized = single;
        oversized["op"] = serde_json::json!({"Rows":sort});
        verify(
            serde_json::json!([oversized]),
            "65538 sort rows exceed limit 65536",
        );
        for _ in 0..100 {
            peer.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 2, 1)))
                .unwrap();
        }
        verify(
            peer.serialize_raw()["collaboration_structure"].clone(),
            "truncated at 100 steps",
        );
    }

    #[test]
    fn excessive_pair_count_identifies_both_branch_ranges() {
        let mut left = book();
        let mut right = left.clone();
        for _ in 0..17 {
            left.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 2, 1)))
                .unwrap();
            right
                .edit_sheet(
                    0,
                    SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 4, 1)),
                )
                .unwrap();
        }
        assert!(!left.apply_snapshot(right.serialize_raw()));
        let message = left.conflict_location.unwrap();
        for part in [
            "289 operation pairs",
            "limit 256",
            "rows 3:3",
            "columns E:E",
            "unknown",
        ] {
            assert!(message.contains(part), "{message}");
        }
    }

    #[test]
    fn invalid_chain_cannot_clobber_pending_edits() {
        let mut b = book();
        let mut other = b.clone();
        edit(&mut b, 2, 1, "local");
        for _ in 0..2 {
            other
                .edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 1)))
                .unwrap();
        }
        let mut incoming = other.serialize();
        incoming["collaboration_structure"][1]["parent"] = serde_json::json!(uuid::Uuid::new_v4());
        let before = b.serialize_raw();
        assert!(!b.apply_snapshot(incoming));
        assert_eq!(b.serialize_raw(), before);
        assert!(b.conflict.is_some());
        assert!(
            b.conflict_location
                .unwrap()
                .contains("broken version link at step 2")
        );
    }
    #[test]
    fn multi_step_inserts_converge_and_undo_preserves_the_other_branch() {
        let mut a = book();
        let mut b = a.clone();
        for (side, text, count) in [(&mut a, "left", 2), (&mut b, "right", 1)] {
            side.edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, count)),
            )
            .unwrap();
            edit(side, 1, 0, text);
            side.edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 1, 1)),
            )
            .unwrap();
            edit(side, 1, 1, text);
        }
        let left = a.serialize();
        let right = b.serialize();
        assert!(a.apply_snapshot(right.clone()));
        assert!(b.apply_snapshot(left.clone()));
        assert_eq!(a.serialize()["sheets"], b.serialize()["sheets"]);
        let values = workbook_cells(&a.serialize());
        assert_eq!(values.len(), 4);
        for text in ["left", "right"] {
            assert_eq!(
                values
                    .values()
                    .filter(|v| v["value"]["value"] == text)
                    .count(),
                2
            );
        }
        for (side, peer) in [(&mut a, right), (&mut b, left)] {
            let end = side.serialize();
            for _ in 0..4 {
                side.travel(false);
            }
            assert_eq!(side.serialize(), peer);
            for _ in 0..4 {
                side.travel(true);
            }
            assert_eq!(side.serialize(), end);
        }
    }
    #[test]
    fn non_overlapping_moves_and_inserts_follow_sheet_ids() {
        let mut model = syntra_doc_engine::Workbook::new("move".into());
        for name in ["b", "c", "d"] {
            model.add_sheet(name.into());
        }
        let mut a = Book::default();
        a.hydrate(serde_json::json!(model));
        let mut b = a.clone();
        a.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        a.edit_sheet(2, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 2)))
            .unwrap();
        edit(&mut a, 1, 0, "local");
        b.edit_sheet(2, SheetEdit::MoveTo(3)).unwrap();
        b.edit_sheet(1, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 3)))
            .unwrap();
        b.checkpoint_cells([(3, 0, 0)]);
        b.snapshot.cells.insert((3, 0, 0), "peer".into());
        let peer = b.serialize();
        assert!(a.apply_snapshot(peer.clone()));
        assert_eq!(a.display(3, 2, 0), "peer");
        assert_eq!(a.display(0, 4, 0), "local");
        for _ in 0..3 {
            a.travel(false);
        }
        assert_eq!(a.serialize(), peer);
    }
    #[test]
    fn saved_moves_preserve_older_edits_across_peer_tab_changes() {
        for redo in [false, true] {
            for peer_from in 0..3 {
                for peer_to in 0..=3 {
                    if peer_from == peer_to {
                        continue;
                    }
                    let mut a = three_tabs();
                    let owner = a.snapshot.cells.ids()[0];
                    edit(&mut a, 4, 1, "local");
                    a.edit_sheet(0, SheetEdit::MoveTo(2)).unwrap();
                    if redo {
                        a.travel(false);
                    }
                    let base = a.serialize_raw();
                    a.observe_commit(base.clone(), Some(a.revision));
                    let mut b = Book::default();
                    b.hydrate(base);
                    let peer_id = b.snapshot.cells.ids()[peer_from];
                    b.edit_sheet(
                        peer_from,
                        if peer_to == 3 {
                            SheetEdit::Delete
                        } else {
                            SheetEdit::MoveTo(peer_to)
                        },
                    )
                    .unwrap();
                    let survivor = b.snapshot.cells.ids()[0];
                    edit(&mut b, 5, 2, "peer");
                    assert!(a.apply_snapshot(b.serialize_raw()));
                    let committed = a.serialize_raw();
                    if redo {
                        a.travel(true);
                    }
                    let end = a.serialize_raw();
                    let has_owner = !(owner == peer_id && peer_to == 3);
                    if has_owner {
                        assert!(!a.undo.entries.is_empty());
                    }
                    while !a.undo.entries.is_empty() {
                        a.travel(false);
                    }
                    let ids = a.snapshot.cells.ids();
                    assert_eq!(ids.contains(&owner), has_owner);
                    if let Some(i) = ids.iter().position(|id| *id == owner) {
                        assert_eq!(a.display(i, 4, 1), "");
                    }
                    let i = ids.iter().position(|id| *id == survivor).unwrap();
                    assert_eq!(a.display(i, 5, 2), "peer");
                    if peer_to == 3 {
                        assert!(!ids.contains(&peer_id));
                    }
                    while !a.redo.entries.is_empty() {
                        a.travel(true);
                    }
                    assert_eq!(a.serialize_raw()["sheets"], end["sheets"]);
                    if !redo {
                        assert_eq!(a.serialize_raw()["sheets"], committed["sheets"]);
                    }
                }
            }
        }
    }

    #[test]
    fn saved_move_keeps_earlier_history_across_remote_insert() {
        for redo in [false, true] {
            let mut model = syntra_doc_engine::Workbook::new("move".into());
            model.sheets[0].name = "Input".into();
            model.add_sheet("Output".into());
            let mut b = Book::default();
            b.hydrate(serde_json::json!(model));
            edit(&mut b, 2, 0, "old");
            b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
            if redo {
                b.travel(false);
            }
            let base = b.serialize_raw();
            b.observe_commit(base.clone(), Some(b.revision));
            let mut peer = Book::default();
            peer.hydrate(base);
            let si = usize::from(!redo);
            peer.edit_sheet(si, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 2)))
                .unwrap();
            peer.checkpoint_cells([(si, 1, 1)]);
            peer.snapshot.cells.insert((si, 1, 1), "peer".into());
            assert!(b.apply_snapshot(peer.serialize_raw()));
            if redo {
                b.travel(true);
            }
            assert_eq!(b.display(1, 4, 0), "old");
            b.travel(false);
            assert_eq!(b.snapshot.sheets[0], "Input");
            assert_eq!(b.display(0, 4, 0), "old");
            b.travel(false);
            assert_eq!(b.display(0, 4, 0), "");
            assert_eq!(b.display(0, 1, 1), "peer");
            b.travel(true);
            b.travel(true);
            assert_eq!(b.display(1, 4, 0), "old");
            assert_eq!(b.display(1, 1, 1), "peer");
        }
    }

    #[test]
    fn rolling_move_history_restores_exact_versions_without_copying_prefixes() {
        let mut model = syntra_doc_engine::Workbook::new("tabs".into());
        model.add_sheet("Other".into());
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        for _ in 0..20 {
            b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        }
        let start = b.serialize_raw();
        for _ in 0..100 {
            b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        }
        let end = b.serialize_raw();
        assert!(b.undo.bytes < 10_000);
        for _ in 0..100 {
            b.travel(false);
        }
        assert_eq!(b.serialize_raw(), start);
        assert!(b.redo.bytes < 32_000);
        for _ in 0..100 {
            b.travel(true);
        }
        assert_eq!(b.serialize_raw(), end);
    }

    #[test]
    fn every_pair_of_four_tab_moves_converges_or_rejects_symmetrically() {
        let mut model = syntra_doc_engine::Workbook::new("move".into());
        for name in ["B", "C", "D"] {
            model.add_sheet(name.into());
        }
        let mut base = Book::default();
        base.hydrate(serde_json::json!(model));
        let mut branches = Vec::new();
        for from in 0..4 {
            for to in 0..4 {
                if from == to {
                    continue;
                }
                let mut branch = base.clone();
                branch.edit_sheet(from, SheetEdit::MoveTo(to)).unwrap();
                branches.push((from, branch.serialize_raw(), branch));
            }
        }
        for (i, left, a) in &branches {
            for (j, right, b) in &branches {
                let (mut a, mut b) = (a.clone(), b.clone());
                let merged = a.apply_snapshot(right.clone());
                assert_eq!(merged, b.apply_snapshot(left.clone()));
                assert_eq!(merged, i != j || left == right);
                if !merged {
                    assert_eq!(a.serialize_raw(), *left);
                    assert_eq!(b.serialize_raw(), *right);
                    continue;
                }
                assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
                if i != j {
                    a.travel(false);
                    b.travel(false);
                    assert_eq!(a.serialize_raw(), *right);
                    assert_eq!(b.serialize_raw(), *left);
                }
            }
        }
    }

    #[test]
    fn crossing_sheet_moves_converge_and_undo_in_peer_order() {
        for (x, y) in [(3, 1), (2, 3)] {
            let mut model = syntra_doc_engine::Workbook::new("move".into());
            model.sheets[0].name = "A".into();
            for name in ["B", "C", "D", "E"] {
                model.add_sheet(name.into());
            }
            let mut a = Book::default();
            a.hydrate(serde_json::json!(model));
            let mut b = a.clone();
            a.edit_sheet(0, SheetEdit::MoveTo(x)).unwrap();
            b.edit_sheet(4, SheetEdit::MoveTo(y)).unwrap();
            edit(&mut a, 0, 0, "left");
            edit(&mut b, 1, 1, "right");
            let left = a.serialize_raw();
            let right = b.serialize_raw();
            assert!(a.apply_snapshot(right.clone()));
            assert!(b.apply_snapshot(left.clone()));
            let combined = a.serialize_raw();
            assert_eq!(combined["sheets"], b.serialize_raw()["sheets"]);
            if x == 3 {
                assert_eq!(a.snapshot.sheets, ["E", "B", "C", "D", "A"]);
            }
            for (mut branch, peer) in [(a, right), (b, left)] {
                branch.travel(false);
                branch.travel(false);
                assert_eq!(branch.serialize_raw(), peer);
                branch.travel(true);
                branch.travel(true);
                assert_eq!(branch.serialize_raw()["sheets"], combined["sheets"]);
            }
        }
    }

    #[test]
    fn competing_destinations_for_the_same_tab_keep_both_versions() {
        let mut model = syntra_doc_engine::Workbook::new("move".into());
        for name in ["b", "c"] {
            model.add_sheet(name.into());
        }
        let mut a = Book::default();
        a.hydrate(serde_json::json!(model));
        let mut b = a.clone();
        a.edit_sheet(0, SheetEdit::MoveTo(2)).unwrap();
        b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        let original = a.serialize();
        let incoming = b.serialize();
        assert!(!a.apply_snapshot(incoming.clone()));
        assert_eq!(a.conflict, Some(incoming));
        assert_eq!(a.serialize(), original);
    }
    #[test]
    fn long_insert_chain_merges_from_either_side_and_undo_keeps_remote_data() {
        let mut a = book();
        let mut b = a.clone();
        for _ in 0..32 {
            a.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
                .unwrap();
        }
        b.edit_sheet(
            0,
            SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 0, 1)),
        )
        .unwrap();
        edit(&mut b, 0, 0, "peer");
        let left = a.serialize_raw();
        let right = b.serialize_raw();
        assert!(a.apply_snapshot(right.clone()));
        assert!(b.apply_snapshot(left));
        assert_eq!(a.serialize_raw()["sheets"], b.serialize_raw()["sheets"]);
        assert_eq!(a.display(0, 32, 0), "peer");
        for _ in 0..32 {
            a.travel(false);
        }
        assert_eq!(a.serialize_raw(), right);
    }

    #[test]
    fn oversized_cross_product_rejects_both_branches_without_replay() {
        let mut a = book();
        let mut b = a.clone();
        for _ in 0..17 {
            a.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
                .unwrap();
            b.edit_sheet(
                0,
                SheetEdit::Axis(AxisEdit::insert(SheetAxis::Column, 0, 1)),
            )
            .unwrap();
        }
        let left = a.serialize_raw();
        let right = b.serialize_raw();
        assert!(!a.apply_snapshot(right.clone()));
        assert!(!b.apply_snapshot(left.clone()));
        assert_eq!(a.serialize_raw(), left);
        assert_eq!(b.serialize_raw(), right);
    }

    #[test]
    fn version_window_rejects_a_gap_without_partial_replay() {
        let mut a = book();
        let mut b = a.clone();
        edit(&mut a, 1, 0, "local");
        for _ in 0..=edit_history::HISTORY_LIMIT {
            b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
                .unwrap();
        }
        assert_eq!(
            b.content["collaboration_structure"]
                .as_array()
                .unwrap()
                .len(),
            edit_history::HISTORY_LIMIT
        );
        assert!(!a.apply_snapshot(b.serialize()));
        assert_eq!(a.display(0, 1, 0), "local");
    }
    #[test]
    fn remote_changes_follow_sorted_rows_and_structural_history_both_ways() {
        for dirty in [false, true] {
            let mut b = book();
            edit(&mut b, 0, 0, "first");
            edit(&mut b, 0, 1, "overwritten");
            b.permute_rows(0, HashMap::from([(0, 2), (2, 0)]));
            b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 1, 1)))
                .unwrap();
            let base = b.serialize();
            b.observe_commit(base.clone(), Some(b.revision));
            if dirty {
                edit(&mut b, 4, 2, "later");
            }
            let remote = peer(&peer(&base, 3, 1, "peer"), 3, 3, "=A4");
            assert!(b.apply_snapshot(remote));
            assert_eq!(b.dirty, dirty);
            if dirty {
                b.travel(false);
            }
            assert_eq!(b.undo.entries.len(), 3);
            b.travel(false);
            assert_eq!(b.snapshot.cells[&(0, 2, 3)], "=A3");
            b.travel(false);
            b.travel(false);
            assert_eq!(b.display(0, 0, 1), "peer");
            assert_eq!(b.display(0, 0, 0), "");
            let base = b.serialize();
            b.observe_commit(base.clone(), Some(b.revision));
            assert!(b.apply_snapshot(peer(&base, 0, 1, "second")));
            for _ in 0..3 {
                b.travel(true);
            }
            let mut reopened = Book::default();
            reopened.hydrate(b.serialize());
            assert_eq!(reopened.display(0, 3, 0), "first");
            assert_eq!(reopened.display(0, 3, 1), "second");
            assert_eq!(reopened.snapshot.cells[&(0, 3, 3)], "=A4");
        }
    }
    #[test]
    fn deleted_peer_value_does_not_block_undoing_an_insert() {
        let mut b = book();
        edit(&mut b, 0, 0, "first");
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        edit(&mut b, 0, 0, "later deleted");
        let mut base = b.serialize();
        b.observe_commit(base.clone(), Some(b.revision));
        base["sheets"][0]["cells"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p[0]["row"] != 0);
        assert!(b.apply_snapshot(base));
        assert_eq!(b.undo.entries.len(), 2);
        b.travel(false);
        assert_eq!(b.display(0, 0, 0), "first");
        b.travel(true);
        assert_eq!(b.display(0, 0, 0), "");
    }
    #[test]
    fn remote_on_inserted_row_only_blocks_destructive_undo() {
        let mut b = book();
        edit(&mut b, 0, 0, "first");
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        edit(&mut b, 2, 1, "last");
        let base = b.serialize();
        b.observe_commit(base.clone(), Some(b.revision));
        assert!(b.apply_snapshot(peer(&base, 0, 0, "peer")));
        assert_eq!(b.undo.entries.len(), 1);
        b.travel(false);
        assert_eq!(b.display(0, 0, 0), "peer");
        assert_eq!(b.display(0, 1, 0), "first");
        assert_eq!(b.display(0, 2, 1), "");
    }
    #[test]
    fn moving_sheets_keeps_partition_and_replays_peer_without_copying_metadata() {
        let mut model = syntra_doc_engine::Workbook::new("Move".into());
        model.add_sheet("Other".into());
        model.sheets[1].set_cell(1, 0, CellValue::Text("anchor".into()));
        let mut doc = serde_json::json!(model);
        doc["opaque"] = "x".repeat(100000).into();
        doc["sheets"][1]["opaque"] = "y".repeat(100000).into();
        let mut b = Book::default();
        b.hydrate(doc);
        let anchor = b.snapshot.cells[&(1, 1, 0)].as_ptr();
        edit(&mut b, 0, 0, "first");
        b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        assert_eq!(anchor, b.snapshot.cells[&(0, 1, 0)].as_ptr());
        assert!(b.undo.bytes < 2048);
        let base = b.serialize();
        b.observe_commit(base.clone(), Some(b.revision));
        assert!(b.apply_snapshot(peer(&base, 0, 1, "peer")));
        b.travel(false);
        b.travel(false);
        assert_eq!(b.display(1, 0, 1), "peer");
        assert_eq!(b.display(0, 0, 0), "");
        assert_eq!(
            b.content.fields(1)["opaque"].as_str().unwrap().len(),
            100000
        );
        b.travel(true);
        b.travel(true);
        assert_eq!(b.display(0, 0, 1), "peer");
        assert!(b.undo.bytes < 2048);
    }
    #[test]
    fn structural_history_restores_deleted_data_and_survives_eviction() {
        let mut model = syntra_doc_engine::Workbook::new("mixed".into());
        model.sheets[0].name = "Inputs".into();
        model.sheets[0].set_cell(1, 0, CellValue::Text("001".into()));
        model.sheets[0].set_cell(2, 0, CellValue::Boolean(true));
        model
            .add_sheet("Summary".into())
            .set_formula(0, 0, "Inputs!A2".into());
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        let base = b.serialize_raw();
        b.edit_sheet(0, SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 1, 1)))
            .unwrap();
        assert!(b.snapshot.cells[&(1, 0, 0)].contains("#REF!"));
        b.edit_sheet(0, SheetEdit::Delete).unwrap();
        assert_eq!(b.snapshot.sheets, vec!["Summary"]);
        let end = b.serialize_raw();
        for _ in 0..2 {
            b.travel(false);
            b.travel(false);
            assert_eq!(b.serialize_raw(), base);
            b.travel(true);
            b.travel(true);
            assert_eq!(b.serialize_raw(), end);
        }
        b.travel(false);
        b.travel(false);
        for i in 0..102 {
            b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
            if i == 1 {
                assert_eq!(b.snapshot.sheets[0], "Inputs");
            }
        }
        assert_eq!(b.undo.entries.len(), 100);
        let after = b.serialize_raw();
        for _ in 0..100 {
            b.travel(false);
        }
        assert_eq!(b.snapshot.sheets[0], "Inputs");
        for _ in 0..100 {
            b.travel(true);
        }
        assert_eq!(b.serialize_raw(), after);
    }

    #[test]
    fn sparse_inverse_history_survives_remote_changes_and_structure() {
        let mut b = book();
        let base = b.content.document();
        for i in 0..100 {
            b.checkpoint_cells([(0, i, 0)]);
            b.snapshot.cells.insert((0, i, 0), format!("{i:04}"));
        }
        assert!(b.undo.bytes < 16384);
        assert!(b.apply_snapshot(peer(&base, 101, 1, "remote")));
        assert!(!b.snapshot.styles.contains_key(&(0, 101, 1)));
        b.edit_sheet(0, SheetEdit::Duplicate).unwrap();
        b.travel(false);
        for i in (0..100).rev() {
            assert_eq!(b.snapshot.cells[&(0, i, 0)], format!("{i:04}"));
            b.travel(false);
            assert_eq!(b.snapshot.cells[&(0, 101, 1)], "remote");
        }
        assert_eq!(
            b.snapshot.cells.len(),
            2,
            "oldest edit was evicted at the 100-entry bound"
        );
        for _ in 0..100 {
            b.travel(true);
        }
        assert_eq!(b.snapshot.sheets.len(), 2);
        assert_eq!(b.snapshot.cells[&(1, 101, 1)], "remote");
    }
    #[test]
    fn calc_history_evicts_by_count_and_encoded_bytes() {
        let mut book = book();
        for n in 0..101 {
            edit(&mut book, 0, 0, &n.to_string());
        }
        assert_eq!(book.undo.entries.len(), 100);
        for n in (0..100).rev() {
            book.travel(false);
            assert_eq!(book.snapshot.cells[&(0, 0, 0)], n.to_string());
        }
        assert_eq!(book.undo.bytes, 0);
        let chunk = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES / 2;
        book.snapshot.cells.insert((0, 0, 0), "y".repeat(chunk));
        for _ in 0..2 {
            book.checkpoint_cells([(0, 0, 0)]);
        }
        assert_eq!(book.undo.entries.len(), 1);
        assert!(book.undo.bytes >= chunk);
        book.travel(false);
        assert_eq!(book.undo.bytes, 0);
    }

    #[test]
    fn move_undo_merge_and_reopen_by_sheet_id() {
        let mut model = syntra_doc_engine::Workbook::new("test".into());
        model.add_sheet("Second".into());
        let mut b = Book::default();
        b.hydrate(serde_json::json!(model));
        assert!(Rc::ptr_eq(&b.baseline, &b.content));
        let base = b.baseline.document();
        let id = base["sheets"][0]["id"].clone();
        b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        assert_eq!(b.content["sheets"][1]["id"], id);
        b.travel(false);
        edit(&mut b, 0, 0, "0042");
        for _ in 0..99 {
            b.checkpoint_cells([(0, 0, 0)]);
        }
        assert!(b.undo.bytes < serde_json::to_vec(&base).unwrap().len() * 20);
        assert!(b.apply_snapshot(peer(&base, 0, 1, "peer")));
        assert_eq!(b.snapshot.cells[&(0, 0, 0)], "0042");
        b.travel(false);
        let (snap, content) = (&b.snapshot, &b.content);
        assert_eq!(snap.cells[&(0, 0, 0)], "0042");
        assert_eq!(snap.cells[&(0, 0, 1)], "peer");
        assert_eq!(content["sheets"][0]["id"], id);
        let mut reopened = Book::default();
        reopened.hydrate(b.serialize());
        assert_eq!(reopened.display(0, 0, 1), "peer");
        assert_eq!(reopened.content["sheets"][0]["id"], id);
    }
    #[test]
    fn disjoint_snapshots_keep_pending_cells_and_rebase_undo_redo() {
        let mut book = book();
        let base = book.content.document();
        edit(&mut book, 0, 0, "local");
        book.redo = book.undo.clone();
        let size_before_merge = book.undo.bytes;
        let remote = peer(&base, 0, 1, "remote");
        assert!(book.apply_snapshot(remote.clone()));
        assert!(book.dirty);
        assert!(book.conflict.is_none());
        assert_eq!(book.baseline.document(), remote);
        assert_eq!(book.display(0, 0, 0), "local");
        assert_eq!(book.display(0, 0, 1), "remote");
        assert_eq!(book.undo.entries.len(), 1);
        assert_eq!(book.redo.entries.len(), 1);
        for redo in [false, true] {
            let mut checkpoint = book.clone();
            assert_eq!(checkpoint.undo.bytes, size_before_merge);
            checkpoint.travel(redo);
            assert_eq!(checkpoint.display(0, 0, 1), "remote");
        }
        book.travel(false);
        assert_eq!(book.display(0, 0, 0), "");
        assert_eq!(book.display(0, 0, 1), "remote");
        assert!(book.apply_snapshot(book.baseline.document()));
        assert!(!book.dirty, "undoing back to server baseline is clean");
        assert_eq!(book.undo.bytes, 0);
        assert!(book.redo.bytes > 0);
    }
    #[test]
    fn conflict_bundle_keeps_three_versions_and_rejects_stale_reconnects() {
        let mut b = book();
        edit(&mut b, 1, 2, "base");
        let mut peer = saved_peer(&mut b);
        edit(&mut b, 1, 2, "mine");
        edit(&mut peer, 1, 2, "theirs");
        assert!(!b.apply_snapshot(peer.serialize_raw()));
        assert!(b.conflict_location.as_ref().unwrap().ends_with("!C2"));
        assert!(!b.accepts_version(3, 2, 4));
        assert!(!b.accepts_version(4, 2, 4));
        assert!(b.accepts_version(5, 2, 4));
        let archive: serde_json::Value =
            serde_json::from_str(&b.recovery_json(2, 4).unwrap()).unwrap();
        for (branch, value) in [("base", "base"), ("local", "mine"), ("remote", "theirs")] {
            let mut recovered = Book::default();
            recovered.hydrate(archive[branch].clone());
            assert_eq!(recovered.display(0, 1, 2), value);
        }
        assert!(b.conflict.is_some() && b.dirty);
    }

    #[test]
    fn overlapping_snapshot_preserves_local_value_history_and_baseline() {
        let mut book = book();
        let base = book.content.document();
        edit(&mut book, 0, 0, "local");
        let remote = peer(&base, 0, 0, "different remote");
        assert!(!book.apply_snapshot(remote.clone()));
        assert_eq!(book.display(0, 0, 0), "local");
        assert_eq!(book.baseline.document(), base);
        assert_eq!(book.conflict, Some(remote));
        assert!(book.dirty);
        assert_eq!(book.undo.entries.len(), 1);
    }
    #[test]
    fn derived_formula_cache_does_not_create_a_false_cell_conflict() {
        let mut engine = syntra_doc_engine::Workbook::new("Formula".into());
        engine.sheets[0].set_cell(0, 0, syntra_doc_engine::calc::CellValue::Number(1.0));
        engine.sheets[0].set_formula(0, 1, "=A1+1".into());
        engine.sheets[0].recalculate();
        let base = serde_json::to_value(engine).unwrap();
        let mut book = Book::default();
        book.hydrate(base.clone());
        edit(&mut book, 0, 2, "local");
        let remote = peer(&base, 0, 0, "7");
        assert!(book.apply_snapshot(remote));
        assert!(book.dirty);
        assert_eq!(book.display(0, 0, 1), "8");
        assert_eq!(book.display(0, 0, 2), "local");
        assert_eq!(
            workbook_cells(&book.serialize())[&(0, 0, 1)]["value"],
            serde_json::json!({"type":"Number","value":8.0})
        );
    }
    #[test]
    fn successive_snapshots_advance_common_baseline_without_losing_local_edits() {
        let mut book = book();
        let base = book.content.document();
        edit(&mut book, 0, 0, "local");
        let first = peer(&base, 0, 1, "first remote");
        assert!(book.apply_snapshot(first.clone()));
        let second = peer(&first, 0, 2, "second remote");
        assert!(book.apply_snapshot(second.clone()));
        assert_eq!(book.baseline.document(), second);
        assert!(book.dirty);
        assert!(book.conflict.is_none());
        assert_eq!(book.display(0, 0, 0), "local");
        assert_eq!(book.display(0, 0, 1), "first remote");
        assert_eq!(book.display(0, 0, 2), "second remote");
    }
    #[test]
    fn structural_or_metadata_changes_conflict_with_concurrent_cell_edits() {
        let mut book = book();
        let base = book.content.document();
        edit(&mut book, 0, 0, "local");
        let mut remote = peer(&base, 0, 1, "shifted");
        remote["collaboration_structure"] = serde_json::json!("row inserted");
        assert!(!book.apply_snapshot(remote));
        assert_eq!(book.display(0, 0, 0), "local");
        let mut book = Book::default();
        book.hydrate(base.clone());
        let mut fields = book.layout_fields();
        fields["sheets"][0]["column_widths"]["0"] = serde_json::json!(180);
        book.commit_structure(StructuralChange::new(&book, fields, None));
        assert!(
            !book.apply_snapshot(peer(&base, 0, 1, "remote")),
            "metadata editing must not change the common baseline"
        );
        assert_eq!(book.content.fields(0)["column_widths"]["0"], 180);
    }
    #[test]
    fn own_commit_keeps_newer_typing_and_sets_the_next_merge_baseline() {
        let mut book = book();
        edit(&mut book, 0, 0, "submitted");
        let revision = book.revision;
        let submitted = book.serialize();
        edit(&mut book, 0, 0, "typed while saving");
        book.observe_commit(submitted.clone(), Some(revision));
        assert!(book.dirty);
        assert_eq!(book.display(0, 0, 0), "typed while saving");
        assert_eq!(book.baseline.document(), submitted);
        assert!(book.apply_snapshot(peer(&submitted, 0, 1, "remote")));
        assert_eq!(book.display(0, 0, 0), "typed while saving");
        assert_eq!(book.display(0, 0, 1), "remote");
    }
}

#[cfg(test)]
mod new_cell_format_regressions {
    use super::*;
    #[test]
    fn pivot_totals_and_conditional_styles_use_cross_sheet_values() {
        let mut workbook = syntra_doc_engine::Workbook::new("Totals".into());
        workbook.sheets[0].name = "Data".into();
        workbook.sheets[0].set_cell(0, 0, CellValue::Number(9.0));
        let summary = workbook.add_sheet("Summary".into());
        summary.set_cell(0, 0, CellValue::Text("Region".into()));
        summary.set_cell(0, 1, CellValue::Text("Sales".into()));
        summary.set_cell(1, 0, CellValue::Text("East".into()));
        summary.set_formula(1, 1, "=Data!A1+1".into());
        summary.set_cell(2, 0, CellValue::Text("East".into()));
        summary.set_cell(2, 1, CellValue::Number(5.0));
        summary.set_cell(3, 0, CellValue::Text("West".into()));
        summary.set_cell(3, 1, CellValue::Text("7".into()));
        let mut content = serde_json::to_value(workbook).unwrap();
        content["sheets"][1]["conditional_formats"] = serde_json::json!([{
            "range_start":{"row":1,"col":1}, "range_end":{"row":2,"col":1},
            "rule":{"GreaterThan":5}, "format":{"bold":true}
        }]);
        let mut book = Book::default();
        book.hydrate(content);
        let range = MergedRange {
            start: (0, 0),
            end: (3, 1),
        };
        let mut projected = book.clone();
        let target = projected.add_pivot(1, range).unwrap();
        let mut result: syntra_doc_engine::Workbook =
            serde_json::from_value(projected.serialize()).unwrap();
        assert_eq!(target, 2);
        let pivot = &result.pivot_tables[0];
        assert_eq!(pivot.source_start.row, 1);
        assert_eq!(pivot.target.row, 1);
        assert_eq!(pivot.output_rows, 2);
        let before = serde_json::json!(result.sheets[target]);
        assert!(matches!(
            result.sheets[target].get_cell(1, 1).unwrap().value,
            CellValue::Number(15.)
        ));
        assert!(matches!(
            result.sheets[target].get_cell(2, 1).unwrap().value,
            CellValue::Number(0.)
        ));
        result.refresh_pivot(pivot.id).unwrap();
        assert_eq!(before, serde_json::json!(result.sheets[target]));
        assert!(book.conditional_style(1, 1, 1).unwrap().bold);
        assert!(book.conditional_style(1, 2, 1).is_none());

        // The initial worker cache has constants but does not contain results for formulas yet.
        book.calculation
            .borrow_mut()
            .as_mut()
            .unwrap()
            .values
            .remove(&(1, 1, 1));
        assert_eq!(book.add_pivot(1, range), Err("calc.pivot_needs_values"));
        assert!(book.conditional_style(1, 1, 1).is_none());
        assert_eq!(
            book.add_pivot(
                1,
                MergedRange {
                    start: (3, 0),
                    end: (3, 1)
                }
            ),
            Err("calc.pivot_selection")
        );
        assert!(book.undo.entries.is_empty() && !book.dirty);
        assert!(!ConditionalRule::IsEmpty.matches(&CellValue::Number(0.)));
        assert!(ConditionalRule::IsNotEmpty.matches(&CellValue::Number(0.)));
    }

    fn empty_book() -> Book {
        let mut book = Book::default();
        book.hydrate(
            serde_json::to_value(syntra_doc_engine::Workbook::new("New styled cells".into()))
                .unwrap(),
        );
        book
    }
    fn strict_cell(content: &serde_json::Value) -> syntra_doc_engine::calc::Cell {
        let book: syntra_doc_engine::Workbook = serde_json::from_value(content.clone())
            .expect("formatted new cells must deserialize as a complete native workbook");
        book.sheets[0]
            .get_cell(0, 0)
            .expect("formatted input must not be skipped")
            .clone()
    }
    #[test]
    fn bold_on_a_new_number_keeps_typed_display_and_round_trip() {
        let mut book = empty_book();
        book.checkpoint_cells([(0, 0, 0)]);
        book.snapshot.cells.insert((0, 0, 0), "5".into());
        book.checkpoint_cells([(0, 0, 0)]);
        book.snapshot.styles.insert(
            (0, 0, 0),
            CellStyle {
                bold: true,
                ..Default::default()
            },
        );
        let raw = book.serialize_raw();
        let cell = strict_cell(&raw);
        assert!(matches!(
            cell.value,
            syntra_doc_engine::calc::CellValue::Number(5.0)
        ));
        assert!(cell.format.bold);
        assert_eq!(book.display(0, 0, 0), "5");
        book.hydrate(book.serialize());
        assert_eq!(book.display(0, 0, 0), "5");
        assert!(strict_cell(&book.content.document()).format.bold);
    }
    #[test]
    fn format_before_inline_input_keeps_text_and_native_font_fields() {
        let mut book = empty_book();
        book.checkpoint_cells([(0, 0, 0)]);
        book.snapshot.styles.insert(
            (0, 0, 0),
            CellStyle {
                font_family: "Arial".into(),
                font_size: "18".into(),
                underline: true,
                ..Default::default()
            },
        );
        let empty = book.serialize_raw();
        let cell = strict_cell(&empty);
        assert!(matches!(
            cell.value,
            syntra_doc_engine::calc::CellValue::Empty
        ));
        book.checkpoint_cells([(0, 0, 0)]);
        book.snapshot
            .cells
            .insert((0, 0, 0), "Saved via shortcut".into());
        assert_eq!(book.display(0, 0, 0), "Saved via shortcut");
        let persisted = book.serialize();
        let cell = strict_cell(&persisted);
        assert!(
            matches!(cell.value,syntra_doc_engine::calc::CellValue::Text(ref text) if text=="Saved via shortcut")
        );
        assert_eq!(cell.format.font_family.as_deref(), Some("Arial"));
        assert_eq!(cell.format.font_size, Some(18.0));
        assert!(cell.format.underline);
        book.hydrate(persisted);
        assert_eq!(book.display(0, 0, 0), "Saved via shortcut");
    }
    #[test]
    fn delta_does_not_insert_null_for_unchanged_native_fields() {
        let mut format = serde_json::json!({});
        let before = style_to_value(&CellStyle::default());
        let after = style_to_value(&CellStyle {
            bold: true,
            ..Default::default()
        });
        merge_visible_delta(&mut format, &before, &after);
        assert_eq!(format, serde_json::json!({"bold":true}));
        let parsed: syntra_doc_engine::calc::CellFormat = serde_json::from_value(format).unwrap();
        assert!(parsed.bold);
        assert!(!parsed.italic);
    }
    #[test]
    fn legacy_malformed_visual_format_does_not_hide_values_or_break_formulas() {
        let mut workbook = syntra_doc_engine::Workbook::new("Legacy".into());
        workbook.sheets[0].set_cell(0, 0, syntra_doc_engine::calc::CellValue::Number(5.0));
        workbook.sheets[0].set_formula(0, 1, "=A1+2".into());
        let mut native = serde_json::to_value(workbook).unwrap();
        let legacy_format = serde_json::json!({"bold":null,"horizontal_align":"legacy-unknown"});
        for pair in native["sheets"][0]["cells"].as_array_mut().unwrap() {
            pair[1]["format"] = legacy_format.clone();
        }
        let mut book = Book::default();
        book.hydrate(native);
        assert_eq!(book.display(0, 0, 0), "5");
        assert_eq!(book.display(0, 0, 1), "7");
        book.checkpoint_cells([(0, 0, 0)]);
        book.snapshot.cells.insert((0, 0, 0), "9".into());
        assert_eq!(book.display(0, 0, 1), "11");
        let persisted = workbook_cells(&book.serialize());
        for col in 0..2 {
            assert_eq!(
                persisted[&(0, 0, col)]["format"],
                legacy_format,
                "calculation must not overwrite the original format"
            );
        }
        assert_eq!(
            persisted[&(0, 0, 1)]["value"],
            serde_json::json!({"type":"Number","value":11.0})
        );
    }
    #[test]
    fn malformed_typed_value_is_a_visible_error_instead_of_an_empty_cell() {
        let mut workbook = syntra_doc_engine::Workbook::new("Invalid value".into());
        workbook.sheets[0].set_cell(0, 0, syntra_doc_engine::calc::CellValue::Number(5.0));
        let mut native = serde_json::to_value(workbook).unwrap();
        native["sheets"][0]["cells"][0][1]["value"] =
            serde_json::json!({"type":"Number","value":"invalid"});
        let mut book = Book::default();
        book.hydrate(native);
        assert!(book.display(0, 0, 0).contains("#VALUE!"));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../../../tests/benchmark/process_metrics.rs"]
mod process_metrics;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
#[ignore = "run each depth in a separate process for peak RSS"]
fn calc_history_profile() {
    use std::time::Instant;
    if let Ok(case) = std::env::var("SYNTRA_STRUCTURE_CASE") {
        return match case.as_str() {
            "media_delete" | "media_reject" | "media_evict" => media_profile(&case),
            "validations" => validation_profile(),
            "layout" => layout_profile(),
            _ => isolated_structure_profile(&case),
        };
    }
    let depth = std::env::var("SYNTRA_HISTORY_DEPTH")
        .unwrap_or_else(|_| "100".into())
        .parse::<u32>()
        .unwrap();
    assert!([0, 20, 100].contains(&depth));
    let mut b = Book::default();
    let mut model = syntra_doc_engine::Workbook::new("profile".into());
    for row in 0..10000 {
        model.sheets[0].set_cell(row, 0, CellValue::Number(row as f64));
    }
    b.hydrate(serde_json::json!(model));
    drop(model);
    let mut remote = b.content.document();
    remote["sheets"][0]["cells"][9999][1]["value"]["value"] = (-1).into();
    let start = Instant::now();
    for r in 0..depth {
        b.checkpoint_cells([(0, r, 0)]);
        b.snapshot.cells.insert((0, r, 0), format!("edited {r}"));
    }
    let edits = start.elapsed();
    // Hold local content constant even in the zero-history case.
    for r in depth..100 {
        b.snapshot.cells.insert((0, r, 0), format!("edited {r}"));
    }
    b.changed();
    let start = Instant::now();
    assert!(b.apply_snapshot(remote));
    let merge = start.elapsed();
    let bytes = b.undo.bytes;
    let start = Instant::now();
    for _ in 0..depth {
        b.travel(false);
    }
    let undo = start.elapsed();
    assert_eq!(b.snapshot.cells[&(0, 9999, 0)], "-1");
    for r in 0..depth {
        assert_eq!(b.snapshot.cells[&(0, r, 0)], r.to_string());
    }
    drop(b);
    let mut b = structure_fixture(false);
    let start = Instant::now();
    b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
    let first_move = start.elapsed();
    let start = Instant::now();
    for _ in 0..99 {
        b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
    }
    let moves = start.elapsed();
    let start = Instant::now();
    for _ in 0..10 {
        b.edit_sheet(1, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
            .unwrap();
        b.travel(false);
    }
    let sparse = start.elapsed();
    b.undo.clear();
    b.redo.clear();
    let start = Instant::now();
    for i in 0..depth {
        let edit = match i % 4 {
            0 => SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 5000, 1)),
            2 => SheetEdit::Axis(AxisEdit::delete(SheetAxis::Row, 5000, 1)),
            _ => SheetEdit::MoveTo(1),
        };
        b.edit_sheet(usize::from(i % 4 == 2), edit).unwrap();
        if i % 4 == 0 {
            assert_eq!(b.snapshot.cells[&(1, 0, 0)], "=Inputs!A10001");
            assert_eq!(
                b.content.drawing(0).unwrap().geometry["charts"][0]["source"]["Selection"]["end"]["row"],
                10000
            );
        }
    }
    let commands = start.elapsed();
    let structural_bytes = b.undo.bytes;
    assert_eq!(b.undo.entries.len(), depth as usize);
    let start = Instant::now();
    for _ in 0..depth {
        b.travel(false);
    }
    let replay = start.elapsed();
    assert_eq!(b.snapshot.cells[&(1, 0, 0)], "=Inputs!A10000");
    assert_eq!(b.snapshot.cells[&(0, 9999, 0)], "9999");
    assert_eq!(
        b.content.drawing(0).unwrap().geometry["charts"][0]["source"]["Selection"]["end"]["row"],
        9999
    );
    assert!(structural_bytes < 1024 * 1024);
    println!(
        "{}",
        serde_json::json!({"depth":depth,"cells":10000,"edits_us":edits.as_micros(),"merge_us":merge.as_micros(),"undo_us":undo.as_micros(),"history_bytes":bytes,"first_move_us":first_move.as_micros(),"moves99_us":moves.as_micros(),"sparse10_us":sparse.as_micros(),"commands_us":commands.as_micros(),"structural_bytes":structural_bytes,"replay_us":replay.as_micros(),"peak_rss_bytes":process_metrics::peak_rss_bytes()})
    );
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn layout_profile() {
    use syntra_doc_engine::calc::{CellRef, NamedRange, PivotAggregation, PivotTable};
    let mut model = syntra_doc_engine::Workbook::new("layout".into());
    let other = model.add_sheet("Data".into());
    let id = other.id;
    for row in 0..2_000 {
        other.merged_cells.push(ModelMergedRange {
            start: CellRef::new(row, 0),
            end: CellRef::new(row, 1),
        });
    }
    for row in 0..10_000 {
        model.named_ranges.push(NamedRange::rectangle(
            format!("Area_{row}"),
            if row == 5000 { model.sheets[0].id } else { id },
            CellRef::new(row, 0),
            CellRef::new(row, 1),
        ));
    }
    for i in 0..1000 {
        let owner = if i == 500 { model.sheets[0].id } else { id };
        model.pivot_tables.push(PivotTable {
            id: uuid::Uuid::new_v4(),
            name: format!("Pivot{i}"),
            source_sheet_id: owner,
            source_start: CellRef::new(2, 4),
            source_end: CellRef::new(4, 5),
            target_sheet_id: owner,
            target: CellRef::new(10 + i * 3, 7),
            row_field_col: 4,
            value_field_col: 5,
            aggregation: PivotAggregation::Sum,
            filters: vec![],
            output_rows: 1,
        });
    }
    let mut b = Book::default();
    b.hydrate(serde_json::to_value(model).unwrap());
    let original = b.content.clone();
    let ranges = b.snapshot.merged_cells[&1].as_ptr();
    let check = |book: &Book, si: usize| {
        assert!(std::ptr::eq(
            book.content.reference("named_ranges", 0),
            original.reference("named_ranges", 0)
        ));
        assert!(std::ptr::eq(
            book.content.reference("named_ranges", 9999),
            original.reference("named_ranges", 9999)
        ));
        assert!(std::ptr::eq(
            book.content.reference("pivot_tables", 999),
            original.reference("pivot_tables", 999)
        ));
        assert!(std::ptr::eq(book.content.fields(si), original.fields(1)));
        assert_eq!(book.snapshot.merged_cells[&si].as_ptr(), ranges);
        assert_eq!(book.snapshot.merged_cells[&si].len(), 2000);
        assert!(book.undo.bytes < 4096);
    };
    let before = process_metrics::peak_rss_bytes();
    let start = std::time::Instant::now();
    b.edit_sheet(0, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
        .unwrap();
    let first = start.elapsed();
    let row = |book: &Book| {
        book.content.reference("named_ranges", 5000)["start"]["row"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(row(&b), 5001);
    assert_eq!(
        b.content.reference("pivot_tables", 500)["source_start"]["row"],
        3
    );
    assert_eq!(
        b.content.reference("pivot_tables", 500)["target"]["row"],
        1511
    );
    check(&b, 1);
    b.travel(false);
    assert_eq!(row(&b), 5000);
    assert_eq!(
        b.content.reference("pivot_tables", 500),
        original.reference("pivot_tables", 500)
    );
    check(&b, 1);
    b.travel(true);
    assert_eq!(row(&b), 5001);
    assert_eq!(
        b.content.reference("pivot_tables", 500)["source_start"]["row"],
        3
    );
    assert_eq!(
        b.content.reference("pivot_tables", 500)["target"]["row"],
        1511
    );
    check(&b, 1);
    b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
    check(&b, 0);
    println!(
        "{}",
        serde_json::json!({"scenario":"layout","names":10000,"pivots":1000,"affected_records":2,"merges":2000,"commands_us":first.as_micros(),
        "structural_bytes":b.undo.bytes,"setup_peak_bytes":before,"peak_rss_bytes":process_metrics::peak_rss_bytes()})
    );
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn validation_profile() {
    let b = tests::validation_fixture();
    let id = b.snapshot.cells.ids()[1];
    let edit = AxisEdit::delete(SheetAxis::Row, 0, 1);
    let rewrite = |(index, text): (usize, &str)| {
        let next = edit.rewrite_formula(text, "Other", "Input");
        (next != text).then_some((index, next))
    };
    let rules = b.content.validations(1).unwrap();
    let start = std::time::Instant::now();
    let scanned: Vec<_> = rules
        .iter()
        .enumerate()
        .filter_map(|(i, rule)| rewrite((i, rule["rule"]["CustomFormula"].as_str()?)))
        .collect();
    let scan_us = start.elapsed().as_micros();
    let start = std::time::Instant::now();
    let indexed: Vec<_> = b
        .content
        .referencing_validations(id, "input")
        .filter_map(rewrite)
        .collect();
    let indexed_us = start.elapsed().as_micros();
    assert_eq!(indexed, scanned);
    assert_eq!(indexed.len(), 2);
    println!(
        "{}",
        serde_json::json!({"scenario":"validations","rules":rules.len(),"rewritten":indexed.len(),
        "scan_us":scan_us,"indexed_us":indexed_us})
    );
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn media_profile(case: &str) {
    let mut model = syntra_doc_engine::Workbook::new("media".into());
    model.add_sheet("other".into());
    let mut doc = serde_json::to_value(model).unwrap();
    let bytes = if case == "media_reject" {
        syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES
    } else {
        8 * 1024 * 1024
    };
    doc["sheets"][0]["images"] = serde_json::json!([{
        "id":uuid::Uuid::new_v4(),"name":"image","anchor_start":{"row":1,"col":1},
        "drawing":{"offset_x":0,"offset_y":0,"width":48,"height":48}
    }]);
    let mut data = String::with_capacity(bytes + 22);
    data.push_str("data:image/png;base64,");
    data.extend(std::iter::repeat_n('A', bytes));
    doc["sheets"][0]["images"][0]["data_url"] = data.into();
    let mut b = Book::default();
    b.hydrate(doc);
    let media = Rc::downgrade(&b.content.drawings[&b.content.records.ids()[0]]);
    let before = process_metrics::peak_rss_bytes();
    let rev = b.revision;
    let start = std::time::Instant::now();
    let result = b.edit_sheet(0, SheetEdit::Delete);
    if case == "media_reject" {
        assert!(result.is_err());
        assert_eq!(b.revision, rev);
        assert_eq!(b.snapshot.sheets.len(), 2);
        assert_eq!(b.undo.bytes, 0);
    } else {
        result.unwrap();
        assert_eq!(b.snapshot.sheets.len(), 1);
        assert!(b.undo.bytes >= bytes);
        if case == "media_evict" {
            // A pending deletion also retains the image in the shared merge base.
            b.observe_commit(b.serialize_raw(), Some(b.revision));
            assert!(media.upgrade().is_some());
            for i in 0..100 {
                snapshot_merge_regressions::edit(&mut b, i, 1, "evict");
            }
            assert!(b.undo.bytes < 32_000);
        }
    }
    let elapsed = start.elapsed();
    assert_eq!(media.upgrade().is_none(), case == "media_evict");
    println!(
        "{}",
        serde_json::json!({"scenario":case,"payload_bytes":bytes,"commands_us":elapsed.as_micros(),
        "structural_bytes":b.undo.bytes,"setup_peak_bytes":before,"peak_rss_bytes":process_metrics::peak_rss_bytes()})
    );
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn structure_fixture(drawings: bool) -> Book {
    let mut model = syntra_doc_engine::Workbook::new("structure".into());
    model.sheets[0].name = "Inputs".into();
    for row in 0..10000 {
        model.sheets[0].set_cell(row, 0, CellValue::Number(row as f64));
    }
    model.sheets[0].charts.push(
        serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4(),"title":"Profile","chart_type":"Bar",
            "source":{"Selection":{"start":{"row":0,"col":0},"end":{"row":9999,"col":0}}},
            "anchor_start":{"row":3,"col":1},"anchor_end":{"row":6,"col":3}
        }))
        .unwrap(),
    );
    model
        .add_sheet("Summary".into())
        .set_formula(0, 0, "Inputs!A10000".into());
    if drawings {
        let sheet = &mut model.sheets[0];
        for i in 0..64 {
            let mut chart = sheet.charts[0].clone();
            chart.id = uuid::Uuid::new_v4();
            sheet.charts.push(chart);
            sheet.images.push(serde_json::from_value(serde_json::json!({
                "id":uuid::Uuid::new_v4(),"name":format!("image {i}"),
                "data_url":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC",
                "anchor_start":{"row":i,"col":6},
                "drawing":{"offset_x":0,"offset_y":0,"width":48,"height":48}
            })).unwrap());
        }
    }
    let mut b = Book::default();
    b.hydrate(serde_json::to_value(model).unwrap());
    b
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn isolated_structure_profile(case: &str) {
    let mut b = structure_fixture(true);
    let before = process_metrics::peak_rss_bytes();
    let start = std::time::Instant::now();
    match case {
        "first_move" => {
            b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
        }
        "moves" => {
            for _ in 0..100 {
                b.edit_sheet(0, SheetEdit::MoveTo(1)).unwrap();
            }
        }
        "sparse" => {
            for _ in 0..10 {
                b.edit_sheet(1, SheetEdit::Axis(AxisEdit::insert(SheetAxis::Row, 0, 1)))
                    .unwrap();
                b.travel(false);
            }
        }
        _ => panic!("unknown scenario"),
    }
    let elapsed = start.elapsed();
    let i = usize::from(case == "first_move");
    assert!(std::ptr::eq(
        &b.baseline.records[&(0, 9999, 0)],
        &b.content.records[&(i, 9999, 0)]
    ));
    assert_eq!(
        b.content.drawing(i).unwrap().geometry["images"]
            .as_array()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(
        b.content.drawing(i).unwrap().geometry["charts"]
            .as_array()
            .unwrap()
            .len(),
        65
    );
    println!(
        "{}",
        serde_json::json!({"scenario":case,"cells":10000,"commands_us":elapsed.as_micros(),"structural_bytes":b.undo.bytes,"setup_peak_bytes":before,"peak_rss_bytes":process_metrics::peak_rss_bytes()})
    );
}
