//! Expand oversized body paragraphs only. Locate line starts in a disposable
//! print, then feed them to the same page and footnote planner as short text.
use super::*;

pub(super) type Point = (usize, usize); // source run and UTF-8 byte offset

#[derive(Default)]
pub(super) struct Lines {
    pub(super) packed: bool,
    // Empty while awaiting the glyph pass. Never key this by a measured row:
    // expanding an earlier paragraph or table changes all subsequent rows.
    ordinal: usize,
    cuts: BTreeMap<usize, Vec<Point>>,
    measured: Vec<ParagraphProbe>,
    batches: Vec<(usize, std::ops::Range<usize>)>,
}

struct ParagraphProbe {
    id: usize,
    row: usize,
    probe: usize,
}

#[derive(Default, Clone, Copy)]
pub(in super::super) struct Part {
    start: Point,
    end: Option<Point>,
    pub measure: bool,
    heights: usize,
}

fn text_anchor(run: &TextRun) -> bool {
    run.picture
        .as_ref()
        .and_then(|pic| pic.anchor.as_ref())
        .is_some_and(|a| a.wrap == "wrapNone" && (a.follows_character() || a.follows_line()))
}

impl Part {
    pub(super) fn split(
        runs: &[TextRun],
        cuts: &[Point],
        packed: bool,
    ) -> Result<Vec<Self>, String> {
        for &(run, byte) in cuts {
            let text = runs.get(run).ok_or("Unknown measured paragraph run")?;
            if packed && byte == 0 && text.field.is_some() {
                continue;
            }
            let valid_offset = match &text.picture {
                Some(pic) => byte == 0 && pic.anchor.is_none(),
                None => byte < text.text.len() && text.text.is_char_boundary(byte),
            };
            if !valid_offset || text.field.is_some() || text.note.is_some() {
                return Err("Invalid measured paragraph offset".into());
            }
        }
        let mut start = (0, 0);
        Ok(cuts
            .iter()
            .copied()
            // A floating run immediately before the first character
            // belongs to the new line, including across a page break.
            .map(|(mut run, byte)| {
                while byte == 0 && run > 0 && text_anchor(&runs[run - 1]) {
                    run -= 1;
                }
                Some((run, byte))
            })
            .chain([None])
            .map(|end| {
                let part = Part {
                    start,
                    end,
                    measure: cuts.is_empty(),
                    heights: 0,
                };
                if let Some(point) = end {
                    start = point;
                }
                part
            })
            .collect())
    }

    pub fn measurement(self, notes: Option<&mut Notes>) -> String {
        if self.measure {
            if notes
                .as_ref()
                .and_then(|n| n.flow.as_ref())
                .is_some_and(|f| f.lines.packed)
            {
                return " data-writer-measure-lines data-writer-preflight".into();
            }
            return " data-writer-measure-lines".into();
        }
        if self.heights > 0 {
            let notes = notes.unwrap();
            let start = notes.block + 1;
            notes
                .flow
                .as_mut()
                .unwrap()
                .lines
                .batches
                .push((notes.count, start..start + self.heights));
            return format!(r#" data-writer-measure-lines="{}""#, self.heights);
        }
        String::new()
    }

    // Field locations are measured separately from line heights. Only
    // notes and floating drawings need their own row in this pass.
    fn can_share(self, runs: &[TextRun]) -> bool {
        !self.first()
            && !self.last()
            && self.runs(runs).all(|(_, r, _)| {
                r.note.is_none() && r.picture.as_ref().is_none_or(|pic| pic.anchor.is_none())
            })
    }

    pub fn joins_word(self, runs: &[TextRun], j: usize) -> bool {
        j > self.start.0
            && text_anchor(&runs[j])
            && runs[j - 1].text.ends_with(' ')
            && runs
                .get(j + 1)
                .is_some_and(|r| !r.text.is_empty() && !r.text.starts_with(char::is_whitespace))
    }

    pub fn first(self) -> bool {
        self.start == (0, 0)
    }

    pub fn last(self) -> bool {
        self.end.is_none()
    }

    // A soft wrap remains justified even when it ends a physical fragment.
    // An explicit line break and the end of the paragraph stay ragged.
    pub fn soft_wrap(self, runs: &[TextRun]) -> bool {
        let Some((run, byte)) = self.end else {
            return false;
        };
        let previous = if byte > 0 {
            &runs[run].text[..byte]
        } else {
            runs[..run]
                .iter()
                .rev()
                .find(|r| !r.text.is_empty() || r.note.is_some())
                .map_or("", |r| &r.text)
        };
        !previous.ends_with(['\n', '\r'])
    }

    pub fn runs(self, runs: &[TextRun]) -> impl Iterator<Item = (usize, &TextRun, &str)> {
        let (last, end) = self.end.unwrap_or((runs.len(), 0));
        // A paragraph anchor belongs to its first fragment, even when the
        // drawing's XML run occurs much later. Inline and character-relative
        // drawings, in contrast, move with their neighbours in the text.
        fn anchored(run: &TextRun) -> bool {
            run.picture
                .as_ref()
                .and_then(|p| p.anchor.as_ref())
                .is_some_and(|a| !a.follows_character() && !a.follows_line())
        }
        let floating = runs
            .iter()
            .take(if self.first() { runs.len() } else { 0 })
            .enumerate()
            .filter(|(_, r)| anchored(r))
            .map(|(i, r)| (i, r, r.text.as_str()));
        let text = runs[self.start.0..last + usize::from(end != 0)]
            .iter()
            .enumerate()
            .filter(|(_, r)| !anchored(r))
            .map(move |(index, run)| {
                let i = self.start.0 + index;
                let from = if index == 0 { self.start.1 } else { 0 };
                let to = if i == last { end } else { run.text.len() };
                (i, run, &run.text[from..to])
            });
        floating.chain(text)
    }
}

impl Notes {
    // Consecutive independent paragraphs use the same height channel as
    // the interior lines of a split paragraph. The leader still has real
    // page probes. A changed width, keep chain or note ends the batch.
    pub(in super::super) fn paragraph_batch(
        &self,
        section: &[Block],
        formats: &HashMap<uuid::Uuid, &ParagraphFormat>,
    ) -> Part {
        let Some(flow) = self.flow.as_ref() else {
            return Part::default();
        };
        let lines = &flow.lines;
        if !self.measuring()
            || self.variable && self.has_grid()
            || lines.packed
            || self.block != flow.rows.len()
            || lines.shared_probe(self.block).is_some()
        {
            return Part::default();
        }
        let count = section
            .iter()
            .take(256)
            .enumerate()
            .take_while(|&(i, block)| {
                let Block::Paragraph(p) = block else {
                    return false;
                };
                let row = self.block + i;
                (i == 0 || !flow.turns.contains(&row) && !flow.breaks.contains(&row))
                    && !lines.cuts.contains_key(&(lines.ordinal + i))
                    && !formats
                        .get(&p.id)
                        .is_some_and(|f| f.keep_next == Some(true))
                    && p.runs
                        .iter()
                        .all(|run| run.note.is_none() && run.picture.is_none())
            })
            .count();
        Part {
            heights: count.saturating_sub(1),
            ..Part::default()
        }
    }

    // Count eligible source paragraphs, never fragment rows or mutable model ids.
    pub(in super::super) fn parts(
        &mut self,
        runs: &[TextRun],
    ) -> Result<Option<Vec<Part>>, String> {
        if self.variable && self.has_grid() {
            return Ok(None);
        }
        let Some(flow) = &mut self.flow else {
            return Ok(None);
        };
        let lines = &mut flow.lines;
        let id = lines.ordinal;
        lines.ordinal += 1;
        let cuts = lines.cuts.get(&id);
        if cuts.is_none_or(Vec::is_empty) && !self.prefix.is_empty() {
            lines.measured.push(ParagraphProbe {
                id,
                row: self.block,
                probe: lines.shared_probe(self.block).unwrap_or(self.count),
            });
        }
        let Some(cuts) = cuts else { return Ok(None) };
        let mut parts = Part::split(runs, cuts, lines.packed)?;
        // A batch walks following siblings. Start a new one at every
        // physical column or sheet boundary, even as the plan changes.
        if !lines.packed && !self.prefix.is_empty() && parts.len() >= 128 {
            let mut leader: Option<usize> = None;
            for i in 0..parts.len() {
                if !parts[i].can_share(runs) {
                    leader = None;
                    continue;
                }
                let block = self.block + i;
                if let Some(start) = leader
                    && i - start < 256
                    && !flow.turns.contains(&block)
                    && !flow.breaks.contains(&block)
                {
                    parts[start].heights += 1;
                } else {
                    leader = Some(i);
                }
            }
        }
        Ok(Some(parts))
    }
}

// Keep at least two lines at each end, like widows/orphans:2.
pub(super) fn keep_pairs(cuts: &mut Vec<Point>) -> bool {
    if cuts.len() < 3 {
        return false;
    }
    cuts.pop();
    cuts.remove(0);
    true
}

impl Lines {
    pub fn active(&self) -> bool {
        !self.cuts.is_empty()
    }

    pub fn reset(&mut self) {
        self.ordinal = 0;
        self.measured.clear();
        self.batches.clear();
    }

    pub fn shared_probe(&self, block: usize) -> Option<usize> {
        self.batches
            .last()
            .filter(|(_, range)| range.contains(&block))
            .map(|(probe, _)| *probe)
    }

    pub fn measure_heights(
        &self,
        rows: &mut [Row],
        mut heights: BTreeMap<usize, Vec<f32>>,
    ) -> Result<(), String> {
        for (probe, range) in &self.batches {
            let sizes = heights
                .remove(probe)
                .filter(|sizes| sizes.len() == range.len())
                .ok_or("Missing Writer line heights")?;
            for (row, height) in rows[range.clone()].iter_mut().zip(sizes) {
                row.line_height = Some(height);
            }
        }
        if !heights.is_empty() {
            return Err("Unexpected Writer line heights".into());
        }
        Ok(())
    }

    pub fn expand(
        &mut self,
        rows: &[Row],
        probes: &[PageProbe],
        starts: &mut BTreeMap<usize, Vec<Point>>,
    ) -> Result<bool, String> {
        let mut changed = false;
        for para in &mut self.measured {
            let start = probes[para.probe];
            let end = probes[para.probe + 1];
            let row = &rows[para.row];
            if let Some(cuts) = self.cuts.get_mut(&para.id) {
                *cuts = starts
                    .remove(&para.probe)
                    .ok_or("Missing measured paragraph lines")?;
                if keep_pairs(cuts) {
                    changed = true;
                } else {
                    self.cuts.remove(&para.id);
                }
            } else if row.line_height.map_or_else(
                || start.page != end.page || end.y + end.height - start.y + NOTE_START > row.height,
                |height| height + NOTE_START > row.height,
            ) {
                self.cuts.insert(para.id, Vec::new());
                changed = true;
            }
        }
        Ok(changed)
    }
}

// A long fixed-pitch paragraph can contain thousands of fields or drawings. Get
// the browser's actual soft wraps with the current field values, pack
// those lines with the ordinary footer planner, then verify the physical
// edges of every resulting fragment instead of linking every field.
pub(in super::super) fn packed_pages(
    doc: &WriterDocument,
    plan: &LayoutPlan,
    fields: &pages::BodyPages,
    labels: &[String],
    notes: &mut Notes,
    mut origins: impl FnMut(&[u8], &str, usize) -> Result<PageProbes, String>,
    mut print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Option<(Vec<usize>, usize)>, String> {
    let [Block::Paragraph(p)] = doc.body.as_slice() else {
        return Ok(None);
    };
    if labels.len() + p.runs.iter().filter(|r| r.picture.is_some()).count() < 128 {
        return Ok(None);
    }
    let layout = &doc.professional;
    let Some(format) = layout.paragraph_formats.iter().find(|f| f.block_id == p.id) else {
        return Ok(None);
    };
    let Some(pitch) = format.line_height_pt else {
        return Ok(None);
    };
    if format.line_height_at_least
        || pitch < 1.
        || !plan.sections.is_empty()
        || layout.first_section.columns.is_some()
        || !layout.first_section.flow_style().is_empty()
        || !layout.bibliography.is_empty()
        || format.numbering_label.is_some()
        || !format.tabs.is_empty()
        || p.runs.iter().any(|r| {
            (r.picture.as_ref().is_some_and(|pic| pic.anchor.is_some()) && !text_anchor(r))
                || r.text.contains(['\t', '\n', '\r'])
                || r.note
                    .as_ref()
                    .is_some_and(|n| n.kind != NoteKind::Footnote)
        })
        || labels.len() != p.runs.iter().filter(|r| r.field.is_some()).count()
    {
        return Ok(None);
    }
    let mut flow = PageFlow::default();
    flow.lines.packed = true;
    flow.lines.cuts.insert(0, Vec::new());
    *notes = Notes {
        flow: Some(flow),
        previous: std::mem::take(&mut notes.previous),
        language: layout.numbering_language().map(str::to_owned),
        ..Default::default()
    };
    let mut probe = |notes: &mut Notes| -> Result<PageProbes, String> {
        notes.reset(true);
        let layout = render_layout(doc, plan, Some(notes), true, fields, labels)?;
        let bytes = print(&layout.html)?;
        let result = origins(&bytes, &notes.prefix, notes.count)?;
        if result.positions.len() != notes.count {
            return Err("Incomplete paragraph measurements".into());
        }
        Ok(result)
    };
    let mut measured = probe(notes)?;
    let flow = notes.flow.as_mut().unwrap();
    let Some(cuts) = measured
        .line_starts
        .remove(&0)
        .filter(|cuts| cuts.len() >= 3)
    else {
        return Ok(None);
    };
    let positions = &measured.positions;
    let heights = notes
        .entries
        .iter()
        .map(|e| positions[e.probe + 1].height.ceil() + 1.)
        .collect::<Vec<_>>();
    let marks = p
        .runs
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.note.as_ref().map(|_| i))
        .collect::<Vec<_>>();
    if marks.len() != heights.len() {
        return Ok(None);
    }
    let Some(starts) = flow.pack(&cuts, &marks, positions, &heights, pitch) else {
        return Ok(None);
    };
    if starts.is_empty() {
        return Ok(None);
    }
    let page = |i| starts.partition_point(|&point| point <= (i, 0));
    // On a later field pass the note labels used to measure the lines
    // must still be valid (notably when each page restarts at 9).
    if !notes.previous.is_empty()
        && marks
            .iter()
            .zip(&notes.previous)
            .any(|(&i, placement)| page(i) != placement.marker.page)
    {
        return Ok(None);
    }
    let locations = p
        .runs
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            r.field
                .as_deref()
                .filter(|f| f.needs_location(fields.track_sequences))
                .map(|_| page(i))
        })
        .collect();
    notes.previous = marks
        .iter()
        .zip(heights)
        .map(|(&i, height)| Placement {
            marker: PageProbe {
                page: page(i),
                ..Default::default()
            },
            height,
            ..Default::default()
        })
        .collect();
    let count = starts.len() + 1;
    flow.breaks = (1..count).collect();
    flow.lines.cuts.insert(0, starts);
    let physical = probe(notes)?;
    if !notes.resolve(physical)? || notes.flow.is_none() {
        return Ok(None);
    }
    notes.reset(false);
    Ok(Some((locations, count)))
}

impl PageFlow {
    fn pack(
        &mut self,
        cuts: &[Point],
        marks: &[usize],
        positions: &[PageProbe],
        heights: &[f32],
        pitch: f32,
    ) -> Option<Vec<Point>> {
        let row = self.rows.pop()?;
        // Preserve two lines at both ends (widows and orphans).
        let starts = std::iter::once((0, 0)).chain(cuts[1..cuts.len() - 1].iter().copied());
        let last = cuts.len() - 2;
        for (i, point) in starts.enumerate() {
            self.rows.push(Row {
                start_page: i == 0,
                columns: 1,
                height: row.height,
                first_note: marks.partition_point(|&r| (r, 0) < point),
                line_height: Some(if i == 0 || i == last {
                    pitch * 2.
                } else {
                    pitch
                }),
                spacing: Spacing {
                    before: if i == 0 { row.spacing.before } else { 0. },
                    after: 0.,
                    line_height: 1.,
                },
                ..Default::default()
            });
        }
        if !self.plan(positions, heights, &BTreeSet::new(), &[]) {
            return None;
        }
        Some(self.breaks.iter().map(|&i| cuts[i]).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_fragments_preserve_pairs_at_both_edges_and_charge_the_reference_line() {
        let pack = |lines: usize, marks: &[usize]| {
            let mut flow = PageFlow::default();
            flow.rows.push(Row {
                height: 716.,
                spacing: Spacing {
                    before: 0.,
                    after: 0.,
                    line_height: 1.,
                },
                ..Default::default()
            });
            let positions = [PageProbe::default(); 2];
            let cuts = (1..lines).map(|i| (2 * i, 0)).collect::<Vec<_>>();
            flow.pack(&cuts, marks, &positions, &vec![17.; marks.len()], 16.)
        };
        assert_eq!(pack(44, &[]), Some(vec![]));
        assert_eq!(pack(45, &[]), Some(vec![(86, 0)]));
        assert_eq!(pack(92, &[]), Some(vec![(88, 0), (176, 0)]));
        // A reference follows the field on line 44. When it moves,
        // the first page must not claim any room for that footnote.
        assert_eq!(pack(92, &[87]), Some(vec![(86, 0), (172, 0)]));
        assert_eq!(pack(92, &[89]), Some(vec![(88, 0), (174, 0)]));
    }

    #[test]
    fn exact_lines_inherit_the_text_font_only_for_unstyled_fields() {
        let mut runs = [
            TextRun::plain("label"),
            TextRun {
                field: Some(Box::new(FieldRun::Field {
                    kind: PageField::Page,
                    format: None,
                })),
                ..Default::default()
            },
        ];
        runs[0].font_family = Some("Courier New".into());
        runs[0].font_size = Some(10.);
        let mut format = ParagraphFormat {
            line_height_pt: Some(16.),
            ..Default::default()
        };
        let style = |runs: &[TextRun], format: &ParagraphFormat| {
            writer_paragraph_style(runs, Some(format), Alignment::Left, Spacing::default())
        };
        let exact = style(&runs, &format);
        assert!(exact.contains("font-size:10pt") && exact.contains("Courier New"));
        format.line_height_at_least = true;
        assert!(!style(&runs, &format).contains("font-size:10pt"));
        format.line_height_at_least = false;
        runs[1].font_family = Some("Arial".into());
        runs[1].font_size = Some(12.);
        let mixed = style(&runs, &format);
        assert!(!mixed.contains("font-size:10pt") && !mixed.contains("Courier New"));
    }

    #[test]
    fn field_lines_share_height_probes_but_keep_independent_locations() {
        let mut flow = PageFlow::default();
        flow.lines
            .cuts
            .insert(0, (1..151).map(|i| (2 * i, 0)).collect());
        let mut notes = Notes {
            flow: Some(flow),
            ..Default::default()
        };
        notes.reset(true);
        let mut runs = Vec::new();
        for _ in 0..151 {
            runs.push(TextRun::plain("label"));
            runs.push(TextRun {
                field: Some(Box::new(FieldRun::Field {
                    kind: PageField::Page,
                    format: None,
                })),
                ..Default::default()
            });
        }
        let parts = notes.parts(&runs).unwrap().unwrap();
        assert_eq!(parts[1].heights, 148);
        let locations: Vec<_> = parts
            .iter()
            .flat_map(|p| p.runs(&runs))
            .filter_map(|(i, run, _)| run.field.is_some().then_some(i))
            .collect();
        assert_eq!(locations, (1..302).step_by(2).collect::<Vec<_>>());
    }

    #[test]
    fn ordinary_batches_follow_source_boundaries_and_recheck_tall_paragraphs() {
        let mut doc = WriterDocument::default();
        for _ in 0..10_001 {
            doc.add_paragraph("abc");
        }
        let mut notes = Notes {
            flow: PageFlow::new(&doc),
            ..Default::default()
        };
        notes.reset(true);
        let mut html = String::new();
        notes
            .begin(
                &SectionLayout::default(),
                &PageSettings::default(),
                &mut html,
                1,
            )
            .unwrap();
        let formats = HashMap::new();
        let batch = |n: &Notes| n.paragraph_batch(&doc.body, &formats).heights;
        assert_eq!(batch(&notes), 255);
        notes.flow.as_mut().unwrap().breaks.insert(12);
        assert_eq!(batch(&notes), 11);
        notes.flow.as_mut().unwrap().turns.insert(8);
        assert_eq!(batch(&notes), 7);
        let Block::Paragraph(p) = &doc.body[4] else {
            unreachable!()
        };
        let format = ParagraphFormat {
            keep_next: Some(true),
            ..Default::default()
        };
        let kept = HashMap::from([(p.id, &format)]);
        assert_eq!(notes.paragraph_batch(&doc.body, &kept).heights, 3);
        assert_eq!(notes.paragraph_batch(&doc.body[..3], &formats).heights, 2);
        for i in 0..8 {
            let part = notes.paragraph_batch(&doc.body[i..], &formats);
            assert_eq!(part.heights, if i == 0 { 7 } else { 0 });
            notes.parts(&p.runs).unwrap();
            part.measurement(Some(&mut notes));
            notes.row(None, &mut html, Spacing::default());
            notes.end_block(&mut html, false);
        }
        assert_eq!(notes.count, 2);
        let mut sizes = vec![16.; 7];
        sizes[4] = 1200.;
        let probes = PageProbes {
            positions: vec![
                PageProbe::default(),
                PageProbe {
                    height: 16.,
                    ..Default::default()
                },
            ],
            line_heights: BTreeMap::from([(0, sizes)]),
            ..Default::default()
        };
        assert!(!notes.resolve(probes).unwrap());
        assert_eq!(
            notes.flow.as_ref().unwrap().lines.cuts,
            BTreeMap::from([(5, vec![])])
        );
        notes.reset(true);
        assert_eq!(batch(&notes), 4);
    }

    #[test]
    fn height_batches_stop_at_column_and_sheet_boundaries() {
        let mut flow = PageFlow::default();
        flow.lines
            .cuts
            .insert(0, (1..151).map(|i| (0, i)).collect());
        flow.turns.extend([48, 132]);
        flow.breaks.insert(90);
        let mut notes = Notes {
            flow: Some(flow),
            ..Default::default()
        };
        notes.reset(true);
        let section = SectionLayout {
            columns: Some(TextColumns::Equal {
                count: 2,
                gap: 400,
                separator: true,
            }),
            ..Default::default()
        };
        notes
            .begin(&section, &PageSettings::default(), &mut String::new(), 1)
            .unwrap();
        let runs = [TextRun::plain("x".repeat(151))];
        let parts = notes.parts(&runs).unwrap().unwrap();
        let spans: Vec<_> = parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.heights > 0)
            .map(|(i, p)| i..i + p.heights + 1)
            .collect();
        assert_eq!(spans, [1..48, 48..90, 90..132, 132..150]);
        notes.reset(false);
        assert!(
            notes
                .parts(&runs)
                .unwrap()
                .unwrap()
                .iter()
                .all(|p| p.heights == 0)
        );
    }

    #[test]
    fn long_paragraphs_keep_independent_probes_at_references() {
        let runs = [
            TextRun::plain("a".repeat(301)),
            TextRun {
                note: Some(Box::new(DocumentNote::plain(NoteKind::Footnote, 1, "Memo"))),
                ..Default::default()
            },
            TextRun::plain("b".repeat(201)),
        ];
        let mut flow = PageFlow::default();
        let cuts = (1..301)
            .map(|i| (0, i))
            .chain((0..201).map(|i| (2, i)))
            .collect();
        flow.lines.cuts.insert(0, cuts);
        let mut notes = Notes {
            flow: Some(flow),
            ..Default::default()
        };
        notes.reset(true);
        notes.section = 1;
        notes.available.push(716.);
        let mut out = String::new();
        for part in notes.parts(&runs).unwrap().unwrap() {
            if !part.first() {
                notes.end_block(&mut out, false);
            }
            part.measurement(Some(&mut notes));
            notes.row(None, &mut out, Spacing::default());
        }
        // First and last, three group leaders and the reference line.
        assert_eq!(notes.count, 12);
        let flow = notes.flow.as_mut().unwrap();
        assert_eq!(
            flow.lines.batches,
            [(2, 2..257), (4, 258..300), (8, 302..501)]
        );
        assert_eq!(flow.rows[300].probe, 6);
        let mut sizes =
            BTreeMap::from([(2, vec![16.; 255]), (4, vec![16.; 42]), (8, vec![18.; 199])]);
        let measure = |rows: &mut [Row], sizes| flow.lines.measure_heights(rows, sizes);
        assert!(measure(&mut flow.rows, BTreeMap::new()).is_err());
        sizes.get_mut(&2).unwrap().pop();
        assert!(measure(&mut flow.rows, sizes.clone()).is_err());
        sizes.get_mut(&2).unwrap().push(16.);
        measure(&mut flow.rows, sizes).unwrap();
        assert_eq!(flow.rows[299].line_height, Some(16.));
        assert_eq!(flow.rows[300].line_height, None);
        assert_eq!(flow.rows[500].line_height, Some(18.));
        assert_eq!(flow.rows[501].line_height, None);
    }

    #[test]
    fn reject_breaks_outside_a_source_run_or_inside_a_character() {
        for point in [(0, 1), (0, 3), (1, 0)] {
            let mut flow = PageFlow::default();
            flow.lines.cuts.insert(0, vec![point]);
            let mut notes = Notes {
                flow: Some(flow),
                ..Default::default()
            };
            assert!(notes.parts(&[TextRun::plain("文")]).is_err());
        }
    }

    #[test]
    fn a_break_may_precede_an_inline_drawing_but_never_split_it() {
        let runs = [
            TextRun::plain("Left"),
            TextRun {
                picture: Some(Box::new(Picture {
                    image: ImageBlock {
                        id: Default::default(),
                        url: String::new(),
                        alt_text: "Badge".into(),
                        width: Some(40.),
                        height: Some(16.),
                        alignment: Alignment::Left,
                    },
                    crop: [0; 4],
                    anchor: None,
                })),
                ..TextRun::plain(OBJECT)
            },
            TextRun::plain("Right"),
        ];
        let mut flow = PageFlow::default();
        flow.lines.cuts.insert(0, vec![(1, 0), (2, 0)]);
        flow.lines.cuts.insert(1, vec![(1, 1)]);
        let mut notes = Notes {
            flow: Some(flow),
            ..Default::default()
        };
        let parts = notes.parts(&runs).unwrap().unwrap();
        let words = parts
            .iter()
            .map(|part| {
                let mut items = part.runs(&runs);
                let (_, _, text) = items.next().unwrap();
                assert!(items.next().is_none());
                text
            })
            .collect::<Vec<_>>();
        assert_eq!(words, ["Left", OBJECT, "Right"]);
        assert!(notes.parts(&runs).is_err());
    }

    #[test]
    fn lines_keep_run_boundaries_and_inline_objects_without_repeating_text() {
        let runs = [
            TextRun::plain("中文"),
            TextRun {
                note: Some(Box::new(DocumentNote::plain(NoteKind::Footnote, 1, "Memo"))),
                ..Default::default()
            },
            TextRun {
                bold: true,
                link: Some("https://example.org/".into()),
                ..TextRun::plain("甲 乙 <tag> &end")
            },
        ];
        let mut notes = Notes {
            flow: Some(PageFlow::default()),
            ..Default::default()
        };
        let prepare = |notes: &mut Notes| {
            notes.reset(true);
            notes.available.push(100.);
            notes.section = 1;
            let parts = notes.parts(&runs).unwrap();
            notes.row(None, &mut String::new(), Spacing::default());
            parts
        };
        assert!(prepare(&mut notes).is_none());
        let mut probes = vec![PageProbe::default(); 2];
        probes[1].page = 1;
        assert!(!notes.resolve(probes.clone().into()).unwrap());
        let parts = prepare(&mut notes).unwrap();
        assert!(parts[0].measure);
        assert_eq!(
            notes.resolve(probes.clone().into()).unwrap_err(),
            "Missing measured paragraph lines"
        );
        let report = PageProbes {
            positions: probes,
            line_starts: BTreeMap::from([(0, vec![(0, 3), (2, 0), (2, 4), (2, 8), (2, 14)])]),
            ..Default::default()
        };
        assert!(!notes.resolve(report).unwrap());
        let parts = prepare(&mut notes).unwrap();
        let lines = parts
            .iter()
            .map(|p| p.runs(&runs).map(|(_, _, t)| t).collect::<String>())
            .collect::<Vec<_>>();
        assert_eq!(lines, ["中文", "甲 ", "乙 ", "<tag> &end"]);
        assert_eq!(
            parts
                .iter()
                .flat_map(|p| p.runs(&runs))
                .filter(|(_, r, _)| r.note.is_some())
                .count(),
            1
        );
        assert!(
            parts[1..]
                .iter()
                .flat_map(|p| p.runs(&runs))
                .all(|(_, r, _)| r.bold && r.link.is_some())
        );
    }
}
