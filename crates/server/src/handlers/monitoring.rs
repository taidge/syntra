use diesel::prelude::*;
use horme::RunQueryDsl;
use salvo::prelude::*;

use crate::database::schema::documents::dsl as d;
use crate::database::schema::files::dsl as f;
use crate::database::schema::user_presence::dsl as up;
use crate::database::schema::users::dsl as u;
use crate::database::schema::webhook_deliveries::dsl as wd;
use crate::error::AppError;
use syntra_core::ErrorResponse;
use syntra_core::dto::ApiResponse;

use crate::middleware::auth::get_user_role;

macro_rules! count_or_unavailable {
    ($query:expr, $res:expr) => {
        match $query.await {
            Ok(value) => value,
            Err(error) => {
                use crate::middleware::request_observability::{database_cause, record_failure};
                let error = AppError::from(error);
                record_failure("monitoring", database_cause(&error));
                $res.status_code(StatusCode::SERVICE_UNAVAILABLE);
                $res.render(Json(ApiResponse::<()>::err(ErrorResponse {
                    code: 503,
                    message: "Monitoring temporarily unavailable".into(),
                    details: None,
                })));
                return;
            }
        }
    };
}

// ---------------------------------------------------------------------------
// GET /admin/monitoring  (Get current server metrics)
// ---------------------------------------------------------------------------

#[handler]
pub async fn get_monitoring(depot: &mut Depot, res: &mut Response) {
    if get_user_role(depot) != Some("admin".to_string()) {
        res.status_code(StatusCode::FORBIDDEN);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Forbidden("Admin required".into()).to_response(),
        )));
        return;
    }

    let state = crate::require_app_state!(depot, res);

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            super::render_error(res, AppError::database(e));
            return;
        }
    };

    let total_users = count_or_unavailable!(u::users.count().get_result::<i64>(&mut conn), res);

    let total_documents =
        count_or_unavailable!(d::documents.count().get_result::<i64>(&mut conn), res);

    let total_files = count_or_unavailable!(
        f::files
            .filter(f::is_trashed.eq(false))
            .count()
            .get_result::<i64>(&mut conn),
        res
    );

    let active_users = count_or_unavailable!(
        up::user_presence
            .filter(up::is_active.eq(true))
            .select(up::user_id)
            .distinct()
            .count()
            .get_result::<i64>(&mut conn),
        res
    );

    let active_documents = count_or_unavailable!(
        up::user_presence
            .filter(up::is_active.eq(true))
            .select(up::document_id)
            .distinct()
            .count()
            .get_result::<i64>(&mut conn),
        res
    );

    // Try to read memory info from /proc/self/status on Linux
    let rss_bytes: Option<u64> = {
        #[cfg(target_os = "linux")]
        {
            std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|s| {
                    s.lines()
                        .find(|line| line.starts_with("VmRSS:"))
                        .and_then(|line| {
                            line.split_whitespace()
                                .nth(1)
                                .and_then(|v| v.parse::<u64>().ok())
                                .map(|kb| kb * 1024) // Convert kB to bytes
                        })
                })
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    };

    let memory_info = serde_json::json!({
        "rss_bytes": rss_bytes,
    });

    // Compute uptime from AppState.started_at.
    let uptime_seconds = (chrono::Utc::now() - state.started_at).num_seconds();
    let database = state.db.state();

    let metrics = serde_json::json!({
        "total_users": total_users,
        "total_documents": total_documents,
        "total_files": total_files,
        "active_users": active_users,
        "active_documents": active_documents,
        "memory": memory_info,
        "uptime_seconds": uptime_seconds,
        "database": {
            "connections": database.connections,
            "idle_connections": database.idle_connections,
            "admitted_operations": database.admitted_operations,
            "checkouts": database.checkouts,
        },
    });

    res.status_code(StatusCode::OK);
    res.render(Json(ApiResponse::ok(metrics)));
}

// ---------------------------------------------------------------------------
// GET /admin/monitoring/documents  (Get per-document stats)
// ---------------------------------------------------------------------------

#[handler]
pub async fn get_document_stats(depot: &mut Depot, res: &mut Response) {
    if get_user_role(depot) != Some("admin".to_string()) {
        res.status_code(StatusCode::FORBIDDEN);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Forbidden("Admin required".into()).to_response(),
        )));
        return;
    }

    let state = crate::require_app_state!(depot, res);

    let mut conn = match state.db.get() {
        Ok(c) => c,
        Err(e) => {
            super::render_error(res, AppError::database(e));
            return;
        }
    };

    // Get all documents that have at least one active presence record.
    match up::user_presence
        .filter(up::is_active.eq(true))
        .select((up::document_id, up::user_id, up::last_seen_at))
        .load::<(String, String, String)>(&mut conn)
        .await
    {
        Ok(rows) => {
            // Group by document_id.
            let mut doc_map: std::collections::HashMap<String, Vec<serde_json::Value>> =
                std::collections::HashMap::new();

            for (doc_id, user_id, last_seen) in rows {
                doc_map.entry(doc_id).or_default().push(serde_json::json!({
                    "user_id": user_id,
                    "last_seen_at": last_seen,
                }));
            }

            let doc_stats: Vec<serde_json::Value> = doc_map
                .into_iter()
                .map(|(doc_id, sessions)| {
                    serde_json::json!({
                        "document_id": doc_id,
                        "active_sessions": sessions.len(),
                        "users": sessions,
                    })
                })
                .collect();

            res.status_code(StatusCode::OK);
            res.render(Json(ApiResponse::ok(doc_stats)));
        }
        Err(e) => {
            super::render_error(res, AppError::database(e));
        }
    }
}

#[derive(diesel::QueryableByName)]
pub(super) struct QueueStats {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub pending: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub processing: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub failed: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub oldest: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub reclaims: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub source: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub export: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub storage: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub unknown: i64,
}
// One consistent read. Never use unbounded job text or user data as metric labels.
pub(super) async fn queue_stats(conn: &mut crate::state::DbPool) -> horme::Result<QueueStats> {
    diesel::sql_query("SELECT
        count(*) FILTER (WHERE status='pending') pending,
        count(*) FILTER (WHERE status='processing') processing,
        count(*) FILTER (WHERE status='failed') failed,
        max(0,coalesce(unixepoch()-unixepoch(min(created_at) FILTER (WHERE status='pending')),0)) oldest,
        coalesce(sum(reclaims),0) reclaims,
        count(*) FILTER (WHERE status='failed' AND failure_stage='source') source,
        count(*) FILTER (WHERE status='failed' AND failure_stage='export') export,
        count(*) FILTER (WHERE status='failed' AND failure_stage='storage') storage,
        count(*) FILTER (WHERE status='failed' AND coalesce(failure_stage,'') NOT IN ('source','export','storage')) unknown
        FROM conversion_jobs").get_result(conn).await
}

/// Prometheus text exposition for scraping by standard monitoring stacks.
#[handler]
pub async fn prometheus_metrics(depot: &mut Depot, res: &mut Response) {
    if get_user_role(depot) != Some("admin".to_string()) {
        res.status_code(StatusCode::FORBIDDEN);
        res.render(Json(ApiResponse::<()>::err(
            AppError::Forbidden("Admin required".into()).to_response(),
        )));
        return;
    }
    let state = crate::require_app_state!(depot, res);
    let mut conn = match state.db.get() {
        Ok(conn) => conn,
        Err(error) => {
            super::render_error(res, AppError::database(error));
            return;
        }
    };
    let users = count_or_unavailable!(u::users.count().get_result::<i64>(&mut conn), res);
    let documents = count_or_unavailable!(d::documents.count().get_result::<i64>(&mut conn), res);
    let active = count_or_unavailable!(
        up::user_presence
            .filter(up::is_active.eq(true))
            .count()
            .get_result::<i64>(&mut conn),
        res
    );
    let QueueStats {
        pending,
        processing,
        failed,
        oldest,
        reclaims,
        source,
        export,
        storage,
        unknown,
    } = count_or_unavailable!(queue_stats(&mut conn), res);
    let webhook_failed = count_or_unavailable!(
        wd::webhook_deliveries
            .filter(wd::success.eq(false))
            .count()
            .get_result::<i64>(&mut conn),
        res
    );
    let uptime = (chrono::Utc::now() - state.started_at).num_seconds().max(0);
    let database = state.db.state();
    let db_connections = database.connections;
    let db_idle = database.idle_connections;
    let db_admitted = database.admitted_operations;
    let db_checkouts = database.checkouts;
    let body = format!(
        "# HELP syntra_uptime_seconds Server uptime in seconds\n# TYPE syntra_uptime_seconds gauge\nsyntra_uptime_seconds {uptime}\n\
# HELP syntra_users_total Registered users\n# TYPE syntra_users_total gauge\nsyntra_users_total {users}\n\
# HELP syntra_documents_total Stored documents\n# TYPE syntra_documents_total gauge\nsyntra_documents_total {documents}\n\
# HELP syntra_active_presence Active collaborative presence records\n# TYPE syntra_active_presence gauge\nsyntra_active_presence {active}\n\
# HELP syntra_conversion_jobs Durable conversion jobs by status\n# TYPE syntra_conversion_jobs gauge\nsyntra_conversion_jobs{{status=\"pending\"}} {pending}\nsyntra_conversion_jobs{{status=\"failed\"}} {failed}\n\
syntra_conversion_jobs{{status=\"processing\"}} {processing}\n\
# TYPE syntra_conversion_oldest_pending_seconds gauge\nsyntra_conversion_oldest_pending_seconds {oldest}\n\
# HELP syntra_conversion_reclaims Number of lease reclaims across retained jobs\n# TYPE syntra_conversion_reclaims gauge\nsyntra_conversion_reclaims {reclaims}\n\
# TYPE syntra_conversion_failures gauge\nsyntra_conversion_failures{{stage=\"source\"}} {source}\nsyntra_conversion_failures{{stage=\"export\"}} {export}\nsyntra_conversion_failures{{stage=\"storage\"}} {storage}\nsyntra_conversion_failures{{stage=\"unknown\"}} {unknown}\n\
# HELP syntra_webhook_deliveries_failed Failed webhook deliveries available for retry\n# TYPE syntra_webhook_deliveries_failed gauge\nsyntra_webhook_deliveries_failed {webhook_failed}\n\
# HELP syntra_database_connections Current SQLite pool connections\n# TYPE syntra_database_connections gauge\nsyntra_database_connections {db_connections}\n\
# HELP syntra_database_idle_connections SQLite connections available for a query lease\n# TYPE syntra_database_idle_connections gauge\nsyntra_database_idle_connections {db_idle}\n\
# HELP syntra_database_admitted_operations Admitted SQL operations including waiters and pending blocking cleanup\n# TYPE syntra_database_admitted_operations gauge\nsyntra_database_admitted_operations {db_admitted}\n\
# HELP syntra_database_checkouts_total SQL and transaction leases acquired since startup\n# TYPE syntra_database_checkouts_total counter\nsyntra_database_checkouts_total {db_checkouts}\n"
    );
    res.status_code(StatusCode::OK);
    res.headers_mut().insert(
        "content-type",
        "text/plain; version=0.0.4; charset=utf-8"
            .parse()
            .expect("static content type"),
    );
    res.body(body);
}
