use chrono::Utc;
use diesel::prelude::*;
use horme::RunQueryDsl;
use salvo::prelude::*;
use uuid::Uuid;

use syntra_core::dto::{ApiResponse, FavoriteRequest};
use syntra_core::error::AppError;
use syntra_core::schema::favorites::dsl as fav;

use crate::middleware::auth::get_user_id;

// ---------------------------------------------------------------------------
// POST /favorites
// ---------------------------------------------------------------------------

#[handler]
pub async fn add_favorite(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let body: FavoriteRequest = match req.parse_json().await {
        Ok(b) => b,
        Err(e) => {
            res.status_code(StatusCode::BAD_REQUEST);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Validation(e.to_string()).to_response(),
            )));
            return;
        }
    };

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
            return;
        }
    };

    let fav_id_val = Uuid::new_v4();
    use diesel::sql_types::Text;
    let visible = super::file_listing::VISIBLE_TO_ACTOR;
    match diesel::sql_query(format!(
        "INSERT INTO favorites(id,user_id,file_id,created_at)
        SELECT ?3,?1,files.id,?4 FROM files WHERE files.id=?2 AND files.is_trashed=0 AND {visible}"
    ))
    .bind::<Text, _>(&uid)
    .bind::<Text, _>(body.file_id.to_string())
    .bind::<Text, _>(fav_id_val.to_string())
    .bind::<Text, _>(Utc::now().to_rfc3339())
    .execute(&mut conn)
    .await
    {
        Ok(0) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("File not found".into()).to_response(),
            )));
        }
        Ok(_) => {
            res.status_code(StatusCode::CREATED);
            res.render(Json(ApiResponse::ok(
                serde_json::json!({ "message": "Favorite added", "id": fav_id_val }),
            )));
        }
        Err(e) => {
            let error = AppError::from(e);
            res.status_code(
                StatusCode::from_u16(error.status_code())
                    .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            );
            res.render(Json(ApiResponse::<()>::err(error.to_response())));
        }
    }
}

// ---------------------------------------------------------------------------
// DELETE /favorites/:file_id
// ---------------------------------------------------------------------------

#[handler]
pub async fn remove_favorite(req: &mut Request, depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    let file_id_param: String = req.param("file_id").unwrap_or_default();

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
            return;
        }
    };

    match diesel::delete(
        fav::favorites
            .filter(fav::user_id.eq(&uid))
            .filter(fav::file_id.eq(&file_id_param)),
    )
    .execute(&mut conn)
    .await
    {
        Ok(0) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Favorite not found".into()).to_response(),
            )));
        }
        Ok(_) => {
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(
                serde_json::json!({ "message": "Favorite removed" }),
            )));
        }
        Err(e) => {
            res.status_code(StatusCode::INTERNAL_SERVER_ERROR);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Database(e.to_string()).to_response(),
            )));
        }
    }
}

// ---------------------------------------------------------------------------
// GET /favorites
// ---------------------------------------------------------------------------

#[handler]
pub async fn list_favorites(depot: &mut Depot, res: &mut Response) {
    let state = crate::require_app_state!(depot, res);
    let uid = match get_user_id(depot) {
        Some(val) => val,
        None => {
            res.status_code(StatusCode::UNAUTHORIZED);
            res.render(Json(ApiResponse::<()>::err(
                AppError::Auth("Not authenticated".into()).to_response(),
            )));
            return;
        }
    };

    super::file_listing::render_collection(
        &state.db,
        &uid,
        super::file_listing::Collection::Favorites,
        res,
    )
    .await;
}
