use chrono::{Duration, Utc};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    core::scoring::score_rider,
    error::{AppError, AppResult},
    state::{AppState, TrackingBroadcast},
};

/// Attempts to dispatch a single READY order to the best nearby available rider.
/// Queries Redis GEO *before* acquiring PostgreSQL row locks.
pub async fn dispatch_order(state: &AppState, order_id: Uuid) -> AppResult<bool> {
    // 1. Read restaurant coordinates without locking
    let meta = sqlx::query(
        r#"
        SELECT o.status, o.rider_id, o.surge_multiplier, r.lat, r.lng
        FROM orders o
        JOIN restaurants r ON r.id = o.restaurant_id
        WHERE o.id = $1
        "#,
    )
    .bind(order_id)
    .fetch_optional(&state.db)
    .await?;

    let Some(meta) = meta else {
        return Ok(false);
    };
    let status: String = meta.get("status");
    let rider_id: Option<Uuid> = meta.get("rider_id");
    if status != "READY" || rider_id.is_some() {
        return Ok(false);
    }

    let rest_lat: f64 = meta.get("lat");
    let rest_lng: f64 = meta.get("lng");
    let surge: f64 = meta.get("surge_multiplier");

    // 2. Query Redis GEO *outside* any DB transaction
    let nearby = state
        .redis
        .nearby_riders(
            rest_lat,
            rest_lng,
            state.settings.dispatch_search_radius_km,
            30,
        )
        .await
        .unwrap_or_default();

    let candidate_ids: Vec<Uuid> = nearby.iter().map(|(id, _)| *id).collect();
    let dist_map: std::collections::HashMap<Uuid, f64> = nearby.into_iter().collect();

    // 3. Open transaction with consistent lock ordering: orders -> dispatch_offers -> riders
    let mut tx = state.db.begin().await?;

    let order_row =
        sqlx::query("SELECT status, rider_id FROM orders WHERE id = $1 FOR UPDATE SKIP LOCKED")
            .bind(order_id)
            .fetch_optional(&mut *tx)
            .await?;

    let Some(order) = order_row else {
        tx.rollback().await?;
        return Ok(false);
    };

    let status: String = order.get("status");
    let rider_id: Option<Uuid> = order.get("rider_id");
    if status != "READY" || rider_id.is_some() {
        sqlx::query("UPDATE orders SET next_dispatch_at = NULL WHERE id = $1")
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(false);
    }

    // Expire any timed-out PENDING offers using PostgreSQL clock and release their reservations
    let expired = sqlx::query(
        r#"
        UPDATE dispatch_offers
        SET status = 'EXPIRED', updated_at = NOW()
        WHERE order_id = $1 AND status = 'PENDING' AND expires_at <= NOW()
        RETURNING rider_id
        "#,
    )
    .bind(order_id)
    .fetch_optional(&mut *tx)
    .await?;

    if let Some(exp_row) = expired {
        let exp_rider_id: Uuid = exp_row.get("rider_id");
        sqlx::query(
            "UPDATE riders SET reserved_orders_count = GREATEST(0, reserved_orders_count - 1) WHERE id = $1",
        )
        .bind(exp_rider_id)
        .execute(&mut *tx)
        .await?;
        state.metrics.inc_expiries();
    }

    let active_offer =
        sqlx::query("SELECT id FROM dispatch_offers WHERE order_id = $1 AND status = 'PENDING'")
            .bind(order_id)
            .fetch_optional(&mut *tx)
            .await?;

    if active_offer.is_some() {
        tx.commit().await?;
        return Ok(false);
    }

    if candidate_ids.is_empty() {
        tx.commit().await?;
        return Ok(false);
    }

    // Filter eligible riders (online, has capacity including reservations, not tried in this round)
    let mut eligible = sqlx::query(
        r#"
        SELECT r.id, r.active_orders_count, r.reserved_orders_count, r.capacity
        FROM riders r
        WHERE r.id = ANY($1)
          AND r.is_online = TRUE
          AND (r.active_orders_count + r.reserved_orders_count) < r.capacity
          AND NOT EXISTS (
              SELECT 1 FROM dispatch_offers o
              WHERE o.order_id = $2 AND o.rider_id = r.id AND o.status IN ('EXPIRED', 'DECLINED')
          )
        "#,
    )
    .bind(&candidate_ids)
    .bind(order_id)
    .fetch_all(&mut *tx)
    .await?;

    // Reset candidate round if all nearby riders have been tried
    if eligible.is_empty() {
        sqlx::query("DELETE FROM dispatch_offers WHERE order_id = $1 AND status = 'EXPIRED'")
            .bind(order_id)
            .execute(&mut *tx)
            .await?;

        eligible = sqlx::query(
            r#"
            SELECT r.id, r.active_orders_count, r.reserved_orders_count, r.capacity
            FROM riders r
            WHERE r.id = ANY($1)
              AND r.is_online = TRUE
              AND (r.active_orders_count + r.reserved_orders_count) < r.capacity
            "#,
        )
        .bind(&candidate_ids)
        .fetch_all(&mut *tx)
        .await?;
    }

    let mut best_rider: Option<(Uuid, f64)> = None;
    for row in eligible {
        let rid: Uuid = row.get("id");
        let active: i32 = row.get("active_orders_count");
        let reserved: i32 = row.get("reserved_orders_count");
        let cap: i32 = row.get("capacity");
        let dist = dist_map.get(&rid).copied().unwrap_or(5.0);
        let score = score_rider(dist, active + reserved, cap, surge);
        if best_rider.map_or(true, |(_, best_score)| score < best_score) {
            best_rider = Some((rid, score));
        }
    }

    let Some((chosen_rider_id, score)) = best_rider else {
        tx.commit().await?;
        return Ok(false);
    };

    // Reserve capacity atomically on the chosen rider
    let reserved = sqlx::query(
        r#"
        UPDATE riders
        SET reserved_orders_count = reserved_orders_count + 1
        WHERE id = $1
          AND is_online = TRUE
          AND (active_orders_count + reserved_orders_count) < capacity
        RETURNING id
        "#,
    )
    .bind(chosen_rider_id)
    .fetch_optional(&mut *tx)
    .await?;

    if reserved.is_none() {
        tx.commit().await?;
        return Ok(false);
    }

    let expires_at = Utc::now() + Duration::seconds(state.settings.dispatch_offer_ttl_secs);
    sqlx::query(
        r#"
        INSERT INTO dispatch_offers (order_id, rider_id, status, score, expires_at)
        VALUES ($1, $2, 'PENDING', $3, $4)
        "#,
    )
    .bind(order_id)
    .bind(chosen_rider_id)
    .bind(score)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    state.metrics.inc_offers();
    Ok(true)
}

/// Atomically accepts a PENDING dispatch offer for `rider_user_id`.
/// Enforces consistent lock ordering: orders -> dispatch_offers -> riders.
pub async fn accept_offer(
    state: &AppState,
    offer_id: Uuid,
    rider_user_id: Uuid,
) -> AppResult<Uuid> {
    let mut tx = state.db.begin().await?;

    let meta = sqlx::query(
        r#"
        SELECT o.order_id, r.id AS rider_id
        FROM dispatch_offers o
        JOIN riders r ON r.id = o.rider_id
        WHERE o.id = $1 AND r.user_id = $2
        "#,
    )
    .bind(offer_id)
    .bind(rider_user_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Offer not found for this rider".to_string()))?;

    let order_id: Uuid = meta.get("order_id");
    let rider_id: Uuid = meta.get("rider_id");

    // 1. Lock order
    let order_row = sqlx::query("SELECT status, rider_id FROM orders WHERE id = $1 FOR UPDATE")
        .bind(order_id)
        .fetch_one(&mut *tx)
        .await?;

    let order_status: String = order_row.get("status");
    let existing_rider: Option<Uuid> = order_row.get("rider_id");
    if order_status != "READY" || existing_rider.is_some() {
        return Err(AppError::Conflict(
            "Order is already assigned or no longer ready".to_string(),
        ));
    }

    // 2. Lock offer and recheck expiration using PostgreSQL clock
    let offer_row = sqlx::query(
        "SELECT status, (expires_at <= NOW()) AS is_expired FROM dispatch_offers WHERE id = $1 FOR UPDATE",
    )
    .bind(offer_id)
    .fetch_one(&mut *tx)
    .await?;

    let offer_status: String = offer_row.get("status");
    let is_expired: bool = offer_row.get("is_expired");
    if offer_status != "PENDING" {
        return Err(AppError::Conflict(format!("Offer is {offer_status}")));
    }
    if is_expired {
        sqlx::query(
            "UPDATE dispatch_offers SET status = 'EXPIRED', updated_at = NOW() WHERE id = $1",
        )
        .bind(offer_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE riders SET reserved_orders_count = GREATEST(0, reserved_orders_count - 1) WHERE id = $1",
        )
        .bind(rider_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Err(AppError::Conflict("Offer has expired".to_string()));
    }

    // 3. Lock rider, reject offline riders, and convert reservation into active_orders_count
    let updated_rider = sqlx::query(
        r#"
        UPDATE riders
        SET active_orders_count = active_orders_count + 1,
            reserved_orders_count = GREATEST(0, reserved_orders_count - 1)
        WHERE id = $1
          AND is_online = TRUE
          AND active_orders_count < capacity
        RETURNING lat, lng
        "#,
    )
    .bind(rider_id)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(rider_coords) = updated_rider else {
        return Err(AppError::Conflict(
            "Rider is offline or at maximum capacity".to_string(),
        ));
    };

    sqlx::query("UPDATE dispatch_offers SET status = 'ACCEPTED', updated_at = NOW() WHERE id = $1")
        .bind(offer_id)
        .execute(&mut *tx)
        .await?;

    sqlx::query(
        "UPDATE orders SET rider_id = $1, next_dispatch_at = NULL, updated_at = NOW() WHERE id = $2",
    )
    .bind(rider_id)
    .bind(order_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    state.metrics.inc_accepts();

    let _ = state.tracking_tx.send(TrackingBroadcast {
        order_id,
        event_type: "rider_assigned".to_string(),
        status: "READY".to_string(),
        rider_lat: rider_coords.get("lat"),
        rider_lng: rider_coords.get("lng"),
        eta_seconds: None,
        timestamp: Utc::now(),
    });

    Ok(order_id)
}
