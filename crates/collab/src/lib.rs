//! Operational transforms and per-document streams of presence and committed snapshots.
//! The server owns document history and durable operation acceptance.

pub mod manager;
pub mod operation;
pub mod session;

pub use manager::CollabManager;
pub use operation::{OpId, OpType, Operation};
pub use session::{CollabMessage, CursorPosition, SelectionRange, Subscription, UserCursor};

mod edit;
pub use edit::{EditError, PendingEdit, apply, validate_operation_budget};
