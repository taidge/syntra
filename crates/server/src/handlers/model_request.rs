use super::request_body::{RetainedBody, close_if_incomplete, exceeds_limit};
use crate::state::AppState;
use salvo::prelude::{Request, Response};
use serde::Deserialize;
use std::sync::{Arc, LazyLock};
use syntra_core::error::AppError;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(super) fn serialize(content: &serde_json::Value) -> Result<String, AppError> {
    let content =
        serde_json::to_string(content).map_err(|error| AppError::Validation(error.to_string()))?;
    if content.len() > syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES {
        return Err(AppError::QuotaExceeded(
            "Document content exceeds 20 MiB".into(),
        ));
    }
    Ok(content)
}

pub(super) const ENVELOPE_BYTES: usize = 64 * 1024;

pub(super) fn parse<'a, T: Deserialize<'a>>(payload: &'a [u8]) -> Result<T, AppError> {
    serde_json::from_slice(payload).map_err(|error| {
        AppError::Validation(format!(
            "Invalid document JSON at line {}, column {} ({:?})",
            error.line(),
            error.column(),
            error.classify()
        ))
    })
}

/// Admit one document or template write. The caller retains the permit through persistence.
pub(super) async fn read<R: Send + 'static>(
    req: &mut Request,
    res: &mut Response,
    state: &AppState,
    prepare: impl FnOnce(&[u8]) -> Result<R, AppError> + Send + 'static,
) -> Result<(R, Arc<OwnedSemaphorePermit>), AppError> {
    static CAPACITY: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));
    let capacity = Arc::new(CAPACITY.clone().try_acquire_owned().map_err(|_| {
        crate::middleware::request_observability::record_failure(
            "document_save_capacity",
            "capacity_exhausted",
        );
        AppError::RateLimit("Document save capacity is busy; retry later".into())
    })?);
    const REQUEST_BYTES: usize = syntra_doc_engine::MAX_DOCUMENT_CONTENT_BYTES + ENVELOPE_BYTES;
    const REJECTION_BYTES: usize = REQUEST_BYTES + 1024 * 1024;
    let retained = RetainedBody::install_with_timeouts(
        req,
        std::time::Duration::from_secs(state.config.storage.upload_idle_timeout_seconds),
        std::time::Duration::from_secs(state.config.storage.upload_total_timeout_seconds),
    );
    if req
        .headers()
        .get("content-length")
        .and_then(|length| length.to_str().ok())
        .and_then(|length| length.parse::<u64>().ok())
        .is_some_and(|length| length > REQUEST_BYTES as u64)
    {
        let drained = retained
            .drain(REJECTION_BYTES, std::time::Duration::from_secs(2))
            .await;
        close_if_incomplete(req, res, drained);
        return Err(AppError::QuotaExceeded(
            "Document request exceeds the 20 MiB model plus envelope budget".into(),
        ));
    }
    if !req
        .content_type()
        .is_some_and(|content_type| content_type.subtype().as_str() == "json")
    {
        let drained = retained
            .drain(REJECTION_BYTES, std::time::Duration::from_secs(2))
            .await;
        close_if_incomplete(req, res, drained);
        return Err(AppError::Validation("Expected a JSON request body".into()));
    }
    req.set_secure_max_size(REQUEST_BYTES);
    let payload = match req.payload().await {
        Ok(payload) => payload.clone(),
        Err(error) => {
            let drained = retained
                .drain(REJECTION_BYTES, std::time::Duration::from_secs(2))
                .await;
            close_if_incomplete(req, res, drained);
            let error = if retained.timed_out() {
                AppError::Timeout(
                    "Reading the document body exceeded its configured deadline".into(),
                )
            } else if exceeds_limit(&error) {
                AppError::QuotaExceeded(
                    "Document request exceeds the configured JSON budget".into(),
                )
            } else {
                AppError::Validation(error.to_string())
            };
            return Err(error);
        }
    };
    drop(retained);
    let parse_capacity = capacity.clone();
    let parsed = tokio::task::spawn_blocking(move || {
        let _capacity = parse_capacity;
        prepare(&payload)
    })
    .await
    .map_err(|_| AppError::Internal("Document parsing worker failed".into()))??;
    Ok((parsed, capacity))
}
