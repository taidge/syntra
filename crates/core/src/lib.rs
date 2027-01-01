//! Shared wire types and API payloads. No persistence or runtime dependencies.
pub mod diagnostic;
pub mod dto;
pub mod error;
pub mod types;

pub use error::ErrorResponse;
