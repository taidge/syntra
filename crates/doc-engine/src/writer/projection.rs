//! Read-only rendering never defines the coordinates of a flat edit.
use super::*;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum RevisionView {
    #[default]
    Accepted,
    /// Include deleted text in reading order alongside inserted text.
    WithDeletions,
}

#[derive(Clone, Copy)]
pub struct TextProjection {
    pub revisions: RevisionView,
    pub line: &'static str,
    pub cell: &'static str,
    pub page: &'static str,
    pub include_objects: bool,
    /// Add visible list markers and link destinations for a standalone TXT.
    pub standalone: bool,
}
impl Default for TextProjection {
    fn default() -> Self {
        Self {
            revisions: RevisionView::Accepted,
            line: "\n",
            cell: "\t",
            page: "\u{000c}",
            include_objects: true,
            standalone: false,
        }
    }
}

type Marks<'a> = HashMap<(usize, Vec<RevisionPathStep>), Vec<&'a DocumentRevision>>;
struct Renderer<'a> {
    options: TextProjection,
    marks: Marks<'a>,
    series: &'a [Vec<ListLevel>],
    address: (usize, Vec<RevisionPathStep>),
}

pub(super) fn render(
    blocks: &[Block],
    revisions: &[DocumentRevision],
    series: &[Vec<ListLevel>],
    options: TextProjection,
) -> String {
    let mut r = Renderer {
        options,
        series,
        marks: HashMap::new(),
        address: (0, vec![]),
    };
    if options.revisions == RevisionView::WithDeletions {
        for m in revisions {
            r.marks
                .entry((m.block_index, m.path.clone()))
                .or_default()
                .push(m);
        }
    }
    r.blocks(blocks, None)
}

impl Renderer<'_> {
    fn runs(&self, runs: &[TextRun]) -> String {
        if self.options.standalone && self.marks.is_empty() {
            let mut out = String::new();
            for run in runs {
                if let Some(note) = &run.note {
                    out.push('[');
                    out.push_str(&note.text());
                    out.push(']');
                } else if let Some(picture) = &run.picture {
                    if !self.options.include_objects {
                        continue;
                    }
                    out.push_str(&picture.image.alt_text);
                } else {
                    out.push_str(&run.text);
                }
                if let Some(target) = run
                    .link
                    .as_deref()
                    .filter(|url| safe_hyperlink(url) && *url != run.text)
                {
                    out.push_str(" <");
                    out.push_str(target);
                    out.push('>');
                }
            }
            return out;
        }
        let text = runs_plain_text(runs);
        match self.marks.get(&self.address) {
            None => text,
            Some(marks) => revision_text_parts(&text, marks)
                .into_iter()
                .map(|(text, _)| text)
                .collect(),
        }
    }
    fn deleted(&self, out: &mut Vec<String>) {
        if let Some(marks) = self.marks.get(&self.address) {
            for mark in marks {
                if let Some(ParagraphRevision::Deleted(value)) = &mark.paragraph {
                    out.push(
                        value["runs"]
                            .as_array()
                            .map(|runs| extract_run_text(runs))
                            .unwrap_or_else(|| mark.text.clone()),
                    );
                }
            }
        }
    }
    fn items(&mut self, items: &[ListItem], ordered: bool, depth: usize, out: &mut Vec<String>) {
        for index in 0..=items.len() {
            self.address.1.push(RevisionPathStep::ListItem { index });
            self.deleted(out);
            if let Some(item) = items.get(index) {
                let mut line = "  ".repeat(depth);
                if self.options.standalone {
                    if let Some(layout) = item.layout.as_ref().filter(|l| l.numbering.is_some()) {
                        if let Some(label) = &layout.format.numbering_label {
                            line.push_str(label);
                            line.push_str(layout.label_separator(self.series));
                        }
                    } else if ordered {
                        line.push_str(&format!("{}. ", index + 1));
                    } else {
                        line.push_str("- ");
                    }
                }
                line.push_str(&self.runs(&item.runs));
                out.push(line);
                self.items(&item.children, ordered, depth + 1, out);
            }
            self.address.1.pop();
        }
    }
    fn blocks(
        &mut self,
        blocks: &[Block],
        step: Option<&dyn Fn(usize) -> RevisionPathStep>,
    ) -> String {
        let mut lines = vec![];
        for i in 0..=blocks.len() {
            if let Some(child) = step {
                self.address.1.push(child(i));
            } else {
                self.address.0 = i;
            }
            self.deleted(&mut lines);
            if let Some(block) = blocks.get(i) {
                match block {
                    Block::Paragraph(p) => lines.push(self.runs(&p.runs)),
                    Block::Heading(h) => lines.push(self.runs(&h.runs)),
                    Block::PageBreak => lines.push(self.options.page.into()),
                    Block::ColumnBreak { .. } => lines.push(String::new()),
                    Block::HorizontalRule if self.options.include_objects => {
                        lines.push("---".into())
                    }
                    Block::Image(img)
                        if self.options.include_objects && !img.alt_text.is_empty() =>
                    {
                        lines.push(img.alt_text.clone())
                    }
                    Block::CodeBlock(c) => lines.push(c.code.clone()),
                    Block::Blockquote(q) => lines.push(self.blocks(
                        &q.blocks,
                        Some(&|block| RevisionPathStep::Blockquote { block }),
                    )),
                    Block::List(l) => self.items(&l.items, l.ordered, 0, &mut lines),
                    Block::Table(t) => {
                        for (row, r) in t.rows.iter().enumerate() {
                            let mut cells = Vec::with_capacity(r.cells.len());
                            for (cell, c) in r.cells.iter().enumerate() {
                                cells.push(self.blocks(
                                    &c.blocks,
                                    Some(&|block| RevisionPathStep::TableCell { row, cell, block }),
                                ));
                            }
                            lines.push(cells.join(self.options.cell));
                        }
                    }
                    _ => {}
                }
            }
            if step.is_some() {
                self.address.1.pop();
            }
        }
        lines.join(self.options.line)
    }
}

/// The body is already the accepted revision view. Metadata and custom parts
/// need not be cloned to count words or extract searchable text.
pub fn writer_content_to_plain(content: &Value) -> String {
    let Some(body) = content.get("body").and_then(Value::as_array) else {
        return String::new();
    };
    if let Ok(blocks) = Vec::<Block>::deserialize(&content["body"]) {
        return render(&blocks, &[], &[], TextProjection::default());
    }
    let mut output = Vec::new();
    for value in body {
        if let Some(runs) = value.get("runs").and_then(Value::as_array) {
            output.push(extract_run_text(runs));
        } else if let Ok(block) = Block::deserialize(value) {
            let text = render(
                std::slice::from_ref(&block),
                &[],
                &[],
                TextProjection::default(),
            );
            if !text.is_empty()
                || matches!(
                    block,
                    Block::CodeBlock(_) | Block::Blockquote(_) | Block::Table(_)
                )
            {
                output.push(text);
            }
        }
    }
    output.join("\n")
}

/// Search inside logical text leaves. Never join two cells into one edit.
pub fn replace_body_text(content: &mut Value, needle: &str, replacement: &str) {
    fn visit(v: &mut Value, needle: &str, replacement: &str) {
        if let Some(runs) = v.get_mut("runs").and_then(Value::as_array_mut) {
            let old = extract_run_text(runs);
            if old.contains(needle) {
                *runs = replace_writer_runs(runs, &old.replace(needle, replacement));
            }
        }
        if v["type"] == "CodeBlock"
            && let Some(s) = v["code"].as_str()
        {
            v["code"] = s.replace(needle, replacement).into();
        }
        for key in ["body", "blocks", "rows", "cells", "items", "children"] {
            if let Some(children) = v.get_mut(key).and_then(Value::as_array_mut) {
                for child in children {
                    visit(child, needle, replacement);
                }
            }
        }
    }
    if !needle.is_empty() {
        visit(content, needle, replacement);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn table_only_projection_preserves_structure_spaces_and_revisions() {
        let mut doc = WriterDocument::new("nested".into());
        doc.add_paragraph("A ");
        let p = doc.body.pop().unwrap();
        let cell = |blocks| TableCell {
            blocks,
            col_span: 1,
            row_span: 1,
            background_color: None,
            layout: None,
        };
        let table = |cells| {
            Block::Table(Table {
                id: Uuid::new_v4(),
                rows: vec![TableRow {
                    cells,
                    ..Default::default()
                }],
                borders: Default::default(),
                sizing: Default::default(),
                column_widths: vec![],
            })
        };
        doc.body.push(table(vec![
            cell(vec![Block::Blockquote(Blockquote {
                id: Uuid::new_v4(),
                blocks: vec![table(vec![cell(vec![p])])],
            })]),
            cell(vec![Block::PageBreak]),
        ]));
        let base = json!(doc);
        assert_eq!(doc.to_plain_text(), "A \t\u{c}");
        assert_eq!(writer_content_to_plain(&base), doc.to_plain_text());
        assert_eq!(doc.extract_text_range(0, 1), doc.to_plain_text());
        assert_eq!(writer_content_with_text(&base, &doc.to_plain_text()), base);
        let appended = writer_content_with_text(&base, "additional paragraph");
        assert_eq!(appended["body"][0], base["body"][0]);
        assert_eq!(
            appended["body"][1]["runs"][0]["text"],
            "additional paragraph"
        );
        let changed = writer_content_with_text(&appended, "changed");
        assert_eq!(changed["body"][0], base["body"][0]);
        assert_eq!(changed["body"][1]["runs"][0]["text"], "changed");
        let mut next = base.clone();
        replace_body_text(&mut next, "A", "B");
        track_text_changes(&base, &mut next, Some("tester"));
        let edited = WriterDocument::deserialize(&next).unwrap();
        assert_eq!(edited.to_plain_text(), "B \t\u{c}");
        let all = edited.project_text(TextProjection {
            revisions: RevisionView::WithDeletions,
            cell: "|",
            page: "PAGE",
            ..Default::default()
        });
        assert_eq!(all, "AB |PAGE");
        assert_eq!(base["body"][0]["id"], next["body"][0]["id"]);
    }
}
