use chrono::Utc;
use diesel::prelude::*;
use horme::RunQueryDsl;
use salvo::prelude::*;

use syntra_core::dto::{ApiResponse, NotificationResponse};
use syntra_core::error::AppError;
use syntra_core::models::NotificationType;
use syntra_core::schema::notifications::dsl as n;

use crate::middleware::auth::get_user_id;

// ---------------------------------------------------------------------------
// GET /notifications
// ---------------------------------------------------------------------------

#[handler]
pub async fn list_notifications(depot: &mut Depot, res: &mut Response) {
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

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            super::render_error(res, AppError::database(e));
            return;
        }
    };

    match n::notifications
        .filter(n::user_id.eq(&uid))
        .order(n::created_at.desc())
        .limit(100)
        .select((
            n::id,
            n::notification_type,
            n::title,
            n::message,
            n::link,
            n::is_read,
            n::created_at,
        ))
        .load::<(
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            bool,
            String,
        )>(&mut conn)
        .await
    {
        Ok(rows) => {
            let notifs: Vec<NotificationResponse> = rows
                .into_iter()
                .map(
                    |(nid, ntype, ntitle, nmsg, nlink, nread, ncat)| NotificationResponse {
                        id: nid.parse().unwrap_or_default(),
                        notification_type: NotificationType::parse_lossy(&ntype),
                        title: ntitle,
                        message: nmsg.unwrap_or_default(),
                        link: nlink,
                        is_read: nread,
                        created_at: ncat.parse().unwrap_or_else(|_| Utc::now()),
                    },
                )
                .collect();
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(notifs)));
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
        }
    }
}

// ---------------------------------------------------------------------------
// PUT /notifications/:id/read
// ---------------------------------------------------------------------------

#[handler]
pub async fn mark_read(req: &mut Request, depot: &mut Depot, res: &mut Response) {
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

    let notif_id_param: String = req.param("id").unwrap_or_default();

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            super::render_error(res, AppError::database(e));
            return;
        }
    };

    match diesel::update(
        n::notifications
            .filter(n::id.eq(&notif_id_param))
            .filter(n::user_id.eq(&uid)),
    )
    .set(n::is_read.eq(true))
    .execute(&mut conn)
    .await
    {
        Ok(0) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Notification not found".into()).to_response(),
            )));
        }
        Ok(_) => {
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(
                serde_json::json!({ "message": "Marked as read" }),
            )));
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
        }
    }
}

// ---------------------------------------------------------------------------
// PUT /notifications/read-all
// ---------------------------------------------------------------------------

#[handler]
pub async fn mark_all_read(depot: &mut Depot, res: &mut Response) {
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

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            super::render_error(res, AppError::database(e));
            return;
        }
    };

    match diesel::update(
        n::notifications
            .filter(n::user_id.eq(&uid))
            .filter(n::is_read.eq(false)),
    )
    .set(n::is_read.eq(true))
    .execute(&mut conn)
    .await
    {
        Ok(count) => {
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(serde_json::json!({
                "message": "All notifications marked as read",
                "count": count
            }))));
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
        }
    }
}

// ---------------------------------------------------------------------------
// DELETE /notifications/:id
// ---------------------------------------------------------------------------

#[handler]
pub async fn delete_notification(req: &mut Request, depot: &mut Depot, res: &mut Response) {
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

    let notif_id_param: String = req.param("id").unwrap_or_default();

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            super::render_error(res, AppError::database(e));
            return;
        }
    };

    match diesel::delete(
        n::notifications
            .filter(n::id.eq(&notif_id_param))
            .filter(n::user_id.eq(&uid)),
    )
    .execute(&mut conn)
    .await
    {
        Ok(0) => {
            res.status_code(StatusCode::NOT_FOUND);
            res.render(Json(ApiResponse::<()>::err(
                AppError::NotFound("Notification not found".into()).to_response(),
            )));
        }
        Ok(_) => {
            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(
                serde_json::json!({ "message": "Notification deleted" }),
            )));
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
        }
    }
}
