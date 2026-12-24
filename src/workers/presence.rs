use std::time::Duration;
use sqlx::Row;
use uuid::Uuid;

use crate::state::AppState;

pub async fn run_presence_sweeper(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(10));
    let threshold_secs = state.settings.rider_offline_threshold_secs;

    loop {
        interval.tick().await;

        let res = sqlx::query(
            r#"
            UPDATE riders
            SET is_online = FALSE
            WHERE is_online = TRUE
              AND (last_seen_at IS NULL OR last_seen_at < NOW() - make_interval(secs => $1))
            RETURNING id
            "#,
        )
        .bind(threshold_secs as f64)
        .fetch_all(&state.db)
        .await;

        match res {
            Ok(rows) => {
                for row in rows {
                    let rider_id: Uuid = row.get("id");
                    let _ = state.redis.remove_rider_geo(rider_id).await;
                    tracing::info!(rider_id = %rider_id, "Marked rider offline after heartbeat timeout");
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "Presence sweeper failed");
            }
        }
    }
}
