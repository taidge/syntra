use serde::{Deserialize, Serialize};

/// JSON-serializable error payload returned in API responses.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ErrorResponse {
    /// HTTP status code (e.g., 400, 404, 500)
    pub code: u16,
    /// Short description of the error
    pub message: String,
    /// Optional additional context or field-level details
    pub details: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<crate::diagnostic::Diagnostic>,
}
