//! Locations are relative to an Office package or a native document snapshot.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    InvalidPackage,
    MissingPart,
    InvalidXml,
    InvalidRelationship,
    InvalidModel,
    ResourceLimit,
    Unsupported,
    MissingSheet,
    AmbiguousSheet,
    Encoding,
    Rendering,
    Worker,
    FirstWorksheet,
    Approximation,
    Omission,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub category: Category,
    pub part: String,
    pub location: String,
    pub message: String,
}

impl Diagnostic {
    pub fn new(
        category: Category,
        part: &str,
        location: impl AsRef<str>,
        message: impl AsRef<str>,
    ) -> Self {
        // Keep error reports bounded even for names supplied by a package.
        Self {
            category,
            part: part.chars().take(256).collect(),
            location: location.as_ref().chars().take(128).collect(),
            message: message.as_ref().chars().take(512).collect(),
        }
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}] {}", self.part, self.location, self.message)
    }
}

impl std::error::Error for Diagnostic {}
