//! CommonMark with inline HTML for styles and recursive table cells.
use crate::html;
use std::fmt::Write;
use syntra_doc_engine::writer::{Block, ListItem, TextRun, WriterDocument, safe_hyperlink};

pub(super) fn writer_to_markdown(doc: &WriterDocument) -> String {
    let mut out = String::new();
    if !doc.title.is_empty() {
        writeln!(out, "# {}\n", literal(&doc.title)).unwrap();
    }
    blocks(&doc.body, &mut out);
    if out.ends_with("\n\n") {
        out.pop();
    }
    out
}

fn blocks(body: &[Block], out: &mut String) {
    for block in body {
        match block {
            Block::Paragraph(p) => runs(&p.runs, out),
            Block::Heading(h) => {
                out.push_str(&"#".repeat(h.level.clamp(1, 6) as usize));
                out.push(' ');
                runs(&h.runs, out);
            }
            Block::List(list) => items(&list.items, list.ordered, 0, out),
            Block::Blockquote(quote) => {
                let mut inner = String::new();
                blocks(&quote.blocks, &mut inner);
                for line in inner.trim_end_matches('\n').lines() {
                    writeln!(out, "> {line}").unwrap();
                }
            }
            Block::HorizontalRule => out.push_str("---\n"),
            Block::CodeBlock(code) => {
                let ticks = code
                    .code
                    .split(|c| c != '`')
                    .map(str::len)
                    .max()
                    .unwrap_or(0);
                let fence = "`".repeat(3.max(ticks + 1));
                let language = code
                    .language
                    .as_deref()
                    .filter(|lang| {
                        lang.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_+.-#".contains(&b))
                    })
                    .unwrap_or_default();
                writeln!(out, "{fence}{language}").unwrap();
                out.push_str(&code.code);
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                writeln!(out, "{fence}").unwrap();
            }
            // A pipe table cannot represent merged cells or nested blocks.
            // A blank line would end a CommonMark raw HTML block.
            Block::Table(_) | Block::Image(_) | Block::PageBreak | Block::ColumnBreak { .. } => {
                let mut html = String::new();
                html::block_to_html(block, &mut html);
                writeln!(
                    out,
                    "{}",
                    html.trim_end()
                        .replace('\r', "&#13;")
                        .replace('\n', "&#10;")
                )
                .unwrap();
            }
        }
        out.push('\n');
    }
}

fn items(list: &[ListItem], ordered: bool, indent: usize, out: &mut String) {
    for (i, item) in list.iter().enumerate() {
        let marker = if ordered {
            format!("{}. ", i + 1)
        } else {
            "- ".into()
        };
        write!(out, "{:indent$}{marker}", "").unwrap();
        runs(&item.runs, out);
        items(&item.children, ordered, indent + marker.len(), out);
    }
}

fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        match c {
            '\n' => out.push_str("<br>"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            ' ' if i == 0 || i + 1 == text.len() => out.push_str("&#32;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '.' if i > 0 && i <= 9 && text[..i].bytes().all(|b| b.is_ascii_digit()) => {
                out.push_str("\\.")
            }
            '\\' | '`' | '*' | '_' | '{' | '}' | '[' | ']' | '(' | ')' | '#' | '+' | '-' | '!'
            | '|' | '~' | '=' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

fn runs(runs: &[TextRun], out: &mut String) {
    for run in runs.iter().filter(|r| !r.text.is_empty()) {
        if let Some(note) = &run.note {
            out.push_str(&literal(&format!("[{}]", note.text())));
            continue;
        }
        let text = literal(&run.text);
        // Delimiter runs can merge across styles or fail at whitespace.
        if run.picture.is_some()
            || run.underline
            || run.strikethrough
            || run.subscript
            || run.superscript
            || run.font_family.is_some()
            || run.color.is_some()
            || run.background_color.is_some()
            || run.font_size.is_some()
            || ((run.bold || run.italic)
                && (runs.len() > 1
                    || run.text.starts_with(char::is_whitespace)
                    || run.text.ends_with(char::is_whitespace)))
        {
            html::inline(run, &text, out);
            continue;
        }
        let link = run.link.as_deref().filter(|url| safe_hyperlink(url));
        if link.is_some() {
            out.push('[');
        }
        let marker = match (run.bold, run.italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            _ => "",
        };
        write!(out, "{marker}{text}{marker}").unwrap();
        if let Some(url) = link {
            write!(
                out,
                "](<{}>)",
                syntra_print::escape(url).replace('\\', "\\\\")
            )
            .unwrap();
        }
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_doc_engine::writer::WriterDocument;

    #[test]
    fn empty_document() {
        let doc = WriterDocument::new(String::new());
        let md = writer_to_markdown(&doc);
        assert!(md.is_empty() || md.trim().is_empty());
    }

    #[test]
    fn heading_and_paragraph() {
        let mut doc = WriterDocument::new(String::new());
        doc.add_heading("Title", 2);
        doc.add_paragraph("Hello world.");
        let md = writer_to_markdown(&doc);
        assert!(md.contains("## Title"));
        assert!(md.contains("Hello world."));
    }

    #[test]
    fn bold_italic_rendering() {
        let run = TextRun {
            text: "both".to_string(),
            bold: true,
            italic: true,
            ..TextRun::default()
        };
        let mut out = String::new();
        runs(&[run], &mut out);
        assert_eq!(out, "***both***\n");
    }
}
