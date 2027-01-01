//! Hard page boundaries and section changes in the same column grid.
use super::{Block, DocumentSection, TextColumns, WriterDocument};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize)]
pub struct ColumnPlan {
    /// First block and number of explicit column breaks in each grid.
    pub starts: BTreeMap<usize, usize>,
    /// Runs containing next-column sections. Actual line
    /// layout determines column occupancy and page boundaries.
    pub flowing: BTreeSet<usize>,
    /// Logical sections that stay in the current grid.
    pub joins: BTreeSet<usize>,
    /// Explicit column breaks that exhaust a row and therefore turn the page.
    pub wraps: BTreeSet<usize>,
}

impl ColumnPlan {
    /// Each section supplies its first block, column definitions, whether
    /// it requests the next column on matching paper, and its break events
    /// (block index and whether the break is a page break).
    pub fn build<'a, I: IntoIterator<Item = (usize, bool)>>(
        sections: impl IntoIterator<Item = (usize, Option<&'a TextColumns>, bool, I)>,
    ) -> Self {
        let mut plan = Self::default();
        let mut previous = None;
        let mut first = 0;
        let mut events = Vec::new();
        for (start, columns, next, breaks) in sections {
            if next && first < start && columns.zip(previous).is_some_and(|(a, b)| a.same_grid(b)) {
                events.push((start, true));
            } else {
                if first < start {
                    plan.finish(first, previous, &events);
                    events.clear();
                }
                first = start;
            }
            previous = columns;
            for (index, page) in breaks {
                if page {
                    plan.finish(first, columns, &events);
                    events.clear();
                    first = index + 1;
                } else {
                    events.push((index, false));
                }
            }
        }
        plan.finish(first, previous, &events);
        plan
    }

    fn finish(
        &mut self,
        mut first: usize,
        columns: Option<&TextColumns>,
        events: &[(usize, bool)],
    ) {
        let count = columns.map_or(1, |c| c.definition().0);
        if count > 1 && events.iter().any(|&(_, section)| section) {
            self.starts.insert(first, 0);
            self.flowing.insert(first);
            self.joins.extend(
                events
                    .iter()
                    .filter_map(|&(i, section)| section.then_some(i)),
            );
            return;
        }

        if count > 1 && columns.is_some_and(|c| !c.uniform()) {
            // A preceding paragraph can already have consumed extra columns.
            // Resolve even a full row of forced breaks from measured fragments.
            self.starts.insert(first, events.len());
            return;
        }

        let mut used = 0;
        for &(i, section) in events {
            if used + 1 < count {
                used += 1;
            } else {
                self.starts.insert(first, used);
                if !section {
                    self.wraps.insert(i);
                }
                first = i + usize::from(!section);
                used = 0;
            }
        }
        self.starts.insert(first, used);
    }
}

impl WriterDocument {
    pub fn ordered_sections(&self) -> Vec<&DocumentSection> {
        let mut sections = self
            .professional
            .sections
            .iter()
            .filter(|s| s.start_block > 0 && s.start_block < self.body.len())
            .collect::<Vec<_>>();
        sections.sort_by_key(|s| s.start_block);
        sections.dedup_by_key(|s| s.start_block);
        sections
    }

    pub fn column_plan(&self, sections: &[&DocumentSection]) -> ColumnPlan {
        let mut paper = &self.page_settings;
        ColumnPlan::build((0..=sections.len()).map(|i| {
            let (start, layout, next) = if i == 0 {
                (0, &self.professional.first_section, false)
            } else {
                let s = sections[i - 1];
                let next =
                    s.layout.break_kind.as_deref() == Some("nextColumn") && s.same_sheet(paper);
                paper = &s.page_settings;
                (s.start_block, &s.layout, next)
            };
            let end = sections.get(i).map_or(self.body.len(), |s| s.start_block);
            let breaks =
                self.body[start..end]
                    .iter()
                    .enumerate()
                    .filter_map(move |(i, b)| match b {
                        Block::PageBreak => Some((start + i, true)),
                        Block::ColumnBreak { .. } => Some((start + i, false)),
                        _ => None,
                    });
            (start, layout.columns.as_ref(), next, breaks)
        }))
    }
}
