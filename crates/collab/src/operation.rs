//! Operational Transformation primitives.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// OpId
// ---------------------------------------------------------------------------

/// Unique identifier for each operation, enabling causal ordering.
///
/// The `(counter, client_id)` pair forms a Lamport-style timestamp: every
/// client maintains a monotonically increasing counter and tags each
/// operation with its own UUID.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct OpId {
    pub counter: u64,
    pub client_id: Uuid,
}

impl OpId {
    pub fn new(counter: u64, client_id: Uuid) -> Self {
        Self { counter, client_id }
    }
}

impl PartialOrd for OpId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OpId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.counter
            .cmp(&other.counter)
            .then_with(|| self.client_id.cmp(&other.client_id))
    }
}

// ---------------------------------------------------------------------------
// Operation
// ---------------------------------------------------------------------------

/// A collaborative operation that can be applied to a document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operation {
    pub id: OpId,
    pub timestamp: DateTime<Utc>,
    pub user_id: Uuid,
    /// The server document version this operation was generated against. The
    /// server transforms the op against everything applied *after* this
    /// version. Defaults to 0 for older clients that do not report it, which
    /// conservatively transforms against the full history.
    #[serde(default)]
    pub base_version: u64,
    pub op_type: OpType,
}

impl Operation {
    /// Create a new operation stamped with the current UTC time, based on the
    /// latest version the author had seen (`base_version`).
    pub fn new(user_id: Uuid, client_id: Uuid, counter: u64, op_type: OpType) -> Self {
        Self {
            id: OpId::new(counter, client_id),
            timestamp: Utc::now(),
            user_id,
            base_version: 0,
            op_type,
        }
    }

    /// Builder-style setter for the base version this op was generated against.
    pub fn with_base_version(mut self, base_version: u64) -> Self {
        self.base_version = base_version;
        self
    }
}

/// The payload of a collaborative operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum OpType {
    /// Insert text at `index` within the node addressed by `path`.
    Insert {
        path: Vec<String>,
        index: usize,
        content: String,
    },
    /// Delete `length` characters starting at `index`.
    Delete {
        path: Vec<String>,
        index: usize,
        length: usize,
        #[serde(default)]
        removed_content: Option<String>,
    },
    /// Replace the whole value at `path`.
    Replace {
        path: Vec<String>,
        old_value: serde_json::Value,
        new_value: serde_json::Value,
    },
    /// Set (or overwrite) a property on the node at `path`.
    SetProperty {
        path: Vec<String>,
        key: String,
        value: serde_json::Value,
        #[serde(default)]
        old_value: Option<serde_json::Value>,
    },
    /// Remove a property from the node at `path`.
    DeleteProperty { path: Vec<String>, key: String },
    /// Insert an element into an array node at `index`.
    InsertElement {
        path: Vec<String>,
        index: usize,
        element: serde_json::Value,
    },
    /// Remove the element at `index` from an array node.
    RemoveElement {
        path: Vec<String>,
        index: usize,
        #[serde(default)]
        removed_element: Option<serde_json::Value>,
    },
    /// Move an element within an array from `from_index` to `to_index`.
    MoveElement {
        path: Vec<String>,
        from_index: usize,
        to_index: usize,
    },
}
