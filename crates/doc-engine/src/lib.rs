//! # syntra-doc-engine
//!
//! Document processing models and operations for the syntra suite.
//!
//! This crate provides the core data structures for the four document types
//! supported by syntra:
//!
//! - **Writer** — rich text documents (similar to Word / Google Docs)
//! - **Calc** — spreadsheets (similar to Excel / Google Sheets)
//! - **Slides** — presentations (similar to PowerPoint / Google Slides)
//! - **Whiteboard** — freeform drawing canvases

pub mod calc;
pub mod chart_render;
pub use syntra_core::diagnostic;
pub mod slides;
mod snapshot;
pub mod whiteboard;
pub mod writer;

// Re-export the top-level document types for convenience.
pub use calc::{CellRef, CellValue, Selection, Sheet, Workbook};
pub use slides::{Presentation, Slide, SlideElement, SlideLayout};
pub use snapshot::validate_snapshot;
pub use whiteboard::{DrawElement, Layer, Whiteboard};
pub use writer::{Block, TextRun, WriterDocument};

/// Descriptive Office properties. Calculated statistics and producer data
/// belong to the saved package, not the editable document.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ExtendedProperties {
    pub template: Option<String>,
    pub manager: Option<String>,
    pub company: Option<String>,
    pub presentation_format: Option<String>,
    pub hyperlink_base: Option<String>,
}

/// Maximum persisted document JSON content, shared by uploads and editor saves.
pub const MAX_DOCUMENT_CONTENT_BYTES: usize = 20 * 1024 * 1024;

// Internally tagged elements buffer nested maps, bypassing serde_json's
// integer key adapter. Accept only canonical indices so aliases cannot collide.
fn index_map<'de, D, K, V, M>(deserializer: D) -> Result<M, D::Error>
where
    D: serde::Deserializer<'de>,
    K: std::str::FromStr + std::fmt::Display,
    K::Err: std::fmt::Display,
    V: serde::Deserialize<'de>,
    M: FromIterator<(K, V)>,
{
    use serde::{Deserialize, de::Error};
    std::collections::HashMap::<String, V>::deserialize(deserializer)?
        .into_iter()
        .map(|(key, value)| {
            let index = key.parse::<K>().map_err(D::Error::custom)?;
            if key != index.to_string() {
                return Err(D::Error::custom("invalid numeric index"));
            }
            Ok((index, value))
        })
        .collect()
}
