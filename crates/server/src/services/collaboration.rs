//! Durable collaboration: the database document is the authoritative snapshot.
//! An operation and its idempotency record commit together before any ACK.
use crate::state::AppState;
use diesel::prelude::*;
use horme::{OptionalExtension, RunQueryDsl};
use serde_json::Value;
use syntra_collab::{EditError, OpType, Operation, PendingEdit, apply, validate_operation_budget};
fn edit_error(value: EditError) -> AppError {
    match value {
        EditError::Validation(msg) => AppError::Validation(msg),
        EditError::Conflict(msg) => AppError::Conflict(msg),
    }
}
use crate::error::AppError;
use syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES;
use uuid::Uuid;

pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
pub(super) const MAX_HISTORY_OPERATIONS: u64 = super::operation_history::MAX_HISTORY_ROWS as u64;
const MAX_HISTORY_BYTES: i64 = super::operation_history::MAX_HISTORY_BYTES;
pub struct Snapshot {
    pub content: Value,
    pub version: i32,
    pub kind: String,
}

pub async fn snapshot(db: &crate::state::DbPool, id: Uuid) -> Result<Snapshot, AppError> {
    snapshot_after(db, id, None)
        .await?
        .ok_or_else(|| AppError::NotFound("Document not found".into()))
}

/// Filter by revision in SQLite so idle clients never transfer or parse the body.
pub async fn snapshot_after(
    db: &crate::state::DbPool,
    id: Uuid,
    observed: Option<u64>,
) -> Result<Option<Snapshot>, AppError> {
    use crate::database::schema::documents::dsl as d;
    let mut db = db.clone();
    let mut query = d::documents
        .find(id.to_string())
        .select((d::content, d::version, d::doc_type))
        .into_boxed();
    if let Some(version) = observed {
        query = query.filter(d::version.gt(i32::try_from(version).unwrap_or(i32::MAX)));
    }
    let Some((content, version, kind)) = query
        .first::<(Option<String>, i32, String)>(&mut db)
        .await
        .optional()?
    else {
        return Ok(None);
    };
    let content = super::persistence::stored_snapshot(content.as_deref())?;
    Ok(Some(Snapshot {
        content,
        version,
        kind,
    }))
}

pub async fn commit_operation(
    state: &AppState,
    id: Uuid,
    op: Operation,
) -> Result<Snapshot, AppError> {
    commit_operation_inner(state, id, op, None).await
}

pub async fn commit_operation_with_credential(
    state: &AppState,
    id: Uuid,
    op: Operation,
    credential: &crate::middleware::auth::AuthenticatedCredential,
) -> Result<Snapshot, AppError> {
    commit_operation_inner(state, id, op, Some(credential)).await
}

async fn commit_operation_inner(
    state: &AppState,
    id: Uuid,
    op: Operation,
    credential: Option<&crate::middleware::auth::AuthenticatedCredential>,
) -> Result<Snapshot, AppError> {
    let gate = state.collab.document_gate(id).await;
    let _guard = gate.lock().await;
    let mut db = state.db.clone();
    let mut current = snapshot(&db, id).await?;
    validate_operation_budget(&op.op_type).map_err(edit_error)?;
    let original_request = op.clone();
    // Preserve the identity of the original request, before canonicalizing or
    // transforming it. A legitimate retry after OT must match that request,
    // while a reused id with a new payload must never receive a false ACK.
    let request_hash = super::persistence::operation_request_hash(&op)?;
    if super::persistence::operation_receipt(
        &state.db,
        &id.to_string(),
        &op.user_id.to_string(),
        &op,
        &request_hash,
    )
    .await?
    .is_some()
    {
        return snapshot(&state.db, id).await;
    }
    let version = u64::try_from(current.version)
        .map_err(|_| AppError::Internal("Invalid document version".into()))?;
    if op.base_version > version {
        return Err(AppError::Conflict("Future document version".into()));
    }
    if version - op.base_version > MAX_HISTORY_OPERATIONS {
        return Err(AppError::Conflict(
            "History compacted or replaced; synchronize before retrying".into(),
        ));
    }
    let base = if matches!(op.op_type, OpType::Delete { .. }) && op.base_version < version {
        Some(historical_content(&state.db, id, op.base_version).await?)
    } else {
        None
    };
    let mut pending =
        PendingEdit::new(op, &current.kind, base.as_ref().unwrap_or(&current.content))
            .map_err(edit_error)?;
    let op = &original_request;
    if op.base_version < version {
        #[derive(diesel::QueryableByName)]
        struct HistoricalOperation {
            #[diesel(sql_type = diesel::sql_types::Integer)]
            version: i32,
            #[diesel(sql_type = diesel::sql_types::Text)]
            op_data: String,
        }
        // Bound bytes in SQL before bringing legacy/untrusted log payloads into
        // Rust memory. A row count alone could still buffer gigabytes.
        let history = diesel::sql_query("SELECT version, op_data FROM (SELECT version, op_data, SUM(LENGTH(CAST(op_data AS BLOB))) OVER (ORDER BY version ASC ROWS UNBOUNDED PRECEDING) AS bytes FROM operation_log WHERE document_id = ? AND version > ? AND version <= ? ORDER BY version ASC LIMIT 2049) WHERE bytes <= ? ORDER BY version ASC")
            .bind::<diesel::sql_types::Text,_>(id.to_string())
            .bind::<diesel::sql_types::Integer,_>(i32::try_from(op.base_version).map_err(|_| AppError::Conflict("Version out of range".into()))?)
            .bind::<diesel::sql_types::Integer,_>(current.version)
            .bind::<diesel::sql_types::BigInt,_>(MAX_HISTORY_BYTES)
            .load::<HistoricalOperation>(&mut db).await?;
        if history.len() as u64 != version - op.base_version {
            return Err(AppError::Conflict(
                "History compacted or replaced; synchronize before retrying".into(),
            ));
        }
        for (index, stored) in history.iter().enumerate() {
            if stored.version as u64 != op.base_version + index as u64 + 1 {
                return Err(AppError::Conflict(
                    "History discontinuity; synchronize before retrying".into(),
                ));
            }
            let mut previous: Operation = serde_json::from_str(&stored.op_data)
                .map_err(|_| AppError::Internal("Invalid operation log".into()))?;
            for effect in stored_effects(&stored.op_data, &previous)? {
                previous.op_type = effect;
                pending = pending.after(&mut previous).map_err(edit_error)?;
            }
        }
    }
    let (op, effects) = pending.finish(version).map_err(edit_error)?;
    for effect in &effects {
        apply(&mut current.content, &current.kind, effect).map_err(edit_error)?;
    }
    let content = super::persistence::serialize_document(&current.content)?;
    let committed_version =
        super::persistence::commit_document_operation_with_effects_and_credential(
            &state.db,
            &state.storage,
            &id.to_string(),
            &op.user_id.to_string(),
            current.version,
            content,
            &op,
            &request_hash,
            &effects,
            &original_request,
            credential,
        )
        .await?;
    // Another process may have committed the identical request (or a newer REST
    // edit) while we awaited storage. Always pair content with the version read
    // from the same durable row instead of publishing our speculative value.
    current = snapshot(&state.db, id).await?;
    if current.version < committed_version {
        return Err(AppError::Internal(
            "Committed document version is unavailable".into(),
        ));
    }
    state
        .collab
        .publish_snapshot(id, current.content.clone(), current.version as u64)
        .await;
    Ok(current)
}

async fn historical_content(
    db: &crate::state::DbPool,
    id: Uuid,
    version: u64,
) -> Result<Value, AppError> {
    #[derive(diesel::QueryableByName)]
    struct HistoricalContent {
        #[diesel(sql_type = diesel::sql_types::Text)]
        content: String,
    }
    let mut db = db.clone();
    let stored = diesel::sql_query("SELECT content FROM versions WHERE document_id = ? AND version_number = ? AND content IS NOT NULL AND LENGTH(CAST(content AS BLOB)) <= ? ORDER BY created_at DESC LIMIT 1")
        .bind::<diesel::sql_types::Text,_>(id.to_string())
        .bind::<diesel::sql_types::Integer,_>(i32::try_from(version).map_err(|_| AppError::Conflict("Version out of range".into()))?)
        .bind::<diesel::sql_types::BigInt,_>(MAX_DOCUMENT_CONTENT_BYTES as i64)
        .get_result::<HistoricalContent>(&mut db).await.optional()?
        .ok_or_else(|| AppError::Conflict("Base snapshot compacted; synchronize before retrying".into()))?;
    serde_json::from_str(&stored.content)
        .map_err(|_| AppError::Internal("Invalid historical document snapshot".into()))
}

fn stored_effects(data: &str, previous: &Operation) -> Result<Vec<OpType>, AppError> {
    let stored: Value = serde_json::from_str(data)
        .map_err(|_| AppError::Internal("Invalid operation log".into()))?;
    match stored.get("transformed_ops") {
        Some(effects)
            if stored.get("transform_format").and_then(Value::as_u64) == Some(1)
                && effects
                    .as_array()
                    .is_some_and(|effects| !effects.is_empty() && effects.len() <= 2049) =>
        {
            serde_json::from_value(effects.clone())
                .map_err(|_| AppError::Internal("Invalid transformed operation log".into()))
        }
        Some(_) => Err(AppError::Internal(
            "Invalid transformed operation log".into(),
        )),
        None => Ok(vec![previous.op_type.clone()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_edits_can_target_snapshots_larger_than_a_websocket_frame() {
        let mut doc = syntra_doc_engine::WriterDocument::new("Draft".into());
        doc.add_paragraph(&"x".repeat(MAX_MESSAGE_BYTES));
        let mut content = serde_json::to_value(doc).unwrap();
        let edit = OpType::Insert {
            path: vec!["title".into()],
            index: 5,
            content: "!".into(),
        };
        validate_operation_budget(&edit).unwrap();
        apply(&mut content, "writer", &edit).unwrap();
        super::super::persistence::validate_snapshot(
            syntra_core::types::DocumentType::Writer,
            &content.to_string(),
        )
        .unwrap();
        let encoded = crate::services::persistence::serialize_document(&content).unwrap();
        assert!(encoded.len() > MAX_MESSAGE_BYTES);
        assert_eq!(content["title"], "Draft!");
        let oversized = Value::String("x".repeat(MAX_DOCUMENT_CONTENT_BYTES - 1));
        assert!(matches!(
            crate::services::persistence::serialize_document(&oversized),
            Err(AppError::QuotaExceeded(_))
        ));
    }

    #[tokio::test]
    async fn missing_or_invalid_stored_snapshot_never_becomes_empty_content() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::state::DbPool::test_pool(&dir.path().join("db.sqlite"), 1);
        db.run_startup_migrations(|conn| {
            diesel::RunQueryDsl::execute(
                diesel::sql_query("CREATE TABLE documents(id TEXT PRIMARY KEY,content TEXT,version INTEGER,doc_type TEXT)"),
                conn,
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let mut provider = db.clone();
        assert!(snapshot(&db, Uuid::new_v4()).await.is_err());
        let id = Uuid::new_v4();
        diesel::sql_query("INSERT INTO documents VALUES (?, 'invalid',1,'writer')")
            .bind::<diesel::sql_types::Text, _>(id.to_string())
            .execute(&mut provider)
            .await
            .unwrap();
        assert!(snapshot(&db, id).await.is_err());
        // An unchanged revision must skip deserialization, even for a bad legacy body.
        for _ in 0..50 {
            assert!(snapshot_after(&db, id, Some(1)).await.unwrap().is_none());
        }
        diesel::sql_query("UPDATE documents SET content = ?, version = 2 WHERE id = ?")
            .bind::<diesel::sql_types::Text, _>(r#"{"text":"saved by another process"}"#)
            .bind::<diesel::sql_types::Text, _>(id.to_string())
            .execute(&mut provider)
            .await
            .unwrap();
        let changed = snapshot_after(&db, id, Some(1)).await.unwrap().unwrap();
        assert_eq!(changed.version, 2);
        assert_eq!(changed.content["text"], "saved by another process");
        assert!(snapshot_after(&db, id, Some(2)).await.unwrap().is_none());
    }
}
