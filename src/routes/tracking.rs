use std::{convert::Infallible, time::Duration};
use axum::{
    extract::{Path, State},
    response::sse::{Event, KeepAlive, Sse},
};
use futures::stream::Stream;
use sqlx::Row;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    core::eta::estimate_eta_seconds,
    error::{AppError, AppResult},
    state::AppState,
    types::{LatLng, Role},
};

#[utoipa::path(
    get,
    path = "/api/orders/{id}/track",
    params(("id" = Uuid, Path, description = "Order ID")),
    responses((status = 200, description = "SSE tracking stream"))
)]
pub async fn track(
    State(state): State<AppState>,
    user: AuthUser,
    Path(order_id): Path<Uuid>,
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let row = sqlx::query(
        r#"
        SELECT o.customer_id, o.status, o.delivery_lat, o.delivery_lng,
               r.owner_id AS restaurant_owner_id, r.lat AS rest_lat, r.lng AS rest_lng,
               rd.user_id AS rider_user_id, rd.lat AS rider_lat, rd.lng AS rider_lng
        FROM orders o
        JOIN restaurants r ON r.id = o.restaurant_id
        LEFT JOIN riders rd ON rd.id = o.rider_id
        WHERE o.id = $1
        "#,
    )
    .bind(order_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Order not found".to_string()))?;

    let customer_id: Uuid = row.get("customer_id");
    let restaurant_owner_id: Uuid = row.get("restaurant_owner_id");
    let rider_user_id: Option<Uuid> = row.get("rider_user_id");

    let authorized = match user.role {
        Role::Admin => true,
        Role::Customer => customer_id == user.user_id,
        Role::Restaurant => restaurant_owner_id == user.user_id,
        Role::Rider => rider_user_id == Some(user.user_id),
    };
    if !authorized {
        return Err(AppError::Forbidden(
            "You are not authorized to track this order".to_string(),
        ));
    }

    let status: String = row.get("status");
    let rider_lat: Option<f64> = row.get("rider_lat");
    let rider_lng: Option<f64> = row.get("rider_lng");
    let eta_seconds = match (rider_lat, rider_lng) {
        (Some(lat), Some(lng)) if status == "READY" => Some(estimate_eta_seconds(
            LatLng { lat, lng },
            LatLng {
                lat: row.get("rest_lat"),
                lng: row.get("rest_lng"),
            },
        )),
        (Some(lat), Some(lng)) if status == "PICKED_UP" => Some(estimate_eta_seconds(
            LatLng { lat, lng },
            LatLng {
                lat: row.get("delivery_lat"),
                lng: row.get("delivery_lng"),
            },
        )),
        _ => None,
    };

    let snapshot = serde_json::json!({
        "order_id": order_id,
        "event_type": "snapshot",
        "status": status,
        "rider_lat": rider_lat,
        "rider_lng": rider_lng,
        "eta_seconds": eta_seconds,
        "timestamp": chrono::Utc::now(),
    });

    let mut rx = state.tracking_tx.subscribe();

    let stream = async_stream::stream! {
        yield Ok(Event::default().event("snapshot").data(snapshot.to_string()));

        loop {
            match rx.recv().await {
                Ok(msg) if msg.order_id == order_id => {
                    if let Ok(data) = serde_json::to_string(&msg) {
                        yield Ok(Event::default().event(msg.event_type).data(data));
                    }
                }
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}
