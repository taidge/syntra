use diesel::prelude::*;
use diesel::sql_types::{Nullable, Text};
use horme::RunQueryDsl;
use salvo::prelude::*;
use serde::Serialize;
use syntra_core::dto::{ApiResponse, FileResponse};
use syntra_core::error::AppError;
use syntra_core::schema::recent_files::dsl as rf;
use uuid::Uuid;

use super::file_listing::{ListedFile, SELECT_METADATA, VISIBLE_TO_ACTOR};
use crate::middleware::auth::get_user_id;

fn actor(depot: &Depot) -> Result<String, AppError> {
    get_user_id(depot).ok_or_else(|| AppError::Auth("Not authenticated".into()))
}

fn respond<T: Serialize + Send>(res: &mut Response, result: Result<T, AppError>) {
    match result {
        Ok(data) => res.render(Json(ApiResponse::ok(data))),
        Err(error) => {
            res.status_code(
                StatusCode::from_u16(error.status_code())
                    .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            );
            res.render(Json(ApiResponse::<()>::err(error.to_response())));
        }
    }
}

#[derive(QueryableByName)]
struct RecentRow {
    #[diesel(embed)]
    file: ListedFile,
    #[diesel(sql_type = Nullable<Text>)]
    accessed_at: Option<String>,
}

#[derive(Serialize)]
struct RecentFileResponse {
    #[serde(flatten)]
    file: FileResponse,
    accessed_at: Option<String>,
}

#[handler]
pub async fn list_recent(depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let result = async {
        let uid = actor(depot)?;
        let rows = diesel::sql_query(format!(
            "SELECT files.*, strftime('%Y-%m-%dT%H:%M:%fZ', r.accessed_at) AS accessed_at
             FROM ({SELECT_METADATA}) AS files JOIN recent_files r ON r.file_id = files.id
             WHERE r.user_id = ?1 AND files.is_trashed = 0 AND files.is_folder = 0 AND {VISIBLE_TO_ACTOR}
             ORDER BY julianday(r.accessed_at) DESC, r.rowid DESC LIMIT 50"
        ))
        .bind::<Text, _>(uid)
        .load::<RecentRow>(&mut state.db.clone())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| RecentFileResponse {
                file: row.file.into_response(),
                accessed_at: row.accessed_at,
            })
            .collect::<Vec<_>>())
    }
    .await;
    respond(res, result);
}

#[handler]
pub async fn record_recent(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let result = async {
        let uid = actor(depot)?;
        let file_id = req
            .param::<Uuid>("file_id")
            .ok_or_else(|| AppError::Validation("Invalid file ID".into()))?;
        // Advance the rowid on every visit to break ties between opens in the same millisecond.
        let recorded = diesel::sql_query(format!(
            "INSERT INTO recent_files(id, user_id, file_id, accessed_at)
             SELECT ?3, ?1, files.id, strftime('%Y-%m-%dT%H:%M:%fZ', 'now') FROM files
             WHERE files.id = ?2 AND files.is_trashed = 0 AND files.is_folder = 0 AND {VISIBLE_TO_ACTOR}
             ON CONFLICT(user_id, file_id) DO UPDATE SET
                 accessed_at = excluded.accessed_at, rowid = excluded.rowid"
        ))
        .bind::<Text, _>(uid)
        .bind::<Text, _>(file_id.to_string())
        .bind::<Text, _>(Uuid::new_v4().to_string())
        .execute(&mut state.db.clone())
        .await?;
        if recorded == 0 {
            return Err(AppError::NotFound("File not found".into()));
        }
        Ok(serde_json::json!({ "file_id": file_id }))
    }
    .await;
    respond(res, result);
}

#[handler]
pub async fn clear_recent(depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let result = async {
        let uid = actor(depot)?;
        let count = diesel::delete(rf::recent_files.filter(rf::user_id.eq(uid)))
            .execute(&mut state.db.clone())
            .await?;
        Ok(serde_json::json!({ "message": "Recent files cleared", "count": count }))
    }
    .await;
    respond(res, result);
}
