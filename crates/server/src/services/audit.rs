use chrono::Utc;
use horme::prelude::*;
use uuid::Uuid;

use crate::database::models::NewActivityLog;
use crate::database::schema::activity_logs::dsl as al;

pub struct AuditService;

#[derive(Default)]
pub struct AuditContext<'a> {
    pub details: Option<&'a str>,
    pub ip_address: Option<&'a str>,
    pub user_agent: Option<&'a str>,
}

impl AuditService {
    /// Log an activity to the `activity_logs` table.
    ///
    /// `ip_address` and `user_agent` are optional enhanced-audit fields that, when
    /// present, enrich the log entry with request context.
    pub async fn log(
        conn: &mut impl horme::GetConnection<Connection = crate::database::DbConnection>,
        user_id: &str,
        action: &str,
        resource_type: &str,
        resource_id: &str,
        context: AuditContext<'_>,
    ) {
        let entry = NewActivityLog {
            id: Uuid::new_v4().to_string(),
            user_id: user_id.to_string(),
            action: action.to_string(),
            resource_type: resource_type.to_string(),
            resource_id: resource_id.to_string(),
            details: context.details.map(|s| s.to_string()),
            created_at: Utc::now().to_rfc3339(),
            ip_address: context.ip_address.map(|s| s.to_string()),
            user_agent: context.user_agent.map(|s| s.to_string()),
        };

        if let Err(e) = diesel::insert_into(al::activity_logs)
            .values(&entry)
            .execute(conn)
            .await
        {
            tracing::error!("AuditService: failed to insert activity log: {e}");
        }
    }
}
