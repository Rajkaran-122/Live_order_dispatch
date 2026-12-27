use sqlx::Row;
use std::time::Duration;
use uuid::Uuid;

use crate::state::AppState;

pub async fn run_relay(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_millis(200));
    let retry_secs = state.settings.dispatch_retry_interval_secs;

    loop {
        interval.tick().await;

        let res = sqlx::query(
            r#"
            UPDATE orders
            SET next_dispatch_at = NOW() + make_interval(secs => $1)
            WHERE id IN (
                SELECT id FROM orders
                WHERE status = 'READY'
                  AND rider_id IS NULL
                  AND next_dispatch_at IS NOT NULL
                  AND next_dispatch_at <= NOW()
                ORDER BY next_dispatch_at ASC
                LIMIT 50
                FOR UPDATE SKIP LOCKED
            )
            RETURNING id
            "#,
        )
        .bind(retry_secs as f64)
        .fetch_all(&state.db)
        .await;

        match res {
            Ok(rows) => {
                for row in rows {
                    let order_id: Uuid = row.get("id");
                    if let Err(e) = state.redis.enqueue_dispatch(order_id).await {
                        tracing::warn!(order_id = %order_id, error = %e, "Failed to enqueue dispatch");
                    }
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "Relay outbox poll failed");
            }
        }
    }
}
