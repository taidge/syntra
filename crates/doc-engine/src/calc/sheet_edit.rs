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
                self.sheets.push(sheet);
                Ok(self.sheets.len() - 1)
            }
            SheetEdit::Delete => {
                if self.sheets.len() == 1 {
                    return Err(SheetEditError::LastSheet);
                }
                self.sheets.remove(index);
                self.pivot_tables
                    .retain(|p| p.source_sheet_id != id && p.target_sheet_id != id);
                for range in self.named_ranges.iter_mut().filter(|r| r.sheet_id == id) {
                    range.invalid_reference = true;
                }
                for sheet in &mut self.sheets {
                    sheet.rename_references(&names[index], "");
                }
                Ok(index.min(self.sheets.len() - 1))
            }
        }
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
