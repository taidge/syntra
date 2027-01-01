//! The body fills a set of column tracks above one page-wide footer.
//! Store measured row groups, not copies of text or note bodies.
use super::*;

pub(super) struct Grid {
    pub count: usize,
    flow: ColumnFlow,
    current: usize,
    started: Option<usize>,
}

impl PageFlow {
    // Directly adjacent grids can hand off their final row in the same
    // browser pass. A long note or a hard break interrupts that handoff.
    pub(super) fn carries_grid(
        &self,
        first: usize,
        new_page: bool,
        continued: &BTreeSet<usize>,
    ) -> bool {
        !new_page && first > 0 && self.rows[first - 1].measured && !continued.contains(&(first - 1))
    }
}

impl Grid {
    pub fn new(layout: &SectionLayout, measured: bool) -> Result<Option<Self>, String> {
        let Some(columns) = &layout.columns else {
            return Ok(None);
        };
        let count = columns.count();
        if count < 2 {
            return Ok(None);
        }
        // A fixed-width line can move to another uniform track. A change
        // in width requires rewrapping the original paragraph in the browser.
        let mut flow = if measured {
            columns.measured_flow()?
        } else {
            columns.flow(count - 1)?
        };
        // A continued note owns the page-wide area between two body
        // grids. Keep the section's writing mode on both grids only.
        flow.css.insert_str(0, &layout.flow_style());
        Ok(Some(Self {
            count,
            flow,
            current: 0,
            started: None,
        }))
    }

    fn start(&mut self, out: &mut String, page: bool, turn: bool, inset: Option<(f32, f32)>) {
        if page {
            self.close(out);
        }
        if self.current == 0 {
            let boundary = if page { " data-note-break" } else { "" };
            write!(out, r#"<div data-note-columns{boundary} "#).unwrap();
            if self.flow.balance > 0 {
                out.push_str(&self.flow.balance_attribute());
                if let Some((text, foot)) = inset {
                    write!(
                        out,
                        r#"data-writer-occupied="{text}" data-writer-inherited="{foot}" "#
                    )
                    .unwrap();
                } else {
                    out.push_str("data-writer-carry ");
                }
            }
            write!(
                out,
                r#"style="{}"><div style="position:relative;min-width:0">"#,
                self.flow.css
            )
            .unwrap();
            self.current = 1;
        } else if turn {
            column_divider(out, &self.flow, self.current);
            self.current += 1;
        }
    }

    pub fn close(&mut self, out: &mut String) {
        if self.current > 0 {
            out.push_str("</div></div>");
            self.current = 0;
            self.started = None;
        }
    }
}

impl Notes {
    pub(in super::super) fn has_grid(&self) -> bool {
        self.grid.is_some()
    }

    pub(in super::super) fn close_grid(&mut self, out: &mut String) {
        let Some(grid) = &mut self.grid else { return };
        if grid.current == 0 {
            return;
        }
        grid.close(out);
        if self.variable
            && self.measuring()
            && let Some(row) = self.flow.as_mut().and_then(|flow| flow.rows.last_mut())
            && row.measured
            && row.grid_end.is_none()
        {
            // This probe belongs to the last physical row, even if the
            // browser split one source paragraph across several sheets.
            let top = self.page_bottom - self.available[self.section - 1];
            row.grid_end = Some((self.count, top));
            out.push_str(r#"<div style="height:0;position:relative">"#);
            self.probe(out, "width:1pt;height:1pt;top:-1pt");
            out.push_str("</div>");
        }
    }

    pub(in super::super) fn force_column(&mut self) {
        self.force_column = true;
    }

    pub(in super::super) fn join_column(&mut self, out: &mut String) {
        // Measure the last occupied page of the old track independently
        // from the new one. A continued footnote may already have closed it.
        out.push_str(r#"<div data-writer-section-end style="position:relative;height:0">"#);
        out.push_str(pages::COLUMN_END);
        out.push_str("</div>");
        self.force_column();
        self.grid_boundary(out);
        out.push_str(pages::SECTION);
        out.push_str(r#"<div style="position:relative;height:0"></div>"#);
    }

    // A kept heading and its next paragraph occupy one logical block.
    pub(in super::super) fn grid_boundary(&mut self, out: &mut String) {
        if let (Some(grid), Some(flow)) = (&mut self.grid, &self.flow)
            && flow.rows.len() == self.block
            && grid.started != Some(self.block)
        {
            grid.start(
                out,
                flow.breaks.contains(&self.block),
                if self.variable {
                    self.force_column
                } else {
                    flow.turns.contains(&self.block)
                },
                (!flow.carries_grid(self.block, flow.start_page, &self.continued))
                    .then(|| flow.insets.get(&self.block).copied().unwrap_or_default()),
            );
            grid.started = Some(self.block);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Band {
    pub index: usize,
    pub height: f32,
    pub before: f32,
    pub after: f32,
    pub forced: bool,
    pub header: f32,
}

#[derive(Default)]
pub(super) struct Tracks {
    items: Vec<Band>,
    count: usize,
    limit: f32,
    used: usize,
    cursor: f32,
    after: f32,
}

impl Tracks {
    fn place(&mut self, item: Band, limit: f32) -> bool {
        let bottom = self.cursor + self.after.max(item.before) + item.height;
        if self.used == 0 || item.forced || bottom > limit {
            self.used += 1;
            self.cursor = item.height + item.header;
        } else {
            self.cursor = bottom;
        }
        self.after = item.after;
        self.used <= self.count && self.cursor <= limit
    }

    fn pack(&self, limit: f32, mut turn: impl FnMut(usize)) -> Option<Self> {
        let mut state = Self {
            count: self.count,
            ..Self::default()
        };
        for &item in &self.items {
            let old = state.used;
            if !state.place(item, limit) {
                return None;
            }
            if old > 0 && old != state.used {
                turn(item.index);
            }
        }
        Some(state)
    }

    // Repack only when a new footnote reduces the available page height.
    pub fn push(&mut self, item: Band, count: usize, limit: f32) -> bool {
        if self.items.is_empty() {
            self.count = count;
            self.limit = limit;
        } else if self.limit != limit {
            let Some(mut state) = self.pack(limit, |_| {}) else {
                return false;
            };
            state.items = std::mem::take(&mut self.items);
            state.limit = limit;
            *self = state;
        }
        if !self.place(item, limit) {
            return false;
        }
        self.items.push(item);
        true
    }

    // Find the shortest height that can hold the complete page in reading
    // order. A forced break remains a hard boundary at every trial height.
    pub fn finish(&mut self, turns: &mut BTreeSet<usize>) -> f32 {
        if self.items.is_empty() {
            return 0.;
        }
        let (mut low, mut high) = (0., self.limit);
        while high - low > 0.25 {
            let mid = (high + low) / 2.;
            if self.pack(mid, |_| {}).is_some() {
                high = mid;
            } else {
                low = mid;
            }
        }
        self.pack(high, |i| {
            turns.insert(i);
        });
        *self = Self::default();
        high
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_grids_wait_for_the_tail_and_share_only_the_last_sheet() {
        let continued = BTreeSet::from([0, 2]);
        let mut flow = PageFlow::default();
        for i in 0..3 {
            flow.rows.push(Row {
                start_page: i == 0,
                measured: true,
                columns: 2,
                height: 100.,
                probe: i * 3,
                grid_end: Some((i * 3 + 2, 36.)),
                tail_probe: (i == 0).then_some(9),
                ..Default::default()
            });
        }
        let mut probes = [PageProbe {
            height: 1.,
            y: 45.,
            ..Default::default()
        }; 10];
        probes[9].height = 20.;
        assert!(flow.plan(&probes, &[], &continued, &[]));
        assert!(flow.changed && flow.joined.is_empty());
        assert_eq!(flow.insets, BTreeMap::from([(1, (1., 21.))]));
        assert!(!flow.carries_grid(1, false, &continued));
        assert!(flow.carries_grid(2, false, &continued));
        assert!(!flow.carries_grid(2, true, &continued));
        assert!(flow.plan(&probes, &[], &continued, &[]));
        assert!(flow.joined.contains(&0));
        // A natural page turn inside a grid discards the old sheet's tail.
        for probe in &mut probes[5..9] {
            probe.page = 1;
        }
        assert!(flow.plan(&probes, &[], &continued, &[]));
        assert!(flow.joined.is_empty());
        assert!(flow.plan(&probes, &[], &continued, &[]));
        assert!(!flow.changed);
    }

    #[test]
    fn next_column_keeps_logical_note_sections_across_physical_page_turns() {
        let body = (1..=4)
            .zip(["First", "Second", "Third", "Fourth"])
            .map(|(id, label)| {
                let mut block = DocumentNote::plain(NoteKind::Footnote, 1, label)
                    .blocks
                    .remove(0);
                let Block::Paragraph(p) = &mut block else {
                    unreachable!()
                };
                p.runs.push(TextRun {
                    note: Some(Box::new(DocumentNote::plain(
                        NoteKind::Footnote,
                        id,
                        "Note",
                    ))),
                    ..Default::default()
                });
                block
            })
            .collect();
        let mut doc = WriterDocument {
            body,
            ..Default::default()
        };
        let columns = TextColumns::Equal {
            count: 2,
            gap: 400,
            separator: true,
        };
        doc.professional.first_section.columns = Some(columns.clone());
        doc.professional.sections = (1..4)
            .map(|start_block| DocumentSection {
                start_block,
                page_settings: doc.page_settings.clone(),
                layout: SectionLayout {
                    columns: Some(columns.clone()),
                    break_kind: Some("nextColumn".into()),
                    ..Default::default()
                },
            })
            .collect();
        let render = |doc: &WriterDocument| {
            let mut notes = Notes {
                flow: PageFlow::new(doc),
                ..Default::default()
            };
            notes.reset(true);
            let flow = notes.flow.as_mut().unwrap();
            flow.turns.extend([1, 3]);
            flow.breaks.insert(2);
            let html = render_layout(
                doc,
                &LayoutPlan::new(doc),
                Some(&mut notes),
                false,
                &pages::BodyPages::seed(false),
                &[],
            )
            .unwrap()
            .html;
            assert_eq!(html.matches(pages::SECTION).count(), 4);
            assert_eq!(html.matches(pages::COLUMN_END).count(), 3);
            assert_eq!(html.matches(r#"class="writer-column-break""#).count(), 2);
            assert_eq!(
                notes.entries.iter().map(|e| e.section).collect::<Vec<_>>(),
                [0, 1, 2, 3]
            );
            notes
                .flow
                .unwrap()
                .rows
                .into_iter()
                .map(|row| (row.group, row.force_column))
                .collect::<Vec<_>>()
        };
        assert_eq!(render(&doc), [(1, false), (1, true), (1, true), (1, true)]);
        // Changed paper cannot carry a next-column join. The new sheet
        // still accepts subsequent joins with the same page geometry.
        for section in &mut doc.professional.sections[1..] {
            section.page_settings.width_mm += 12.;
        }
        assert_eq!(render(&doc), [(1, false), (1, true), (2, false), (2, true)]);
    }

    fn line(index: usize) -> Band {
        Band {
            index,
            height: 16.,
            before: 0.,
            after: 0.,
            forced: false,
            header: 0.,
        }
    }

    #[test]
    fn increasing_the_footer_repacks_both_tracks_or_defers_the_reference() {
        let mut grid = Tracks::default();
        for i in 0..6 {
            assert!(grid.push(line(i), 2, 80.));
        }
        // The next footnote leaves exactly three lines per track. Its
        // reference must start a new page, not displace the previous line.
        assert!(!grid.push(line(6), 2, 48.));
        let mut turns = BTreeSet::new();
        assert!((grid.finish(&mut turns) - 48.).abs() < 0.25);
        assert_eq!(turns, BTreeSet::from([3]));
        assert!(grid.push(line(6), 2, 48.));
        assert!((grid.finish(&mut turns) - 16.).abs() < 0.25);
    }

    #[test]
    fn balanced_height_matches_all_legal_splits_of_five_lines() {
        // Exhaustive oracle, independent of the planner's greedy fit test.
        // Each line is one or two units tall. Each gap can force a turn.
        for heights in 0u32..32 {
            for forced in 0u32..16 {
                let height = |i: usize| 8 * (1 + ((heights >> i) & 1));
                let tallest = |turns: u32| {
                    let mut max = 0;
                    let mut track = height(0);
                    for i in 1..5 {
                        if turns & (1 << (i - 1)) != 0 {
                            max = max.max(track);
                            track = 0;
                        }
                        track += height(i);
                    }
                    max.max(track)
                };
                for count in 2..=4 {
                    let best = (0u32..16)
                        .filter(|&t| t & forced == forced && (t.count_ones() as usize) < count)
                        .map(tallest)
                        .min();
                    let mut grid = Tracks::default();
                    let fits = (0..5).all(|i| {
                        grid.push(
                            Band {
                                height: height(i) as f32,
                                forced: i > 0 && forced & (1 << (i - 1)) != 0,
                                ..line(i)
                            },
                            count,
                            80.,
                        )
                    });
                    assert_eq!(fits, best.is_some());
                    if let Some(expected) = best {
                        let mut turns = BTreeSet::new();
                        let limit = grid.finish(&mut turns);
                        let mask = turns.iter().fold(0u32, |m, i| m | (1 << (i - 1)));
                        assert!(turns.len() < count && mask & forced == forced);
                        assert_eq!(tallest(mask), expected);
                        assert!((limit - expected as f32).abs() <= 0.25);
                    }
                }
            }
        }
    }

    #[test]
    fn a_forced_turn_stays_in_place_after_balancing_and_reserving_a_tail() {
        let mut grid = Tracks::default();
        for i in 0..10 {
            let item = Band {
                forced: i == 2,
                ..line(i)
            };
            assert!(grid.push(item, 3, if i == 9 { 64. } else { 96. }));
        }
        let mut turns = BTreeSet::new();
        assert_eq!(grid.finish(&mut turns), 64.);
        assert_eq!(turns, BTreeSet::from([2, 6]));
    }

    #[test]
    fn moving_a_table_group_between_columns_pays_for_its_header_again() {
        let mut grid = Tracks::default();
        for i in 0..4 {
            let row = Band {
                header: 8.,
                ..line(i)
            };
            assert!(grid.push(row, 2, 40.));
        }
        assert!(!grid.push(
            Band {
                header: 8.,
                ..line(4)
            },
            2,
            40.
        ));
        let mut turns = BTreeSet::new();
        assert_eq!(grid.finish(&mut turns), 40.);
        assert_eq!(turns, BTreeSet::from([2]));
    }
}
