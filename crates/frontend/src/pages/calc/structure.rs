use super::*;

impl Book {
    pub(super) fn rewrite_formulas(&mut self, rewrite: impl Fn(&str, &str) -> String) {
        // The editing surface also displays literal text starting with '='.
        // Compare with the typed cell before deciding whether the input is a formula.
        let mut pending: HashMap<_, _> = self
            .snapshot
            .cells
            .iter_mut()
            .filter(|(_, text)| text.starts_with('='))
            .map(|(&key, text)| (key, text))
            .collect();
        if pending.is_empty() {
            return;
        }
        let names = &self.snapshot.sheets;
        for (si, sheet) in self.content["sheets"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            for pair in sheet
                .get_mut("cells")
                .and_then(|cells| cells.as_array_mut())
                .into_iter()
                .flatten()
            {
                let (Some(row), Some(col)) = (pair[0]["row"].as_u64(), pair[0]["col"].as_u64())
                else {
                    continue;
                };
                let (Ok(row), Ok(col)) = (u32::try_from(row), u32::try_from(col)) else {
                    continue;
                };
                let Some(input) = pending.remove(&(si, row, col)) else {
                    continue;
                };
                let cell = &mut pair[1];
                let formula = if cell_input_text(cell) == *input {
                    let Some(formula) = cell["formula"].as_str() else {
                        continue;
                    };
                    formula
                } else {
                    input.as_str()
                };
                let rewritten = rewrite(formula, &names[si]);
                if rewritten != formula {
                    cell["formula"] = rewritten.into();
                    *input = cell_input_text(cell);
                }
            }
        }
        // New edits need not have a backing JSON record until the next save.
        for ((si, _, _), input) in pending {
            *input = rewrite(input, &names[si]);
        }
    }

    fn rewrite_rules(&mut self, edit: AxisEdit, edited_sheet: usize) {
        let names = &self.snapshot.sheets;
        for (si, sheet) in self.content["sheets"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            for key in ["conditional_formats", "data_validations"] {
                let Some(rules) = sheet.get_mut(key).and_then(|value| value.as_array_mut()) else {
                    continue;
                };
                rules.retain_mut(|rule| {
                    if let Some(formula) = rule.pointer_mut("/rule/CustomFormula")
                        && let Some(text) = formula.as_str()
                    {
                        *formula = edit
                            .rewrite_formula(text, &names[si], &names[edited_sheet])
                            .into();
                    }
                    if si == edited_sheet
                        && let (Ok(start), Ok(end)) = (
                            serde_json::from_value(rule["range_start"].clone()),
                            serde_json::from_value(rule["range_end"].clone()),
                        )
                    {
                        let Some((start, end)) = edit.range(&start, &end) else {
                            return false;
                        };
                        rule["range_start"] = serde_json::json!(start);
                        rule["range_end"] = serde_json::json!(end);
                    }
                    true
                });
            }
        }
    }

    fn rewrite_names(&mut self, edit: AxisEdit, edited_sheet: usize) {
        let Some(sheet_id) = self.content["sheets"][edited_sheet]["id"]
            .as_str()
            .map(str::to_owned)
        else {
            return;
        };
        for named in self
            .content
            .get_mut("named_ranges")
            .and_then(|names| names.as_array_mut())
            .into_iter()
            .flatten()
        {
            if named["sheet_id"].as_str() != Some(&sheet_id) || named["invalid_reference"] == true {
                continue;
            }
            let (Ok(start), Ok(end)) = (
                serde_json::from_value(named["start"].clone()),
                serde_json::from_value(named["end"].clone()),
            ) else {
                continue;
            };
            if let Some((start, end)) = edit.range(&start, &end) {
                for (key, point) in [("start", start), ("end", end)] {
                    named[key]["row"] = point.row.into();
                    named[key]["col"] = point.col.into();
                }
            } else {
                named["invalid_reference"] = true.into();
            }
        }
    }
}

fn visit_drawing_references(
    sheet: &mut serde_json::Value,
    mut visit: impl FnMut(&mut serde_json::Value),
) {
    for (kind, endpoints) in [
        ("images", &["anchor_start"][..]),
        (
            "charts",
            &["anchor_start", "anchor_end", "data_start", "data_end"][..],
        ),
    ] {
        for drawing in sheet
            .get_mut(kind)
            .and_then(|list| list.as_array_mut())
            .into_iter()
            .flatten()
        {
            for &key in endpoints {
                if let Some(point) = drawing.get_mut(key) {
                    visit(point);
                }
            }
            if kind == "charts" {
                for source in drawing
                    .get_mut("series_sources")
                    .and_then(|list| list.as_array_mut())
                    .into_iter()
                    .flatten()
                {
                    for key in ["value_start", "value_end", "label_start", "label_end"] {
                        if let Some(point) = source.get_mut(key) {
                            visit(point);
                        }
                    }
                }
            }
        }
    }
}

impl Editor {
    pub(super) fn row_column(self, column: bool, delete: bool) {
        if !self.finish_edit(false) {
            return;
        }
        let si = self.sheet.get();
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
        let size_key = if column {
            "column_widths"
        } else {
            "row_heights"
        };
        self.book.revise(|b| {
            let coordinate = if column { "col" } else { "row" };
            let mut furthest_drawing = None;
            if !delete && let Some(sheet) = b.content.get_mut("sheets").and_then(|s| s.get_mut(si))
            {
                visit_drawing_references(sheet, |point| {
                    if let Some(index) = point[coordinate].as_u64() {
                        furthest_drawing =
                            furthest_drawing.max(Some(u32::try_from(index).unwrap_or(u32::MAX)));
                    }
                });
            }
            let after_edit = |r, c| edit.cell(syntra_doc_engine::CellRef::new(r, c));
            let cells = b
                .snapshot
                .cells
                .keys()
                .chain(b.snapshot.styles.keys())
                .filter(|(sheet, _, _)| *sheet == si)
                .map(|&(_, r, c)| axis.index(r, c));
            let merges = b
                .snapshot
                .merged_cells
                .get(&si)
                .into_iter()
                .flatten()
                .map(|range| axis.index(range.end.0, range.end.1));
            let sizes = b.content["sheets"][si][size_key]
                .as_object()
                .into_iter()
                .flat_map(|map| map.keys())
                .filter_map(|key| key.parse::<u32>().ok());
            if !edit.fits(cells.chain(merges).chain(sizes).chain(furthest_drawing)) {
                self.status
                    .revise(|v| *v = crate::i18n::t("editor.calc.insert_exceeds_bounds"));
                return;
            }
            // Check every pivot before mutating the snapshot or the undo stack.
            if let Some(pivots) = b
                .content
                .get("pivot_tables")
                .filter(|p| !p.as_array().is_some_and(Vec::is_empty))
            {
                let planned = serde_json::from_value(b.content["sheets"][si]["id"].clone())
                    .ok()
                    .zip(serde_json::from_value::<Vec<_>>(pivots.clone()).ok())
                    .and_then(|(id, pivots)| edit.relocate_pivots(id, &pivots));
                let Some(planned) = planned else {
                    self.status
                        .revise(|v| *v = crate::i18n::t("calc.pivot_edit_conflict"));
                    return;
                };
                b.checkpoint();
                b.content["pivot_tables"] = serde_json::json!(planned);
            } else {
                b.checkpoint();
            }
            b.structure_changed();
            let edited_name = b.snapshot.sheets[si].clone();
            b.rewrite_formulas(|formula, local| edit.rewrite_formula(formula, local, &edited_name));
            b.rewrite_names(edit, si);
            b.rewrite_rules(edit, si);
            fn shift<T>(
                map: &mut HashMap<CellKey, T>,
                si: usize,
                after_edit: impl Fn(u32, u32) -> Option<syntra_doc_engine::CellRef>,
            ) {
                *map = std::mem::take(map)
                    .into_iter()
                    .filter_map(|((s, r, c), value)| {
                        if s != si {
                            return Some(((s, r, c), value));
                        }
                        let point = after_edit(r, c)?;
                        Some(((s, point.row, point.col), value))
                    })
                    .collect();
            }
            shift(&mut b.snapshot.cells, si, after_edit);
            shift(&mut b.snapshot.styles, si, after_edit);
            // The serializer overlays text/style edits on these original typed
            // records. Move them too, or "001" and dates change type on save.
            if let Some(cells) = b.content["sheets"][si]["cells"].as_array_mut() {
                cells.retain_mut(|pair| {
                    let (Some(row), Some(col)) = (pair[0]["row"].as_u64(), pair[0]["col"].as_u64())
                    else {
                        return true;
                    };
                    let Some(point) = after_edit(row as u32, col as u32) else {
                        return false;
                    };
                    pair[0] = serde_json::json!(point);
                    true
                });
            }
            if let Some(ranges) = b.snapshot.merged_cells.get_mut(&si) {
                *ranges = ranges
                    .iter()
                    .filter_map(|range| edit.merged(&ModelMergedRange::from(*range)))
                    .map(|range| MergedRange::from(&range))
                    .collect();
            }
            if let Some(sizes) = b.content["sheets"][si]
                .get_mut(size_key)
                .and_then(|value| value.as_object_mut())
            {
                for (key, size) in std::mem::take(sizes) {
                    if let Ok(index) = key.parse::<u32>() {
                        if let Some(moved) = edit.index(index) {
                            sizes.insert(moved.to_string(), size);
                        }
                    } else {
                        sizes.insert(key, size);
                    }
                }
            }
            visit_drawing_references(&mut b.content["sheets"][si], |point| {
                if let Some(index) = point[coordinate].as_u64() {
                    point[coordinate] = serde_json::json!(edit.anchor_index(index));
                }
            });
        });
        self.layout.revise(|v| *v += 1);
        self.read_active();
    }
}
