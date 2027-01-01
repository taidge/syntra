//! HTML export for Writer documents.
//!
//! Converts a [`WriterDocument`] into a self-contained HTML string.  The
//! output includes inline styles derived from the document's formatting
//! properties so it can be viewed in any browser without external CSS.

use syntra_doc_engine::writer::{
    Block, Blockquote, CodeBlock, Heading, ImageBlock, List, ListItem, Paragraph, Table, TextRun,
    WriterDocument, safe_hyperlink,
};

use std::fmt::Write;
use syntra_doc_engine::writer::{Alignment, ParagraphFormat, Spacing};
type Formats<'a> = std::collections::HashMap<uuid::Uuid, &'a ParagraphFormat>;
use syntra_print::{color, css_string, escape as escape_html};

/// Convert a [`WriterDocument`] to a complete HTML string.
pub fn writer_to_html(doc: &WriterDocument) -> String {
    let mut html = String::with_capacity(4096);
    html.push_str("<!DOCTYPE html>\n<html>\n<head>\n");
    html.push_str("<meta charset=\"utf-8\">\n");
    html.push_str(&format!("<title>{}</title>\n", escape_html(&doc.title)));
    html.push_str("<style>\n");
    html.push_str(
        "body { font: 11pt/1.15 Arial,'Office CJK','Microsoft YaHei','Noto Sans CJK SC',sans-serif; max-width: 800px; margin: 0 auto; padding: 1em; }\n",
    );
    html.push_str("table { writing-mode:horizontal-tb; text-orientation:mixed; border-collapse: collapse; width: 100%; margin: 1em 0; }\n");
    html.push_str("td, th { padding: 0.4em 0.6em; }\n");
    html.push_str("pre { background: #f5f5f5; padding: 1em; overflow-x: auto; }\n");
    html.push_str(
        "blockquote { border-left: 4px solid #ccc; margin: 1em 0; padding: 0.5em 1em; }\n",
    );
    html.push_str("img { max-width: 100%; height: auto; }\n");
    html.push_str("p,h1,h2,h3,h4,h5,h6,li{white-space:pre-wrap}ol,ul{white-space:normal}");
    html.push_str(syntra_print::WRITER_CSS);
    // HTML uses the whole sheet as the containing block. PDF measures
    // each host paragraph before positioning its page-relative artwork.
    html.push_str(".writer-sheet :is(p,div[role=paragraph],h1,h2,h3,h4,h5,h6,li):has(>[data-page-anchor]){position:static!important;isolation:auto!important}");
    html.push_str(".writer-section{width:calc(var(--writer-page-width) - var(--writer-margin-left) - var(--writer-margin-right))}");
    // Leave room for linked margin artwork outside the column grid.
    html.push_str("section[data-writer-columns]:has([data-paper]){margin-block:var(--writer-margin-top) var(--writer-margin-bottom)}");
    syntra_print::writer_note_styles(doc, &mut html);
    write!(html, ":root{{{}}}", doc.page_settings.picture_variables()).unwrap();
    html.push_str("</style>\n");
    html.push_str("</head>\n<body>\n");

    let formats = doc
        .professional
        .paragraph_formats
        .iter()
        .map(|f| (f.block_id, f))
        .collect();
    let mut layout = &doc.professional.first_section;
    let mut settings = &doc.page_settings;
    let mut physical = 1;
    let sections = doc.ordered_sections();
    let plan = doc.column_plan(&sections);
    let mut sections = sections.into_iter().peekable();
    let mut starts = plan.starts.iter().peekable();
    while let Some((&start, &forced)) = starts.next() {
        if start >= doc.body.len() {
            break;
        }
        while let Some(section) = sections.next_if(|s| s.start_block <= start) {
            if section.start_block == start {
                if section.continues_on(settings)
                    && !matches!(doc.body[start - 1], Block::PageBreak)
                    && !plan.wraps.contains(&(start - 1))
                {
                    physical -= 1;
                }
                physical += usize::from(section.layout.blank_before(physical));
            }
            layout = &section.layout;
            settings = &section.page_settings;
        }
        let end = starts.peek().map_or(doc.body.len(), |(i, _)| **i);
        let page = &doc.body[start..end];
        let writing = layout.flow_style();
        let stacked = !writing.is_empty() && layout.columns.as_ref().is_some_and(|c| c.count() > 1);
        let mut paper = false;
        let mut wrap = false;
        WriterDocument::visit_body_runs(page, &mut |r| {
            if let Some(a) = r.picture.as_ref().and_then(|p| p.anchor.as_ref()) {
                paper |= a.page_relative() || a.binding_wrap();
                wrap |= a.wraps_both_sides();
            }
        });
        let flow = layout
            .columns
            .as_ref()
            .and_then(|c| {
                if stacked || (wrap && c.count() > 1) {
                    c.measured_flow().ok()
                } else {
                    c.flow(forced).ok()
                }
            })
            .unwrap_or_default();
        let columns = !flow.css.is_empty();
        let flowing = plan.flowing.contains(&start) || stacked;
        let sheet =
            syntra_doc_engine::writer::PictureAnchor::sheet_style(physical.is_multiple_of(2));
        let vertical = !columns && !writing.is_empty();
        let rotation = syntra_print::rotation_attribute(layout.text_flow);
        let sheet_wrapper = !columns && (!rotation.is_empty() || paper);
        if columns {
            write!(
                html,
                r#"<section class="writer-section"{rotation} {}{}{}style="position:relative;{sheet}{writing}{}{}">"#,
                if paper { "data-writer-columns " } else { "" },
                flow.balance_attribute(),
                if flowing {
                    "data-writer-column-flow "
                } else {
                    ""
                },
                flow.css,
                settings.picture_variables()
            )
            .unwrap();
        } else if vertical {
            write!(
                html,
                r#"<section class="writer-section" data-writer-column-flow="vertical" style="{sheet}{}"><div data-writer-track style="{writing}">"#,
                settings.picture_variables()
            )
            .unwrap();
        } else if sheet_wrapper {
            let width = if wrap {
                "display:flow-root;width:calc(var(--writer-page-width) - var(--writer-margin-left) - var(--writer-margin-right));"
            } else {
                ""
            };
            write!(
                html,
                r#"<div class="writer-sheet"{rotation} style="{sheet}{width}{}">"#,
                settings.picture_variables()
            )
            .unwrap();
        }
        physical += 1;
        if flowing {
            html.push_str("<div data-writer-track>");
        } else if flow.grid() {
            html.push_str("<div>");
        }
        let mut column = 0;
        // A hard page boundary must be outside a column grid. Ordinary
        // paper-relative pages keep their own trailing page break.
        let (content, boundary) = match page.split_last() {
            Some((_, content)) if plan.wraps.contains(&(end - 1)) => {
                (content, Some(&Block::PageBreak))
            }
            Some((last @ Block::PageBreak, content)) if columns || vertical => {
                (content, Some(last))
            }
            _ => (page, None),
        };
        for (i, block) in content.iter().enumerate() {
            if flowing {
                let boundary = matches!(block, Block::ColumnBreak { .. });
                for _ in 0..usize::from(plan.joins.contains(&(start + i))) + usize::from(boundary) {
                    html.push_str("</div><div data-writer-track>");
                }
                if !boundary {
                    render_block(block, &formats, &mut html);
                }
                continue;
            }
            if flow.forced > 0 && matches!(block, Block::ColumnBreak { .. }) {
                column += 1;
                syntra_print::column_divider(&mut html, &flow, column);
            } else {
                render_block(block, &formats, &mut html);
            }
        }
        if vertical || flowing || flow.grid() {
            html.push_str("</div>");
        }
        if columns || vertical {
            html.push_str("</section>");
        } else if sheet_wrapper {
            html.push_str("</div>");
        }
        if let Some(block) = boundary {
            render_block(block, &formats, &mut html);
        }
    }

    syntra_print::writer_notes_html(doc, &mut html);
    syntra_print::append_writer_tabs(doc, &mut html);
    html.push_str("</body>\n</html>\n");
    html
}

/// Render a single block-level element into `out`.
pub(super) fn block_to_html(block: &Block, out: &mut String) {
    render_block(block, &Formats::new(), out);
}

fn render_block(block: &Block, formats: &Formats<'_>, out: &mut String) {
    match block {
        Block::Paragraph(p) => paragraph_to_html(p, formats.get(&p.id).copied(), out),
        Block::Heading(h) => heading_to_html(h, formats.get(&h.id).copied(), out),
        Block::List(list) => list_to_html(list, out),
        Block::Table(table) => table_to_html(table, formats, out),
        Block::Image(img) => image_to_html(img, out),
        Block::CodeBlock(cb) => code_block_to_html(cb, out),
        Block::Blockquote(bq) => blockquote_to_html(bq, formats, out),
        Block::HorizontalRule => out.push_str("<hr>\n"),
        Block::ColumnBreak { .. } => out.push_str(r#"<div class="writer-column-break"></div>"#),
        Block::PageBreak => {
            out.push_str("<div style=\"page-break-after: always;\"></div>\n");
        }
    }
}

fn block_style(
    runs: &[TextRun],
    format: Option<&ParagraphFormat>,
    align: Alignment,
    spacing: Spacing,
) -> String {
    let mut css = String::new();
    if runs
        .iter()
        .any(|r| r.picture.as_ref().is_some_and(|p| p.anchor.is_some()))
    {
        css.push_str("position:relative;isolation:isolate");
    }
    if format.is_some_and(|f| {
        f.line_height_pt.is_some()
            || f.spacing.is_some()
            || f.keep_next.is_some()
            || f.direction.is_some()
            || f.alignment.is_some()
            || f.start_indent_pt.is_some()
            || f.end_indent_pt.is_some()
            || f.start_indent_chars.is_some()
            || f.end_indent_chars.is_some()
            || f.first_line_indent_pt.is_some()
            || f.first_line_indent_chars.is_some()
    }) || spacing != Spacing::default()
        || align != Alignment::Left
    {
        if !css.is_empty() {
            css.push(';');
        }
        css.push_str(&syntra_print::writer_paragraph_style(
            runs, format, align, spacing,
        ));
    }
    let mut attrs = syntra_print::tab_attributes(runs, format);
    if !css.is_empty() {
        write!(attrs, r#" style="{css}""#).unwrap();
    }
    attrs
}
fn paragraph_to_html(p: &Paragraph, format: Option<&ParagraphFormat>, out: &mut String) {
    write!(
        out,
        "<p{}>",
        block_style(&p.runs, format, p.alignment, p.spacing)
    )
    .unwrap();
    for run in &p.runs {
        inline(run, &escape_html(&run.text), out);
    }
    out.push_str("</p>\n");
}

fn heading_to_html(h: &Heading, format: Option<&ParagraphFormat>, out: &mut String) {
    let level = h.level.clamp(1, 6);
    write!(
        out,
        "<h{level}{}>",
        block_style(&h.runs, format, Alignment::Left, Spacing::default())
    )
    .unwrap();
    for run in &h.runs {
        inline(run, &escape_html(&run.text), out);
    }
    out.push_str(&format!("</h{level}>\n"));
}

fn list_to_html(list: &List, out: &mut String) {
    let tag = if list.ordered { "ol" } else { "ul" };
    out.push_str(&format!("<{tag}>\n"));
    for item in &list.items {
        list_item_to_html(item, list.ordered, out);
    }
    out.push_str(&format!("</{tag}>\n"));
}

fn list_item_to_html(item: &ListItem, ordered: bool, out: &mut String) {
    write!(
        out,
        "<li{}>",
        block_style(
            &item.runs,
            item.layout.as_ref().map(|l| &l.format),
            Alignment::Left,
            item.layout
                .as_ref()
                .map_or_else(Spacing::default, |l| l.spacing),
        )
    )
    .unwrap();
    for run in &item.runs {
        inline(run, &escape_html(&run.text), out);
    }
    if !item.children.is_empty() {
        let tag = if ordered { "ol" } else { "ul" };
        out.push_str(&format!("<{tag}>\n"));
        for child in &item.children {
            list_item_to_html(child, ordered, out);
        }
        out.push_str(&format!("</{tag}>"));
    }
    out.push_str("</li>\n");
}

fn table_to_html(table: &Table, formats: &Formats<'_>, out: &mut String) {
    let Ok(()) = syntra_print::writer_table_html(table, out, |cell, out| {
        for block in &cell.blocks {
            render_block(block, formats, out);
        }
        Ok::<_, std::convert::Infallible>(())
    });
    out.push('\n');
}

fn image_to_html(img: &ImageBlock, out: &mut String) {
    let src = img.url.as_str();
    if !(safe_hyperlink(src) && !src.to_ascii_lowercase().starts_with("mailto:")
        || ["png", "jpeg", "gif", "webp"]
            .iter()
            .any(|mime| src.starts_with(&format!("data:image/{mime};base64,"))))
    {
        writeln!(out, "<p>{}</p>", escape_html(&img.alt_text)).unwrap();
        return;
    }
    let mut style = String::new();
    if let Some(w) = img.width {
        style.push_str(&format!("width:{w}px;"));
    }
    if let Some(h) = img.height {
        style.push_str(&format!("height:{h}px;"));
    }
    let style_attr = if style.is_empty() {
        String::new()
    } else {
        format!(" style=\"{style}\"")
    };
    out.push_str(&format!(
        "<img src=\"{}\" alt=\"{}\"{style_attr}>\n",
        escape_html(&img.url),
        escape_html(&img.alt_text),
    ));
}

fn code_block_to_html(cb: &CodeBlock, out: &mut String) {
    let lang_attr = match &cb.language {
        Some(lang) => format!(" class=\"language-{}\"", escape_html(lang)),
        None => String::new(),
    };
    out.push_str(&format!(
        "<pre><code{lang_attr}>{}</code></pre>\n",
        escape_html(&cb.code)
    ));
}

fn blockquote_to_html(bq: &Blockquote, formats: &Formats<'_>, out: &mut String) {
    out.push_str("<blockquote>\n");
    for b in &bq.blocks {
        render_block(b, formats, out);
    }
    out.push_str("</blockquote>\n");
}

/// The caller escapes text for its own context (HTML or CommonMark).
pub(super) fn inline(run: &TextRun, text: &str, out: &mut String) {
    if let Some(note) = &run.note {
        syntra_print::writer_note_html(note, out);
        return;
    }
    if let Some(picture) = &run.picture {
        if syntra_print::writer_picture_html(picture, run.link.as_deref(), out).is_err() {
            out.push_str(&escape_html(&picture.image.alt_text));
        }
        return;
    }
    if text.is_empty() {
        return;
    }
    let mut style = String::new();
    for (prop, value) in [
        ("color", &run.color),
        ("background-color", &run.background_color),
    ] {
        if let Some(value) = value {
            write!(style, "{prop}:{};", color(Some(value), "inherit")).unwrap();
        }
    }
    if run.rtl {
        style.push_str("direction:rtl;unicode-bidi:isolate;");
    }
    if let Some(family) = &run.font_family {
        write!(style, "font-family:'{}';", css_string(family)).unwrap();
    }
    if let Some(size) = run.font_size {
        write!(style, "font-size:{size}pt;").unwrap();
    }
    if !style.is_empty() {
        write!(out, "<span style=\"{}\">", escape_html(&style)).unwrap();
    }
    let tags = [
        (run.bold, "strong"),
        (run.italic, "em"),
        (run.underline, "u"),
        (run.strikethrough, "s"),
        (run.superscript, "sup"),
        (run.subscript, "sub"),
        (run.font_family.as_deref() == Some("monospace"), "code"),
    ];
    for (enabled, tag) in tags {
        if enabled {
            write!(out, "<{tag}>").unwrap();
        }
    }
    let link = run.link.as_deref().filter(|url| safe_hyperlink(url));
    if let Some(href) = link {
        write!(out, "<a href=\"{}\">", escape_html(href)).unwrap();
    }
    out.push_str(text);
    if link.is_some() {
        out.push_str("</a>");
    }
    for (enabled, tag) in tags.into_iter().rev() {
        if enabled {
            write!(out, "</{tag}>").unwrap();
        }
    }
    if !style.is_empty() {
        out.push_str("</span>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_doc_engine::writer::WriterDocument;

    #[test]
    fn empty_document_produces_valid_html() {
        let doc = WriterDocument::new("Test".to_string());
        let html = writer_to_html(&doc);
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("<title>Test</title>"));
        assert!(html.contains("</html>"));
    }

    #[test]
    fn paragraph_and_heading() {
        let mut doc = WriterDocument::new("Demo".to_string());
        doc.add_heading("Hello", 1);
        doc.add_paragraph("World");
        let html = writer_to_html(&doc);
        assert!(html.contains("<h1>Hello</h1>"));
        assert!(html.contains("<p>World</p>"));
    }

    #[test]
    fn escape_html_special_chars() {
        assert_eq!(escape_html("<script>"), "&lt;script&gt;");
        assert_eq!(escape_html("a & b"), "a &amp; b");
    }
}
