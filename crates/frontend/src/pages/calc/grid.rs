//! Grid positions are a UI boundary. Sheet moves reorder IDs, never cell keys.
use super::{CellKey, CellStyle, HashMap};
use serde_json::Value;
use std::collections::{HashSet, hash_map::Entry};
use std::rc::Rc;
use syntra_doc_engine::calc::ArrayFormula;
use uuid::Uuid;

type Point = (u32, u32);
#[derive(Clone, PartialEq, Default, Debug)]
pub(super) struct Grid<T> {
    order: Vec<Uuid>,
    sheets: HashMap<Uuid, Rc<Partition<T>>>,
}
#[derive(Clone, PartialEq, Default, Debug)]
struct Partition<T> {
    values: HashMap<Point, T>,
    references: HashMap<String, HashSet<Point>>,
    arrays: HashMap<Point, ArrayFormula>,
}
pub(super) trait GridValue: Default + Clone {
    fn array_anchor(&self) -> Option<ArrayFormula> {
        None
    }
    fn targets(&self) -> Vec<String> {
        Vec::new()
    }
}
impl GridValue for CellStyle {}
impl GridValue for Rc<Value> {
    fn array_anchor(&self) -> Option<ArrayFormula> {
        use serde::Deserialize;
        let array = self.get("array")?;
        array.get("anchor")?;
        ArrayFormula::deserialize(array).ok()
    }
}
impl Grid<Rc<Value>> {
    pub fn arrays(
        &self,
        i: usize,
    ) -> impl Iterator<Item = (syntra_doc_engine::CellRef, ArrayFormula)> + '_ {
        self.order
            .get(i)
            .and_then(|id| self.sheets.get(id))
            .into_iter()
            .flat_map(|s| {
                s.arrays
                    .iter()
                    .map(|(&(r, c), &a)| (syntra_doc_engine::CellRef::new(r, c), a))
            })
    }
}
impl GridValue for String {
    fn targets(&self) -> Vec<String> {
        if self.starts_with('=') {
            syntra_doc_engine::calc::formula_sheet_targets(self)
        } else {
            vec![]
        }
    }
}

impl<T: GridValue> Partition<T> {
    fn remove(&mut self, p: Point) -> Option<T> {
        let old = self.values.remove(&p)?;
        self.arrays.remove(&p);
        for target in old.targets() {
            if let Some(points) = self.references.get_mut(&target) {
                points.remove(&p);
                if points.is_empty() {
                    self.references.remove(&target);
                }
            }
        }
        Some(old)
    }
}
impl<T: GridValue> Grid<T> {
    pub fn ids(&self) -> &[Uuid] {
        &self.order
    }
    pub fn with_ids(order: Vec<Uuid>) -> Self {
        Self {
            order,
            sheets: HashMap::new(),
        }
    }
    fn sheet_mut(&mut self, si: usize) -> &mut Partition<T> {
        self.order
            .resize_with(self.order.len().max(si + 1), Uuid::new_v4);
        Rc::make_mut(self.sheets.entry(self.order[si]).or_default())
    }
    pub fn get(&self, &(i, r, c): &CellKey) -> Option<&T> {
        self.sheets.get(self.order.get(i)?)?.values.get(&(r, c))
    }
    pub fn contains_key(&self, k: &CellKey) -> bool {
        self.get(k).is_some()
    }
    pub fn insert(&mut self, (i, r, c): CellKey, v: T) -> Option<T> {
        let sheet = self.sheet_mut(i);
        let old = sheet.remove((r, c));
        if let Some(a) = v.array_anchor() {
            sheet.arrays.insert((r, c), a);
        }
        for target in v.targets() {
            sheet.references.entry(target).or_default().insert((r, c));
        }
        sheet.values.insert((r, c), v);
        old
    }
    pub fn remove(&mut self, &(i, r, c): &CellKey) -> Option<T> {
        Rc::make_mut(self.sheets.get_mut(self.order.get(i)?)?).remove((r, c))
    }
    pub fn sheet(&self, i: usize) -> impl Iterator<Item = (CellKey, &T)> {
        self.order
            .get(i)
            .and_then(|id| self.sheets.get(id))
            .into_iter()
            .flat_map(|s| s.values.iter())
            .map(move |(&(r, c), v)| ((i, r, c), v))
    }
    pub fn iter(&self) -> impl Iterator<Item = (CellKey, &T)> {
        (0..self.order.len()).flat_map(|i| self.sheet(i))
    }
    pub fn keys(&self) -> impl Iterator<Item = CellKey> + '_ {
        self.iter().map(|(k, _)| k)
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.sheets.values().map(|s| s.values.len()).sum()
    }
    pub fn extend(&mut self, items: impl IntoIterator<Item = (CellKey, T)>) {
        for (k, v) in items {
            self.insert(k, v);
        }
    }
    pub fn remap(&mut self, si: usize, f: impl Fn(Point) -> Option<Point>) -> Vec<(CellKey, T)> {
        let Some(sheet) = self.order.get(si).and_then(|id| self.sheets.get_mut(id)) else {
            return vec![];
        };
        let sheet = Rc::make_mut(sheet);
        let mut deleted = vec![];
        let moved: Vec<_> = sheet
            .values
            .extract_if(|p, _| f(*p) != Some(*p))
            .filter_map(|(p, v)| {
                if let Some(next) = f(p) {
                    Some((next, v))
                } else {
                    deleted.push(((si, p.0, p.1), v));
                    None
                }
            })
            .collect();
        sheet.values.extend(moved);
        if !sheet.arrays.is_empty() {
            sheet.arrays = sheet
                .arrays
                .drain()
                .filter_map(|(p, a)| Some((f(p)?, a)))
                .collect();
        }
        sheet.references.retain(|_, points| {
            *points = points.drain().filter_map(&f).collect();
            !points.is_empty()
        });
        deleted
    }
    pub fn move_sheet(&mut self, from: usize, to: usize) {
        let id = self.order.remove(from);
        self.order.insert(to, id);
    }
    pub fn reorder(&mut self, targets: &[Option<usize>], ids: &[Uuid]) -> Vec<(CellKey, T)> {
        let mut removed = Vec::new();
        let mut next = ids.to_vec();
        for (si, &id) in self.order.iter().enumerate() {
            if let Some(dest) = targets[si] {
                next[dest] = id;
            } else if let Some(sheet) = self.sheets.remove(&id) {
                removed.extend(
                    Rc::unwrap_or_clone(sheet)
                        .values
                        .into_iter()
                        .map(|((r, c), v)| ((si, r, c), v)),
                );
            }
        }
        self.order = next;
        removed
    }
}
impl Grid<String> {
    pub fn referencing(
        &self,
        edited: usize,
        name: &str,
        include_local: bool,
    ) -> impl Iterator<Item = (CellKey, &String)> {
        let name = name.to_lowercase();
        self.order
            .iter()
            .enumerate()
            .filter_map(|(i, id)| self.sheets.get(id).map(|s| (i, s)))
            .flat_map(move |(i, s)| {
                let explicit = s.references.get(&name);
                let local = (include_local && i == edited)
                    .then(|| s.references.get(""))
                    .flatten();
                explicit
                    .into_iter()
                    .flatten()
                    .chain(
                        local
                            .into_iter()
                            .flatten()
                            .filter(move |p| !explicit.is_some_and(|set| set.contains(p))),
                    )
                    .map(move |&p| ((i, p.0, p.1), &s.values[&p]))
            })
    }
}
impl Grid<Rc<Value>> {
    pub fn get_mut(&mut self, &(i, r, c): &CellKey) -> Option<&mut Rc<Value>> {
        Rc::make_mut(self.sheets.get_mut(self.order.get(i)?)?)
            .values
            .get_mut(&(r, c))
    }
}
impl Grid<CellStyle> {
    pub fn entry(&mut self, (si, r, c): CellKey) -> Entry<'_, Point, CellStyle> {
        self.sheet_mut(si).values.entry((r, c))
    }
}
impl<T: GridValue> std::ops::Index<&CellKey> for Grid<T> {
    type Output = T;
    fn index(&self, key: &CellKey) -> &T {
        self.get(key).expect("missing grid cell")
    }
}

/// Sheet geometry changes independently of embedded data. Structural
/// commands only see anchors and bindings, never image bytes or chart caches.
#[derive(Default, Clone, PartialEq, Debug)]
pub(super) struct Drawings {
    pub geometry: Value,
    pub chart_sheets: HashSet<Uuid>,
    pub chart_scopes: HashSet<Uuid>,
    pub payloads: HashMap<(Uuid, &'static str), Rc<Value>>,
}
const MEDIA: [(&str, &str); 2] = [("images", "data_url"), ("charts", "cached_data")];
impl Drawings {
    fn take(sheet: &mut Value) -> Option<Self> {
        let mut geometry = serde_json::json!({});
        let fields = sheet.as_object_mut()?;
        for (kind, _) in MEDIA {
            if fields
                .get(kind)
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
            {
                geometry[kind] = fields.remove(kind)?;
                if kind == "charts" {
                    fields.insert(kind.into(), Value::Array(vec![]));
                }
            }
        }
        (!geometry.as_object()?.is_empty()).then(|| Self::split(geometry, None))
    }
    pub fn split(mut geometry: Value, prior: Option<&Self>) -> Self {
        let mut payloads = HashMap::new();
        for (kind, key) in MEDIA {
            for item in geometry
                .get_mut(kind)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let Some(id) = item["id"].as_str().and_then(|s| s.parse::<Uuid>().ok()) else {
                    continue;
                };
                let value = item.as_object_mut().unwrap().remove(key);
                let payload = prior
                    .and_then(|p| p.payloads.get(&(id, key)))
                    .cloned()
                    .or_else(|| value.map(Rc::new));
                if let Some(v) = payload {
                    payloads.insert((id, key), v);
                }
                if kind == "images" {
                    item[key] = "".into();
                }
            }
        }
        let mut chart_sheets = HashSet::new();
        let mut chart_scopes = HashSet::new();
        for binding in geometry["charts"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|c| c["source"]["Series"].as_array().into_iter().flatten())
            .flat_map(|s| ["name", "labels", "values"].map(|k| &s[k]))
        {
            if let Some(id) = binding["sheet_id"].as_str().and_then(|v| v.parse().ok()) {
                chart_sheets.insert(id);
            }
            if let Some(id) = binding["scope_sheet_id"]
                .as_str()
                .and_then(|v| v.parse().ok())
            {
                chart_scopes.insert(id);
            }
        }
        Self {
            geometry,
            payloads,
            chart_sheets,
            chart_scopes,
        }
    }
    // Duplication generates new drawing IDs in the same order. Re-key the
    // small payload map without copying either image bytes or chart caches.
    pub fn share_from(&mut self, source: &Self) {
        for (kind, key) in MEDIA {
            let items = |v: &Value| v[kind].as_array().map_or(0, Vec::len);
            for i in 0..items(&self.geometry).min(items(&source.geometry)) {
                let id = |v: &Value| v[kind][i]["id"].as_str()?.parse::<Uuid>().ok();
                if let (Some(old), Some(new)) = (id(&source.geometry), id(&self.geometry))
                    && let Some(data) = source.payloads.get(&(old, key))
                {
                    self.payloads.insert((new, key), data.clone());
                }
            }
        }
    }
    pub fn full(&self) -> Value {
        let mut result = self.geometry.clone();
        for (kind, key) in MEDIA {
            for item in result
                .get_mut(kind)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(id) = item["id"].as_str().and_then(|s| s.parse::<Uuid>().ok())
                    && let Some(v) = self.payloads.get(&(id, key))
                {
                    item[key] = (**v).clone();
                }
            }
        }
        result
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
struct ValidationRules {
    values: Vec<Rc<Value>>,
    targets: HashMap<String, std::collections::BTreeSet<usize>>,
}

impl ValidationRules {
    fn new(values: Vec<Value>) -> Self {
        let mut rules = Self::default();
        for (index, rule) in values.into_iter().enumerate() {
            if let Some(text) = rule["rule"]["CustomFormula"].as_str() {
                Self::update(&mut rules.targets, index, "", text);
            }
            rules.values.push(Rc::new(rule));
        }
        rules
    }

    fn update(
        targets: &mut HashMap<String, std::collections::BTreeSet<usize>>,
        index: usize,
        old: &str,
        new: &str,
    ) {
        use syntra_doc_engine::calc::formula_sheet_targets;
        let before = formula_sheet_targets(old);
        let after = formula_sheet_targets(new);
        if before == after {
            return;
        }
        for name in before.into_iter().filter(|name| !name.is_empty()) {
            if let Entry::Occupied(mut entry) = targets.entry(name) {
                entry.get_mut().remove(&index);
                if entry.get().is_empty() {
                    entry.remove();
                }
            }
        }
        for name in after.into_iter().filter(|name| !name.is_empty()) {
            targets.entry(name).or_default().insert(index);
        }
    }
}

// Axis edits preserve record order and sheet IDs. History needs only the
// records referencing the edited sheet, even for interleaved references.
#[derive(Clone, PartialEq, Debug)]
struct AxisRecords {
    rows: Rc<Vec<Rc<Value>>>,
    positions: Rc<HashMap<Uuid, Vec<usize>>>,
    names: Rc<HashMap<(Option<Uuid>, String), usize>>,
}

impl AxisRecords {
    fn new(key: &str, values: Vec<Value>) -> Self {
        let mut positions: HashMap<Uuid, Vec<usize>> = HashMap::new();
        let mut names = HashMap::new();
        for (i, row) in values.iter().enumerate() {
            let mut add = |id| {
                let indexes = positions.entry(id).or_default();
                if indexes.last() != Some(&i) {
                    indexes.push(i);
                }
            };
            let id = |field: &str| row[field].as_str().and_then(|s| s.parse::<Uuid>().ok());
            if key == "named_ranges" {
                if let Some(name) = row["name"].as_str() {
                    names.insert((id("scope_sheet_id"), name.to_lowercase()), i);
                }
                if let Some(target) = id("sheet_id") {
                    add(target);
                } else if let Ok(range) =
                    <syntra_doc_engine::calc::NamedRange as serde::Deserialize>::deserialize(row)
                {
                    range.target_sheets().for_each(add);
                }
            } else {
                for target in ["source_sheet_id", "target_sheet_id"]
                    .into_iter()
                    .filter_map(id)
                {
                    add(target);
                }
            }
        }
        Self {
            positions: Rc::new(positions),
            names: Rc::new(names),
            rows: Rc::new(values.into_iter().map(Rc::new).collect()),
        }
    }

    fn patch(&mut self, id: Uuid, values: Vec<Value>) {
        let indexes = &self.positions[&id];
        assert_eq!(
            indexes.len(),
            values.len(),
            "axis edit changed record count"
        );
        for (&i, value) in indexes.iter().zip(values) {
            if *self.rows[i] != value {
                Rc::make_mut(&mut self.rows)[i] = Rc::new(value);
            }
        }
    }
}

#[test]
fn axis_records_patch_only_matching_pivots_in_original_order() {
    use serde_json::json;
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let book = json!({
        "sheets":[{"id":a,"name":"A","cells":[]},{"id":b,"name":"B","cells":[]}],
        "pivot_tables":[
            {"source_sheet_id":a,"target_sheet_id":b,"name":"source"},
            {"source_sheet_id":b,"target_sheet_id":b,"name":"unrelated"},
            {"source_sheet_id":b,"target_sheet_id":a,"name":"target"},
            {"source_sheet_id":a,"target_sheet_id":a,"name":"both"}
        ]
    });
    let mut native = Native::from_doc(book.clone());
    let saved = native.clone();
    native.unpack(Some(0));
    let rows = native.layout["pivot_tables"].as_array_mut().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["source", "target", "both"]
    );
    rows[1]["target"] = json!({"row": 5, "col": 1});
    native.pack(Some(0));
    for index in [0, 1, 3] {
        assert!(std::ptr::eq(
            native.reference("pivot_tables", index),
            saved.reference("pivot_tables", index)
        ));
    }
    let mut expected = book["pivot_tables"].clone();
    expected[2]["target"] = json!({"row": 5, "col": 1});
    assert_eq!(native.into_document()["pivot_tables"], expected);
    assert_eq!(saved.into_document()["pivot_tables"], book["pivot_tables"]);
}

// Native payloads are immutable across snapshots. A row edit detaches only
// the affected coordinate map. Rewriting a formula detaches one payload.
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Native {
    pub layout: Value,
    root: HashMap<String, Rc<Value>>,
    references: HashMap<&'static str, AxisRecords>,
    fields: HashMap<Uuid, Rc<Value>>,
    rules: HashMap<Uuid, Rc<ValidationRules>>,
    pub drawings: HashMap<Uuid, Rc<Drawings>>,
    pub records: Grid<Rc<Value>>,
}
impl std::ops::Index<&str> for Native {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&Value::Null)
    }
}
impl Native {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.root
            .get(key)
            .map(Rc::as_ref)
            .or_else(|| self.layout.get(key))
    }
    pub fn chart_name(
        &self,
        scope: Option<Uuid>,
        name: &str,
    ) -> Option<syntra_doc_engine::calc::NamedRange> {
        let records = self.references.get("named_ranges")?;
        let i = *records.names.get(&(scope, name.to_lowercase()))?;
        serde::Deserialize::deserialize(records.rows[i].as_ref()).ok()
    }

    pub fn named_ranges(&self) -> Vec<syntra_doc_engine::calc::NamedRange> {
        self.references
            .get("named_ranges")
            .into_iter()
            .flat_map(|group| group.rows.iter())
            .filter_map(|row| serde::Deserialize::deserialize(row.as_ref()).ok())
            .collect()
    }

    pub fn metadata(&self) -> Value {
        let mut fields: serde_json::Map<_, _> = self
            .root
            .iter()
            .map(|(k, v)| (k.clone(), (**v).clone()))
            .collect();
        for (&key, group) in &self.references {
            fields.insert(
                key.into(),
                Value::Array(group.rows.iter().map(|v| (**v).clone()).collect()),
            );
        }
        if let Some(stamp) = self.layout.get("collaboration_structure") {
            fields.insert("collaboration_structure".into(), stamp.clone());
        }
        Value::Object(fields)
    }
    #[cfg(test)]
    pub fn reference(&self, key: &str, index: usize) -> &Value {
        &self.references[key].rows[index]
    }

    pub fn grid_only(&self, si: usize) -> bool {
        self.drawing(si).is_none()
            && !self
                .references
                .values()
                .any(|group| group.positions.contains_key(&self.records.ids()[si]))
            && self.rules.values().all(|rules| rules.values.is_empty())
            && self.fields(si).as_object().is_some_and(|fields| {
                fields.iter().all(|(key, value)| match key.as_str() {
                    "frozen_rows" | "frozen_cols" => value.as_u64() == Some(0),
                    "column_widths" | "row_heights" => {
                        value.as_object().is_some_and(|v| v.is_empty())
                    }
                    "merged_cells" | "charts" | "images" | "conditional_formats" => {
                        value.as_array().is_some_and(Vec::is_empty)
                    }
                    "default_column_width" | "default_row_height" => true,
                    _ => false,
                })
            })
    }

    pub fn axis_metadata(&self, si: usize) -> Value {
        let id = self.records.ids()[si];
        Value::Object(
            self.references
                .iter()
                .filter_map(|(&key, group)| {
                    let positions = group.positions.get(&id)?;
                    Some((
                        key.into(),
                        Value::Array(
                            positions
                                .iter()
                                .map(|&i| (*group.rows[i]).clone())
                                .collect(),
                        ),
                    ))
                })
                .collect(),
        )
    }
    // Validate before consuming a peer document. A duplicate coordinate
    // must never overwrite its predecessor during partition construction.
    pub fn valid_remote(doc: &Value) -> bool {
        let Some(sheets) = doc["sheets"].as_array() else {
            return false;
        };
        let mut seen = HashSet::new();
        !sheets.is_empty()
            && sheets.iter().all(|sheet| {
                let Some(cells) = sheet["cells"].as_array() else {
                    return false;
                };
                seen.clear();
                cells.iter().all(|pair| {
                    let Some([point, cell]) = pair.as_array().map(Vec::as_slice) else {
                        return false;
                    };
                    let (Some(row), Some(col)) = (point["row"].as_u64(), point["col"].as_u64())
                    else {
                        return false;
                    };
                    cell.is_object()
                        && (cell.get("text_runs").is_none()
                            || <syntra_doc_engine::calc::Cell as serde::Deserialize>::deserialize(
                                cell,
                            )
                            .is_ok_and(|c| c.valid_text_runs()))
                        && row < u64::from(super::NUM_ROWS)
                        && col < u64::from(super::NUM_COLS)
                        && seen.insert((row, col))
                })
            })
    }
    pub fn split(mut layout: Value, ids: Vec<Uuid>) -> Self {
        let mut records = Grid::with_ids(ids);
        let mut drawings = HashMap::new();
        for (i, sheet) in layout["sheets"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(d) = Drawings::take(sheet) {
                drawings.insert(records.ids()[i], Rc::new(d));
            }
            if let Some(cells) = sheet.get_mut("cells").and_then(Value::as_array_mut) {
                for mut pair in std::mem::take(cells) {
                    if let Some(p) = pair.as_array_mut().filter(|p| p.len() == 2) {
                        let key = (
                            i,
                            p[0]["row"].as_u64().unwrap_or(0) as u32,
                            p[0]["col"].as_u64().unwrap_or(0) as u32,
                        );
                        records.insert(key, Rc::new(p[1].take()));
                    }
                }
            }
        }
        let mut native = Self {
            layout,
            records,
            drawings,
            ..Self::default()
        };
        native.pack(None);
        native
    }

    // Keep only sheet identities and the version trail in the mutable layout.
    // Everything else follows its sheet ID, independently of tab order.
    pub fn pack(&mut self, only: Option<usize>) {
        if let Some(layout) = self.layout.as_object_mut() {
            let mut root = std::mem::take(layout);
            for key in ["sheets", "collaboration_structure"] {
                if let Some(value) = root.remove(key) {
                    layout.insert(key.into(), value);
                }
            }
            for key in ["named_ranges", "pivot_tables"] {
                if root.get(key).is_some_and(Value::is_array) {
                    let Some(Value::Array(rows)) = root.remove(key) else {
                        unreachable!()
                    };
                    if let Some(si) = only {
                        self.references
                            .get_mut(key)
                            .expect("indexed axis records")
                            .patch(self.records.ids()[si], rows);
                    } else {
                        self.references.insert(key, AxisRecords::new(key, rows));
                    }
                }
            }
            self.root
                .extend(root.into_iter().map(|(k, v)| (k, Rc::new(v))));
        }
        for (i, sheet) in self.layout["sheets"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if only.is_some_and(|si| si != i) {
                continue;
            }
            let id = self.records.ids()[i];
            let Some(obj) = sheet.as_object_mut() else {
                continue;
            };
            if obj.get("data_validations").is_some_and(Value::is_array) {
                let Value::Array(rules) = obj.remove("data_validations").unwrap() else {
                    unreachable!()
                };
                self.rules.insert(id, Rc::new(ValidationRules::new(rules)));
            }
            let mut fields = std::mem::take(obj);
            for key in ["id", "name", "cells"] {
                if let Some(v) = fields.remove(key) {
                    obj.insert(key.into(), v);
                }
            }
            self.fields.insert(id, Rc::new(Value::Object(fields)));
        }
    }

    pub fn visibility(&self, si: usize) -> syntra_doc_engine::calc::SheetVisibility {
        use syntra_doc_engine::calc::SheetVisibility;
        match self.fields(si).get("visibility") {
            None => SheetVisibility::Visible,
            Some(value) => {
                serde::Deserialize::deserialize(value).unwrap_or(SheetVisibility::VeryHidden)
            }
        }
    }

    pub fn fields(&self, si: usize) -> &Value {
        self.records
            .ids()
            .get(si)
            .and_then(|id| self.fields.get(id))
            .map_or(&Value::Null, Rc::as_ref)
    }
    pub fn validations(&self, si: usize) -> Option<&[Rc<Value>]> {
        self.rules
            .get(self.records.ids().get(si)?)
            .map(|v| v.values.as_slice())
    }

    pub fn referencing_validations(
        &self,
        id: Uuid,
        target: &str,
    ) -> impl Iterator<Item = (usize, &str)> {
        self.rules.get(&id).into_iter().flat_map(move |rules| {
            rules.targets.get(target).into_iter().flatten().map(|&i| {
                (
                    i,
                    rules.values[i]["rule"]["CustomFormula"]
                        .as_str()
                        .expect("indexed formula"),
                )
            })
        })
    }

    pub fn swap_validation(&mut self, id: Uuid, index: usize, text: &mut String) {
        let rules = Rc::make_mut(self.rules.get_mut(&id).expect("validation sheet"));
        let rule = Rc::make_mut(&mut rules.values[index]);
        let Value::String(current) = &mut rule["rule"]["CustomFormula"] else {
            unreachable!("validation formula")
        };
        std::mem::swap(current, text);
        ValidationRules::update(&mut rules.targets, index, text, current);
    }

    pub fn expand(&self, si: usize, sheet: &mut Value) {
        if let Some(fields) = self.fields(si).as_object() {
            sheet.as_object_mut().unwrap().extend(fields.clone());
        }
        if let Some(rules) = self.validations(si) {
            sheet["data_validations"] = Value::Array(rules.iter().map(|v| (**v).clone()).collect());
        }
    }
    pub fn unpack(&mut self, only: Option<usize>) {
        if let Some(si) = only {
            if let Value::Object(records) = self.axis_metadata(si) {
                self.layout.as_object_mut().unwrap().extend(records);
            }
        } else if let Some(layout) = self.layout.as_object_mut() {
            for (key, group) in self.references.drain() {
                let values = Rc::unwrap_or_clone(group.rows)
                    .into_iter()
                    .map(Rc::unwrap_or_clone)
                    .collect();
                layout.insert(key.into(), Value::Array(values));
            }
            layout.extend(self.root.drain().map(|(k, v)| (k, Rc::unwrap_or_clone(v))));
        }
        for (i, sheet) in self.layout["sheets"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if only.is_some_and(|si| si != i) {
                continue;
            }
            let id = self.records.ids()[i];
            if let Some(fields) = self.fields.remove(&id) {
                sheet
                    .as_object_mut()
                    .unwrap()
                    .append(Rc::unwrap_or_clone(fields).as_object_mut().unwrap());
            }
            if let Some(rules) = self.rules.remove(&id) {
                sheet["data_validations"] = Value::Array(
                    Rc::unwrap_or_clone(rules)
                        .values
                        .into_iter()
                        .map(Rc::unwrap_or_clone)
                        .collect(),
                );
            }
        }
    }
    pub fn drawing(&self, si: usize) -> Option<&Drawings> {
        self.drawings
            .get(self.records.ids().get(si)?)
            .map(Rc::as_ref)
    }
    pub fn attach(&self, si: usize, sheet: &mut Value, full: bool) {
        if let Some(d) = self.drawing(si) {
            let mut fields = if full { d.full() } else { d.geometry.clone() };
            sheet
                .as_object_mut()
                .unwrap()
                .append(fields.as_object_mut().unwrap());
        }
    }
    pub fn from_doc(doc: Value) -> Self {
        let ids = super::sheet_ids(&doc);
        Self::split(doc, ids)
    }
    #[cfg(test)]
    pub fn document(&self) -> Value {
        self.clone().into_document()
    }
    pub fn into_document(mut self) -> Value {
        self.unpack(None);
        let mut doc = self.layout;
        for (i, sheet) in doc["sheets"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(d) = self.drawings.get(&self.records.ids()[i]) {
                sheet
                    .as_object_mut()
                    .unwrap()
                    .append(d.full().as_object_mut().unwrap());
            }
            let mut entries: Vec<_> = self.records.sheet(i).collect();
            entries.sort_by_key(|(k, _)| *k);
            sheet["cells"] = Value::Array(
                entries
                    .into_iter()
                    .map(|((_, row, col), v)| serde_json::json!([{"row":row,"col":col},**v]))
                    .collect(),
            );
        }
        doc
    }
}
