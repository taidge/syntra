use crate::database::diagnostics::{DatabaseCause, DatabaseFailure};
use syntra_core::ErrorResponse;
use thiserror::Error;

/// Application-wide error type used across all services.
///
/// Each variant maps to a specific HTTP status code and provides
/// a human-readable error message for API consumers.
#[derive(Error, Debug)]
pub enum AppError {
    /// 401 - Authentication failure (invalid credentials, expired token, etc.)
    #[error("Authentication error: {0}")]
    Auth(String),

    /// 404 - Requested resource does not exist
    #[error("Not found: {0}")]
    NotFound(String),

    /// 403 - User lacks permission for the requested action
    #[error("Permission denied: {0}")]
    Forbidden(String),

    /// 400 - Request payload failed validation
    #[error("Validation error: {0}")]
    Validation(String),

    #[error("{0}")]
    Format(#[from] syntra_core::diagnostic::Diagnostic),

    /// 408 - The request body stopped making progress or exceeded its deadline.
    #[error("Request timeout: {0}")]
    Timeout(String),

    /// 409 - Conflicting state (e.g., duplicate username, concurrent edit)
    #[error("Conflict: {0}")]
    Conflict(String),

    /// 500/503 - Database failure (503 only for known temporary contention)
    #[error("Database error: {0}")]
    Database(#[source] DatabaseFailure),

    /// 500 - File storage read/write failure
    #[error("Storage error: {0}")]
    Storage(String),

    /// 500 - Catch-all for unexpected internal errors
    #[error("Internal error: {0}")]
    Internal(String),

    /// 429 - Too many requests (rate limit exceeded)
    #[error("Rate limit exceeded: {0}")]
    RateLimit(String),

    /// 413 - Storage quota exceeded
    #[error("Quota exceeded: {0}")]
    QuotaExceeded(String),
}

impl AppError {
    pub fn database(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Database(DatabaseFailure::owned(error.into()))
    }
    pub(crate) fn observed(error: &(dyn std::error::Error + 'static)) -> Self {
        Self::Database(DatabaseFailure::observed(error))
    }
    pub fn with_database_context(mut self, context: &str) -> Self {
        if let Self::Database(failure) = &mut self {
            failure.message = format!("{context}: {}", failure.message);
        }
        self
    }

    pub fn is_transient_database(&self) -> bool {
        matches!(self, Self::Database(failure) if failure.cause != DatabaseCause::Unexpected)
    }

    /// Returns the HTTP status code that corresponds to this error variant.
    pub fn status_code(&self) -> u16 {
        match self {
            AppError::Auth(_) => 401,
            AppError::NotFound(_) => 404,
            AppError::Forbidden(_) => 403,
            AppError::Validation(_) | AppError::Format(_) => 400,
            AppError::Timeout(_) => 408,
            AppError::Conflict(_) => 409,
            AppError::RateLimit(_) => 429,
            AppError::QuotaExceeded(_) => 413,
            AppError::Database(_) if self.is_transient_database() => 503,
            AppError::Database(_) | AppError::Storage(_) | AppError::Internal(_) => 500,
        }
    }

    /// Converts this error into a structured [`ErrorResponse`] suitable for
    /// serialization in an API reply.
    pub fn to_response(&self) -> ErrorResponse {
        ErrorResponse {
            code: self.status_code(),
            message: self.to_string(),
            details: None,
            diagnostics: match self {
                Self::Format(diagnostic) => vec![diagnostic.clone()],
                _ => Vec::new(),
            },
        }
    }
}

impl From<diesel::result::Error> for AppError {
    fn from(e: diesel::result::Error) -> Self {
        Self::database(e)
    }
}
