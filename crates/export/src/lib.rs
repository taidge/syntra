//! # syntra-export
//!
//! Document export and import engine for syntra.
//!
//! Provides converters from the internal doc-engine models to common formats
//! such as HTML, Markdown, CSV, and plain text.

pub mod csv;
pub mod docx;
mod drawing_theme;
pub mod format;
mod html;
mod markdown;
mod ooxml;
mod ooxml_import;
mod ooxml_units;
mod package;
pub mod pdf;
pub mod pdf_import;
pub mod pptx;
pub mod xlsx;

pub use format::ExportFormat;
use syntra_doc_engine::writer::{
    ReviewDecision, TextProjection, WriterDocument, reviewed_document,
};

/// Flatten tracked changes before any lossy text rendering. DOCX and JSON
/// keep the original markup and never pass through this path.
pub fn writer_to_text(
    doc: WriterDocument,
    format: ExportFormat,
    view: ReviewDecision,
) -> Result<String, String> {
    if format == ExportFormat::Html {
        return writer_to_html(doc, view, |_| {
            Err("Writer page fields require a layout renderer".into())
        });
    }
    let doc = reviewed_document(doc, view)?.bind_body_fields()?;
    match format {
        ExportFormat::Markdown => Ok(markdown::writer_to_markdown(&doc)),
        ExportFormat::PlainText => Ok(doc.project_text(TextProjection {
            standalone: true,
            ..Default::default()
        })),
        _ => Err("Expected a Writer text format".into()),
    }
}

/// The renderer is only called for document fields requiring physical pages.
pub fn writer_to_html(
    doc: WriterDocument,
    view: ReviewDecision,
    print: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    let doc = syntra_print::bind_page_fields(
        reviewed_document(doc, view)?,
        pdf_import::writer_anchor_origins,
        print,
    )?;
    Ok(html::writer_to_html(&doc))
}
