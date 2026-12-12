//! # syntra-core
//!
//! Shared types, models, data-transfer objects, configuration structures,
//! and error types used across all crates in the syntra workspace.

#[cfg(feature = "async-db")]
pub mod config;
pub mod dto;
pub mod error;
#[cfg(feature = "async-db")]
pub mod models;
#[cfg(feature = "async-db")]
pub mod schema;
pub mod types;

// Re-export the most commonly used items at the crate root for convenience.
#[cfg(feature = "async-db")]
pub use config::AppConfig;
pub use error::{AppError, ErrorResponse};
