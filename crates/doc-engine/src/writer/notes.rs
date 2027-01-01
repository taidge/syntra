use super::*;
use std::collections::BTreeMap;

/// A note occupies one object character in the same run stream as an image.
/// The part-local id identifies the note, not its display number or position.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentNote {
    pub kind: NoteKind,
    pub id: u32,
    /// Language of the reference run, including inherited character styles.
    /// None follows the current document default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Paragraphs and tables in part order. Cells may contain nested tables.
    pub blocks: Vec<Block>,
    /// Formats follow this note, including paragraphs inside its table cells.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paragraph_formats: Vec<ParagraphFormat>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Footnote,
    Endnote,
}

impl ProfessionalLayout {
    pub fn numbering_language(&self) -> Option<&str> {
        self.language
            .as_deref()
            .or(self.east_asia_language.as_deref())
    }
}

impl WriterDocument {
    /// Visible references in reading order. Deleted revisions are not on the page.
    pub fn notes(&self) -> Vec<&DocumentNote> {
        let mut notes = Vec::new();
        visit_notes(&self.body, |note| notes.push(note));
        notes
    }

    pub fn numbered_notes(&self) -> Vec<(&DocumentNote, String)> {
        let mut notes = Vec::new();
        self.professional.visit_note_numbers(
            &self.body,
            &self.page_settings,
            |note, _, number, rule| {
                let language = note
                    .language
                    .as_deref()
                    .or(self.professional.numbering_language());
                notes.push((note, rule.label(note.kind, number, language)));
            },
        );
        notes
    }
}

fn visit_notes<'a>(blocks: &'a [Block], mut visit: impl FnMut(&'a DocumentNote)) {
    WriterDocument::visit_body_runs(blocks, &mut |run| {
        if let Some(note) = run.note.as_deref() {
            visit(note);
        }
    });
}

impl ProfessionalLayout {
    /// Import diagnostics and unpaginated exports must see the same counters.
    pub fn visit_note_numbers<'a>(
        &self,
        body: &'a [Block],
        initial_page: &PageSettings,
        mut visit: impl FnMut(&'a DocumentNote, usize, u32, &NoteNumbering),
    ) {
        let mut labels = NoteLabels::default();
        let default = NoteNumbering::default();
        let mut settings = &self.first_section.note_numbering;
        // Unpaginated exports only know explicit paper boundaries.
        let (mut section, mut page) = (0, 0);
        let mut paper = initial_page;
        let mut sections = self.sections.iter().peekable();
        for (index, block) in body.iter().enumerate() {
            while let Some(s) = sections.next_if(|s| s.start_block <= index) {
                settings = &s.layout.note_numbering;
                section += 1;
                if !s.continues_on(paper) {
                    page += 1;
                }
                paper = &s.page_settings;
            }
            if matches!(block, Block::PageBreak) {
                page += 1;
            }
            visit_notes(std::slice::from_ref(block), |note| {
                let rule = settings.get(&note.kind).unwrap_or(&default);
                let number = labels.advance(note.kind, section, page, rule);
                visit(note, section, number, rule);
            });
        }
    }
}

impl DocumentNote {
    pub fn plain(kind: NoteKind, id: u32, text: &str) -> Self {
        let blocks = text
            .split('\n')
            .map(|s| {
                Block::Paragraph(Paragraph {
                    id: Uuid::new_v4(),
                    runs: vec![TextRun::plain(s)],
                    alignment: Alignment::default(),
                    spacing: Spacing::default(),
                })
            })
            .collect();
        Self {
            kind,
            id,
            language: None,
            blocks,
            paragraph_formats: Vec::new(),
        }
    }

    pub fn text(&self) -> String {
        fn lines(blocks: &[Block]) -> String {
            let mut lines_out = Vec::new();
            for block in blocks {
                match block {
                    Block::Paragraph(p) => {
                        let mut text = String::new();
                        for run in &p.runs {
                            if let Some(picture) = &run.picture {
                                text.push('[');
                                text.push_str(&picture.image.alt_text);
                                text.push(']');
                            } else {
                                text.push_str(&run.text);
                            }
                        }
                        lines_out.push(text);
                    }
                    Block::Table(table) => {
                        for row in &table.rows {
                            lines_out.push(
                                row.cells
                                    .iter()
                                    .map(|c| lines(&c.blocks))
                                    .collect::<Vec<_>>()
                                    .join("\t"),
                            );
                        }
                    }
                    _ => {}
                }
            }
            lines_out.join("\n")
        }
        lines(&self.blocks)
    }

    pub fn into_run(self) -> TextRun {
        TextRun {
            text: OBJECT.into(),
            note: Some(Box::new(self)),
            superscript: true,
            ..Default::default()
        }
    }
}

pub type NoteSettings = BTreeMap<NoteKind, NoteNumbering>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteNumbering {
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    // DOCX w:numStart is unsignedShort. Subsequent labels can exceed it.
    pub start: Option<u16>,
    pub restart: Option<NoteRestart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteRestart {
    Continuous,
    EachSect,
    EachPage,
}

#[derive(Default)]
pub struct NoteLabels {
    previous: BTreeMap<NoteKind, (u32, usize, usize)>,
}

impl NoteLabels {
    pub fn next(
        &mut self,
        kind: NoteKind,
        section: usize,
        page: usize,
        settings: &NoteSettings,
        language: Option<&str>,
    ) -> String {
        let default = NoteNumbering::default();
        let rule = settings.get(&kind).unwrap_or(&default);
        let number = self.advance(kind, section, page, rule);
        rule.label(kind, number, language)
    }

    fn advance(
        &mut self,
        kind: NoteKind,
        section: usize,
        page: usize,
        rule: &NoteNumbering,
    ) -> u32 {
        let number = self
            .previous
            .get(&kind)
            .filter(|(_, last_section, last_page)| match rule.restart {
                Some(NoteRestart::EachSect) => *last_section == section,
                Some(NoteRestart::EachPage) => *last_page == page,
                _ => true,
            })
            .map_or_else(
                || u32::from(rule.start.unwrap_or(1)),
                |(n, ..)| n.saturating_add(1),
            );
        self.previous.insert(kind, (number, section, page));
        number
    }
}

impl NoteNumbering {
    fn label(&self, kind: NoteKind, number: u32, language: Option<&str>) -> String {
        format_list_number(
            number,
            self.format.as_deref().unwrap_or(match kind {
                NoteKind::Footnote => "decimal",
                NoteKind::Endnote => "lowerRoman",
            }),
            self.pattern.as_deref(),
            language,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_rules_follow_logical_sections_and_physical_sheets_independently() {
        for (restart, expected) in [
            (NoteRestart::EachPage, ["5", "6", "5", "6"]),
            (NoteRestart::EachSect, ["5", "5", "6", "5"]),
            (NoteRestart::Continuous, ["5", "6", "7", "8"]),
        ] {
            let settings = NoteSettings::from([(
                NoteKind::Footnote,
                NoteNumbering {
                    restart: Some(restart),
                    start: Some(5),
                    ..Default::default()
                },
            )]);
            let mut labels = NoteLabels::default();
            let actual = [(0, 0), (1, 0), (1, 1), (2, 1)].map(|(section, page)| {
                labels.next(NoteKind::Footnote, section, page, &settings, None)
            });
            assert_eq!(actual, expected);
        }
    }
}
