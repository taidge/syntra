/// Obtain the shared application state without allowing a missing router
/// injection to panic the process. Handlers use this macro because Salvo
/// handlers return `()` and therefore cannot use `?` with a typed extractor.
#[macro_export]
macro_rules! require_app_state {
    ($depot:expr, $res:expr) => {{
        match $depot.get_typed::<std::sync::Arc<$crate::state::AppState>>() {
            Ok(state) => state.clone(),
            Err(_) => {
                $res.status_code(salvo::http::StatusCode::INTERNAL_SERVER_ERROR);
                $res.render(salvo::prelude::Json(serde_json::json!({
                    "success": false,
                    "error": { "code": 500, "message": "Application state unavailable" }
                })));
                return;
            }
        }
    }};
}

pub(crate) fn stored<'a, T: TryFrom<&'a str, Error = serde::de::value::Error>>(
    value: &'a str,
    row_id: &str,
) -> Result<T, crate::error::AppError> {
    T::try_from(value).map_err(|_| {
        tracing::error!(
            row_id,
            kind = std::any::type_name::<T>(),
            "Invalid stored enum"
        );
        crate::error::AppError::database("Invalid stored enum")
    })
}

macro_rules! require_stored {
    ($res:expr, $ty:ty, $value:expr, $id:expr) => {
        match super::stored::<$ty>($value, $id) {
            Ok(value) => value,
            Err(error) => {
                super::render_error($res, error);
                return;
            }
        }
    };
}

pub mod access;
pub mod admin;
pub mod ai;
pub mod api_keys;
pub mod auth;
pub mod backup;
pub mod batch;
pub mod branding;
pub mod capabilities;
pub mod client_log;
pub mod comments;
pub mod convert;
pub mod documents;
pub mod favorites;
mod file_content;
mod file_listing;
pub mod file_locks;
pub mod file_properties;
pub mod file_versions;
pub mod files;
pub mod folders;
pub mod groups;
pub mod health;
pub mod invitations;
pub mod ip_restrictions;
mod model_request;
pub mod monitoring;
pub mod notification_prefs;
pub mod notifications;
pub mod operability;
pub mod password_policy;
pub mod pdf;
pub mod presence;
pub mod quota;
pub mod recent;
mod request_body;
pub mod rooms;
pub mod search;
pub mod sessions;
pub mod settings;
pub mod shares;
pub mod signatures;
pub mod smtp;
pub mod spa;
pub mod tags;
pub mod templates;
pub mod tenants;
pub mod totp;
pub mod trash;
pub mod upload;
pub mod watermark;
pub mod webhooks;
pub mod wopi;
pub mod ws;
pub mod ws_notifications;

/// Keep the transport status and the JSON error code in sync.
fn render_error(res: &mut salvo::prelude::Response, error: crate::error::AppError) {
    use salvo::prelude::{Json, StatusCode};
    let response = error.to_response();
    res.status_code(
        StatusCode::from_u16(response.code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
    );
    res.render(Json(syntra_core::dto::ApiResponse::<()>::err(response)));
}
