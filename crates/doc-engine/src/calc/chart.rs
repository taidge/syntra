//! One worksheet chart projection for the editor, print and XLSX.
use super::{AxisEdit, CellRef, CellValue, Sheet, SheetChart, Workbook, format_cell_in_system};
use crate::slides::{ChartData, Dataset};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use uuid::Uuid;

/// A rectangular selection follows edits as a whole. Standard chart parts
/// bind fields independently. Neither mode relies on the presence of a cache.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChartSource {
    Selection { start: CellRef, end: CellRef },
    Series(Vec<SheetChartSource>),
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ChartBinding {
    #[default]
    Literal,
    Broken,
    /// Scope is independent of the target sheet. Only the defined name owns
    /// the coordinates, so an axis edit can never move them twice.
    Named {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope_sheet_id: Option<Uuid>,
        name: String,
    },
    Cells {
        // Local references follow the chart when its sheet is duplicated.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet_id: Option<Uuid>,
        start: CellRef,
        end: CellRef,
    },
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SheetChartSource {
    #[serde(default)]
    pub name: ChartBinding,
    #[serde(default)]
    pub labels: ChartBinding,
    pub values: ChartBinding,
}

impl SheetChartSource {
    pub fn bindings(&self) -> [&ChartBinding; 3] {
        [&self.name, &self.labels, &self.values]
    }

    pub(super) fn bindings_mut(&mut self) -> [&mut ChartBinding; 3] {
        [&mut self.name, &mut self.labels, &mut self.values]
    }

    pub(super) fn relocate(&mut self, target: Option<Uuid>, edit: Option<AxisEdit>) {
        for binding in self.bindings_mut() {
            if edit.is_none()
                && target.is_some()
                && matches!(binding, ChartBinding::Named { scope_sheet_id, .. } if *scope_sheet_id == target)
            {
                *binding = ChartBinding::Broken;
                continue;
            }
            if let ChartBinding::Cells {
                sheet_id,
                start,
                end,
            } = binding
                && *sheet_id == target
            {
                if let Some((a, b)) = edit.and_then(|e| e.range(start, end)) {
                    *start = a;
                    *end = b;
                } else {
                    *binding = ChartBinding::Broken;
                }
            }
        }
    }
}

impl ChartBinding {
    fn local(start: CellRef, end: CellRef) -> Self {
        Self::Cells {
            sheet_id: None,
            start,
            end,
        }
    }
    pub(super) fn fits(&self, target: Option<Uuid>, edit: AxisEdit) -> bool {
        !matches!(self, Self::Cells{sheet_id,start,end} if *sheet_id == target && !edit.fits_cells([start.clone(),end.clone()].into_iter()))
    }
}

/// Extra category axes stay separate on export even when the preview uses
/// the first axis. The values are derived, never persisted as a second cache.
pub struct ResolvedChart {
    pub data: ChartData,
    pub categories: Vec<Option<Vec<String>>>,
    pub lookups: usize,
}

impl Workbook {
    pub fn chart_data(
        &self,
        owner: &Sheet,
        chart: &SheetChart,
        limit: usize,
    ) -> Result<ResolvedChart, String> {
        self.chart_data_by_name(owner, chart, limit, |scope, name| {
            let key = name.to_lowercase();
            self.named_ranges
                .iter()
                .find(|r| r.scope_sheet_id == scope && r.name.to_lowercase() == key)
                .cloned()
        })
    }

    pub fn chart_data_by_name(
        &self,
        owner: &Sheet,
        chart: &SheetChart,
        limit: usize,
        lookup: impl Fn(Option<Uuid>, &str) -> Option<super::NamedRange>,
    ) -> Result<ResolvedChart, String> {
        chart.data_with(
            self.metadata.date1904,
            limit,
            lookup,
            |id| match id {
                Some(id) => self.sheets.iter().find(|s| s.id == id),
                None => Some(owner),
            },
            |sheet, r, c| {
                sheet
                    .get_cell(r, c)
                    .map(|cell| (&cell.value, cell.format.number_format.as_deref()))
            },
        )
    }
}

impl SheetChart {
    pub fn sources(&self) -> Cow<'_, [SheetChartSource]> {
        let (a, b) = match &self.source {
            ChartSource::Series(series) => return Cow::Borrowed(series),
            ChartSource::Selection { start, end } => (start, end),
        };
        if a.row == b.row || a.col == b.col {
            return Cow::Owned(vec![SheetChartSource {
                values: ChartBinding::local(a.clone(), b.clone()),
                ..Default::default()
            }]);
        }
        let range = |col| {
            ChartBinding::local(
                CellRef::new(a.row.saturating_add(1), col),
                CellRef::new(b.row, col),
            )
        };
        Cow::Owned(
            (a.col.saturating_add(1)..=b.col.min(a.col.saturating_add(129)))
                .map(|col| {
                    let header = CellRef::new(a.row, col);
                    SheetChartSource {
                        name: ChartBinding::local(header.clone(), header),
                        labels: range(a.col),
                        values: range(col),
                    }
                })
                .collect(),
        )
    }

    pub fn data_with<'a, S: Copy>(
        &self,
        date1904: bool,
        limit: usize,
        lookup: impl Fn(Option<Uuid>, &str) -> Option<super::NamedRange>,
        owner: impl Fn(Option<Uuid>) -> Option<S>,
        cell_at: impl FnMut(S, u32, u32) -> Option<(&'a CellValue, Option<&'a str>)>,
    ) -> Result<ResolvedChart, String> {
        let sources = self.sources();
        let mut data = self.cached_data.clone().unwrap_or(ChartData {
            labels: vec![],
            datasets: vec![],
            presentation: None,
        });
        data.presentation = Some(self.resolved_presentation());
        SeriesProjection {
            sources: &sources,
            data,
            title: &self.title,
            scatter: self.chart_type == super::SheetChartType::Scatter,
            selection: matches!(self.source, ChartSource::Selection { .. }),
        }
        .project(date1904, limit, lookup, owner, cell_at)
    }
}

/// One editable workbook per slide chart. References always have explicit
/// sheet IDs because the chart itself does not belong to any worksheet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartWorkbook {
    pub book: Workbook,
    pub bindings: Vec<SheetChartSource>,
}

impl ChartWorkbook {
    pub fn refresh(
        &mut self,
        kind: crate::slides::ChartType,
        data: &ChartData,
        limit: usize,
    ) -> Result<ResolvedChart, String> {
        if self.bindings.len() != data.datasets.len() {
            return Err("Chart series and workbook bindings do not match".into());
        }
        if self.book.recalculate().budget_exceeded {
            return Err("Chart workbook calculation budget exceeded".into());
        }
        let names = self
            .book
            .named_ranges
            .iter()
            .map(|r| ((r.scope_sheet_id, r.name.to_lowercase()), r))
            .collect::<std::collections::BTreeMap<_, _>>();
        SeriesProjection {
            sources: &self.bindings,
            data: data.clone(),
            title: "",
            scatter: kind == crate::slides::ChartType::Scatter,
            selection: false,
        }
        .project(
            self.book.metadata.date1904,
            limit,
            |scope, name| names.get(&(scope, name.to_lowercase())).copied().cloned(),
            |id| self.book.sheets.iter().find(|s| Some(s.id) == id),
            |sheet, r, c| {
                sheet
                    .get_cell(r, c)
                    .map(|cell| (&cell.value, cell.format.number_format.as_deref()))
            },
        )
    }
}

struct SeriesProjection<'a> {
    sources: &'a [SheetChartSource],
    title: &'a str,
    data: ChartData,
    scatter: bool,
    selection: bool,
}
impl SeriesProjection<'_> {
    fn project<'a, S: Copy>(
        self,
        date1904: bool,
        limit: usize,
        lookup: impl Fn(Option<Uuid>, &str) -> Option<super::NamedRange>,
        owner: impl Fn(Option<Uuid>) -> Option<S>,
        mut cell_at: impl FnMut(S, u32, u32) -> Option<(&'a CellValue, Option<&'a str>)>,
    ) -> Result<ResolvedChart, String> {
        let Self {
            sources,
            mut data,
            title,
            scatter,
            selection,
        } = self;
        if sources.len() > 128 {
            return Err("Chart exceeds the series limit".into());
        }
        let mut categories = vec![];
        let mut remaining = limit;
        let display = |cell: Option<(&CellValue, Option<&str>)>| {
            cell.map(|(v, f)| format_cell_in_system(v, f, date1904).text)
                .unwrap_or_default()
        };
        let numeric = |cell: Option<(&CellValue, Option<&str>)>| match cell {
            Some((CellValue::Number(n), _)) if n.is_finite() => Some(*n),
            _ => None,
        };
        let mut text_budget = crate::MAX_DOCUMENT_CONTENT_BYTES;
        if let Some(style) = &mut data.presentation {
            style.date1904 = date1904;
            style.value_formats.resize_with(sources.len(), Vec::new);
        }
        for (i, source) in sources.iter().enumerate() {
            if i == data.datasets.len() {
                data.datasets.push(Dataset {
                    x_values: None,
                    name: if sources.len() == 1 {
                        title.to_owned()
                    } else {
                        format!("Series {}", i + 1)
                    },
                    values: vec![],
                    color: None,
                });
            }
            let series = &mut data.datasets[i];
            let mut read = |binding: &ChartBinding| {
                let mut charge = |range: &super::MergedRange| {
                    remaining = remaining
                        .checked_sub(range.size()?)
                        .ok_or("Chart point expansion budget exceeded")?;
                    Ok::<_, String>(())
                };
                let get = |id| owner(id).ok_or("Unknown chart source worksheet");
                let areas = match binding {
                    ChartBinding::Literal => return Ok(None),
                    ChartBinding::Broken => return Ok(Some(Vec::new())),
                    ChartBinding::Cells {
                        sheet_id,
                        start,
                        end,
                    } => vec![(
                        *sheet_id,
                        super::MergedRange {
                            start: start.clone(),
                            end: end.clone(),
                        },
                    )],
                    ChartBinding::Named {
                        scope_sheet_id,
                        name,
                    } => {
                        let range =
                            lookup(*scope_sheet_id, name).ok_or("Missing chart defined name")?;
                        if range.invalid_reference {
                            return Ok(Some(Vec::new()));
                        }
                        range
                            .areas(&lookup, |area, kind| {
                                let sheet = get(Some(area.sheet_id))?;
                                charge(&area.range)?;
                                area.range
                                    .read_argument(kind, |r, c| cell_at(sheet, r, c).map(|v| v.0))
                            })?
                            .map(|a| (Some(a.sheet_id), a.range))
                            .collect()
                    }
                };
                let mut cells = Vec::new();
                for (id, area) in areas {
                    if area.start.row != area.end.row && area.start.col != area.end.col {
                        return Err("Named chart data must be a row or column".into());
                    }
                    let sheet = get(id)?;
                    charge(&area)?;
                    for r in area.start.row..=area.end.row {
                        for c in area.start.col..=area.end.col {
                            let cell = cell_at(sheet, r, c);
                            if let Some((
                                CellValue::Text(text)
                                | CellValue::Date(text)
                                | CellValue::Error(text),
                                _,
                            )) = cell
                            {
                                text_budget = text_budget
                                    .checked_sub(text.len())
                                    .ok_or("Chart text expansion budget exceeded")?;
                            }
                            cells.push(cell);
                        }
                    }
                }
                Ok::<_, String>(Some(cells))
            };
            if let Some(name) = read(&source.name)? {
                if name.len() > 1 {
                    return Err("Chart series name must reference one cell".into());
                }
                series.name = name
                    .into_iter()
                    .next()
                    .map(display)
                    .unwrap_or_else(|| "#REF!".into());
            }
            let value_cells = read(&source.values)?;
            let cells = read(&source.labels)?;
            if let Some(values) = value_cells {
                if let Some(style) = &mut data.presentation {
                    let codes = &mut style.value_formats[i];
                    codes.clear();
                    let formats = values
                        .iter()
                        .map(|cell| cell.and_then(|(_, f)| f).unwrap_or("General"));
                    let mut probe = formats.clone();
                    if let Some(first) = probe.next() {
                        if probe.all(|code| code == first) {
                            text_budget = text_budget
                                .checked_sub(first.len())
                                .ok_or("Chart number format budget exceeded")?;
                            codes.push(first.to_owned());
                        } else {
                            for code in formats {
                                text_budget = text_budget
                                    .checked_sub(code.len())
                                    .ok_or("Chart number format budget exceeded")?;
                                codes.push(code.to_owned());
                            }
                        }
                    }
                }
                series.values = values
                    .into_iter()
                    .map(|v| numeric(v).unwrap_or(0.))
                    .collect();
            }
            if scatter {
                if let Some(xs) = cells {
                    series.x_values = Some(xs.into_iter().map(numeric).collect());
                }
                continue;
            }
            let mut labels = cells.map(|c| c.into_iter().map(display).collect::<Vec<_>>());
            if i == 0 {
                if let Some(axis) = labels.take() {
                    data.labels = axis
                } else if selection {
                    data.labels = (1..=series.values.len()).map(|n| n.to_string()).collect()
                }
            }
            categories.push(labels.filter(|axis| *axis != data.labels));
        }
        Ok(ResolvedChart {
            data,
            categories,
            lookups: limit - remaining,
        })
    }
}
