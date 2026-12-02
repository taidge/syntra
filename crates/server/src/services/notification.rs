use chrono::Utc;
use horme::prelude::*;
use uuid::Uuid;

use diesel::sql_types::{Nullable, Text};

use crate::services::NotificationBus;

pub struct NotificationService;

impl NotificationService {
    pub async fn create(
        pool: &crate::state::DbPool,
        bus: &NotificationBus,
        user_id: &str,
        notification_type: &str,
        title: &str,
        message: &str,
        link: Option<&str>,
    ) {
        let mut conn = match pool.get() {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("NotificationService: failed to get db connection: {e}");
                return;
            }
        };

        let id = Uuid::new_v4().to_string();
        let created_at = Utc::now().to_rfc3339();
        let link_owned = link.map(|s| s.to_string());

        // Evaluate the preference in the same SQLite statement as the insert.
        // A realtime event is published only for a notification that was saved.
        match diesel::sql_query("INSERT INTO notifications(id,user_id,notification_type,title,message,link,is_read,created_at)
                SELECT ?,?,?,?,?,?,0,? WHERE NOT EXISTS (
                    SELECT 1 FROM notification_preferences WHERE user_id=? AND event_type=? AND enabled=0
                )")
            .bind::<Text, _>(&id)
            .bind::<Text, _>(user_id)
            .bind::<Text, _>(notification_type)
            .bind::<Text, _>(title)
            .bind::<Text, _>(message)
            .bind::<Nullable<Text>, _>(link)
            .bind::<Text, _>(&created_at)
            .bind::<Text, _>(user_id)
            .bind::<Text, _>(notification_type)
            .execute(&mut conn)
            .await
        {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) => {
                tracing::error!("NotificationService: failed to insert notification: {e}");
                return;
            }
        }

        let payload = serde_json::json!({
            "id": id,
            "notification_type": notification_type,
            "title": title,
            "message": message,
            "link": link_owned,
            "is_read": false,
            "created_at": created_at,
        });

        let payload_str = match serde_json::to_string(&payload) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!("NotificationService: failed to serialize payload: {e}");
                return;
            }
        };

        bus.publish(user_id, &payload_str).await;
    }
}
