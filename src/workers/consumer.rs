use std::time::Duration;
use uuid::Uuid;

use crate::{core::dispatch, state::AppState};

pub async fn run_consumer(state: AppState) {
    let consumer_name = format!("worker-{}", Uuid::new_v4());
    if let Err(e) = state.redis.ensure_dispatch_group().await {
        tracing::error!(error = %e, "Failed to ensure dispatch consumer group");
    }

    loop {
        match state
            .redis
            .read_dispatch_group(&consumer_name, 10, 1000)
            .await
        {
            Ok(items) => {
                for (msg_id, order_id) in items {
                    if let Err(e) = dispatch::dispatch_order(&state, order_id).await {
                        tracing::warn!(order_id = %order_id, error = %e, "Dispatch attempt failed");
                    }
                    if let Err(e) = state.redis.ack_dispatch(&msg_id).await {
                        tracing::warn!(msg_id = %msg_id, error = %e, "Failed to ACK dispatch message");
                    }
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "Redis stream read error; backing off");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}
