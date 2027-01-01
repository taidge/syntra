use super::*;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum SheetEditError {
    MissingSheet,
    InvalidPosition,
    InvalidName,
    DuplicateName,
    LastSheet,
    PivotConflict,
    OutOfBounds,
}

pub enum SheetEdit {
    Add,
    Axis(AxisEdit),
    Rename(String),
    Duplicate,
    MoveTo(usize),
    Visibility(SheetVisibility),
    Delete,
}

impl Workbook {
    /// Apply an edit to a stable identity, returning the sheet to select.
    pub fn edit_sheet(&mut self, id: Uuid, edit: SheetEdit) -> Result<usize, SheetEditError> {
        let index = self
            .sheets
            .iter()
            .position(|s| s.id == id)
            .ok_or(SheetEditError::MissingSheet)?;
        let names = self
            .sheets
            .iter()
            .map(|s| s.name.clone())
            .collect::<Vec<_>>();
        match edit {
            SheetEdit::Axis(axis) => self.try_axis_edit(id, axis).map(|()| index),
            SheetEdit::Add => {
                let mut suffix = self.sheets.len() + 1;
                while sheet_name_taken(&names, &format!("Sheet{suffix}"), None) {
                    suffix += 1;
                }
                self.add_sheet(format!("Sheet{suffix}"));
                Ok(self.sheets.len() - 1)
            }
            SheetEdit::MoveTo(to) => {
                if to >= self.sheets.len() {
                    return Err(SheetEditError::InvalidPosition);
                }
                let sheet = self.sheets.remove(index);
                self.sheets.insert(to, sheet);
                Ok(to)
            }
            SheetEdit::Rename(name) => {
                if !valid_sheet_name(&name) {
                    return Err(SheetEditError::InvalidName);
                }
                if sheet_name_taken(&names, &name, Some(index)) {
                    return Err(SheetEditError::DuplicateName);
                }
                for sheet in &mut self.sheets {
                    sheet.rename_references(&names[index], &name);
                }
                self.sheets[index].name = name;
                Ok(index)
            }
            SheetEdit::Duplicate => {
                let mut sheet = self.sheets[index].clone();
                sheet.id = Uuid::new_v4();
                sheet.name = copy_sheet_name(&names, index);
                sheet.rename_references(&names[index], &sheet.name.clone());
                for chart in &mut sheet.charts {
                    chart.id = Uuid::new_v4();
                    if let super::ChartSource::Series(series) = &mut chart.source {
                        for binding in series
                            .iter_mut()
                            .flat_map(super::SheetChartSource::bindings_mut)
                        {
                            if let super::ChartBinding::Named { scope_sheet_id, .. } = binding
                                && *scope_sheet_id == Some(id)
                            {
                                *scope_sheet_id = Some(sheet.id);
                            }
                        }
                    }
                }
                for image in &mut sheet.images {
                    image.id = Uuid::new_v4();
                }
                // Only the sheet that owns the materialized output owns a pivot.
                let mut copies = Vec::new();
                for pivot in self.pivot_tables.iter().filter(|p| p.target_sheet_id == id) {
                    let mut copy = pivot.clone();
                    copy.id = Uuid::new_v4();
                    copy.target_sheet_id = sheet.id;
                    if copy.source_sheet_id == id {
                        copy.source_sheet_id = sheet.id;
                    }
                    let mut suffix = 2;
                    loop {
                        copy.name = format!("{}_{suffix}", pivot.name);
                        if !self
                            .pivot_tables
                            .iter()
                            .chain(&copies)
                            .any(|p| p.name.eq_ignore_ascii_case(&copy.name))
                        {
                            break;
                        }
                        suffix += 1;
                    }
                    copies.push(copy);
                }
                self.pivot_tables.extend(copies);
                let mut locals: Vec<_> = self
                    .named_ranges
                    .iter()
                    .filter(|r| r.scope_sheet_id == Some(id))
                    .cloned()
                    .collect();
                for range in &mut locals {
                    range.scope_sheet_id = Some(sheet.id);
                    range.remap_sheet(id, sheet.id);
                }
                self.named_ranges.extend(locals);
                self.sheets.push(sheet);
                Ok(self.sheets.len() - 1)
            }
            SheetEdit::Visibility(visibility) => {
                let active = if visibility.is_visible() {
                    index
                } else {
                    self.other_visible_sheet(index)?
                };
                self.sheets[index].visibility = visibility;
                Ok(active)
            }
            SheetEdit::Delete => {
                let active = self.other_visible_sheet(index)?;
                self.sheets.remove(index);
                self.named_ranges.retain(|r| r.scope_sheet_id != Some(id));
                self.pivot_tables
                    .retain(|p| p.source_sheet_id != id && p.target_sheet_id != id);
                for range in self
                    .named_ranges
                    .iter_mut()
                    .filter(|r| r.target_sheets().any(|target| target == id))
                {
                    range.invalid_reference = true;
                }
                for sheet in &mut self.sheets {
                    sheet.relocate_chart_ranges(Some(id), None);
                    sheet.rename_references(&names[index], "");
                }
                Ok(if active > index { active - 1 } else { active })
            }
        }
    }

    fn other_visible_sheet(&self, index: usize) -> Result<usize, SheetEditError> {
        (index + 1..self.sheets.len())
            .chain((0..index).rev())
            .find(|&i| self.sheets[i].is_visible())
            .ok_or(SheetEditError::LastSheet)
    }
}

impl Sheet {
    fn rename_references(&mut self, old: &str, new: &str) {
        for formula in self
            .cells
            .values_mut()
            .filter_map(|cell| cell.formula.as_mut())
            .chain(
                self.data_validations
                    .iter_mut()
                    .filter_map(|rule| match &mut rule.rule {
                        ValidationRule::CustomFormula(value) => Some(value),
                        _ => None,
                    }),
            )
        {
            *formula = rename_sheet_references(formula, old, new);
        }
    }
}
