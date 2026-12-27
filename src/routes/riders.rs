use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    core::{dispatch, eta::estimate_eta_seconds},
    error::{AppError, AppResult},
    state::{AppState, TrackingBroadcast},
    types::{LatLng, Role},
};

#[derive(Serialize, ToSchema)]
pub struct RiderProfileResponse {
    pub id: Uuid,
    pub user_id: Uuid,
    pub capacity: i32,
    pub active_orders_count: i32,
    pub reserved_orders_count: i32,
    pub is_online: bool,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
}

#[derive(Deserialize, ToSchema)]
pub struct LocationUpdateRequest {
    pub lat: f64,
    pub lng: f64,
}

#[derive(Serialize, ToSchema)]
pub struct OfferItem {
    pub offer_id: Uuid,
    pub order_id: Uuid,
    pub status: String,
    pub score: f64,
    pub expires_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct OffersListResponse {
    pub offers: Vec<OfferItem>,
}

#[derive(Serialize, ToSchema)]
pub struct AcceptOfferResponse {
    pub order_id: Uuid,
    pub status: String,
}

#[utoipa::path(
    get,
    path = "/api/riders/me",
    responses((status = 200, body = RiderProfileResponse))
)]
pub async fn get_me(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<RiderProfileResponse>> {
    user.require_role(&[Role::Rider, Role::Admin])?;
    let row = sqlx::query(
        "SELECT id, user_id, capacity, active_orders_count, reserved_orders_count, is_online, lat, lng FROM riders WHERE user_id = $1",
    )
    .bind(user.user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Rider profile not found".to_string()))?;

    Ok(Json(RiderProfileResponse {
        id: row.get("id"),
        user_id: row.get("user_id"),
        capacity: row.get("capacity"),
        active_orders_count: row.get("active_orders_count"),
        reserved_orders_count: row.get("reserved_orders_count"),
        is_online: row.get("is_online"),
        lat: row.get("lat"),
        lng: row.get("lng"),
    }))
}

async fn handle_location_update(
    state: AppState,
    user: AuthUser,
    expected_rider_id: Option<Uuid>,
    req: LocationUpdateRequest,
) -> AppResult<Json<serde_json::Value>> {
    user.require_role(&[Role::Rider])?;
    let pos = LatLng {
        lat: req.lat,
        lng: req.lng,
    };
    if !pos.is_valid() {
        return Err(AppError::Validation("Invalid coordinates".to_string()));
    }

    let row = sqlx::query(
        r#"
        UPDATE riders
        SET lat = $1, lng = $2, is_online = TRUE, last_seen_at = NOW()
        WHERE user_id = $3
        RETURNING id
        "#,
    )
    .bind(req.lat)
    .bind(req.lng)
    .bind(user.user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Rider profile not found".to_string()))?;

    let rider_id: Uuid = row.get("id");
    if let Some(exp) = expected_rider_id {
        if exp != rider_id {
            return Err(AppError::Forbidden(
                "Cannot report location for another rider".to_string(),
            ));
        }
    }

    state
        .redis
        .upsert_rider_location(
            rider_id,
            req.lat,
            req.lng,
            state.settings.rider_offline_threshold_secs,
        )
        .await?;

    let active_orders = sqlx::query(
        r#"
        SELECT o.id, o.status, o.delivery_lat, o.delivery_lng, r.lat AS rest_lat, r.lng AS rest_lng
        FROM orders o
        JOIN restaurants r ON r.id = o.restaurant_id
        WHERE o.rider_id = $1 AND o.status IN ('READY', 'PICKED_UP')
        "#,
    )
    .bind(rider_id)
    .fetch_all(&state.db)
    .await?;

    for ord in active_orders {
        let order_id: Uuid = ord.get("id");
        let status: String = ord.get("status");
        let target = if status == "READY" {
            LatLng {
                lat: ord.get("rest_lat"),
                lng: ord.get("rest_lng"),
            }
        } else {
            LatLng {
                lat: ord.get("delivery_lat"),
                lng: ord.get("delivery_lng"),
            }
        };
        let eta = estimate_eta_seconds(pos, target);
        let _ = state.tracking_tx.send(TrackingBroadcast {
            order_id,
            event_type: "location_update".to_string(),
            status,
            rider_lat: Some(req.lat),
            rider_lng: Some(req.lng),
            eta_seconds: Some(eta),
            timestamp: Utc::now(),
        });
    }

    Ok(Json(serde_json::json!({ "ok": true })))
}

#[utoipa::path(
    post,
    path = "/api/riders/{id}/location",
    params(("id" = Uuid, Path, description = "Rider ID")),
    request_body = LocationUpdateRequest,
    responses((status = 200))
)]
pub async fn report_location_by_id(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<LocationUpdateRequest>,
) -> AppResult<Json<serde_json::Value>> {
    handle_location_update(state, user, Some(id), req).await
}

pub async fn report_location(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<LocationUpdateRequest>,
) -> AppResult<Json<serde_json::Value>> {
    handle_location_update(state, user, None, req).await
}

async fn handle_list_offers(
    state: AppState,
    user: AuthUser,
    expected_rider_id: Option<Uuid>,
) -> AppResult<Json<OffersListResponse>> {
    user.require_role(&[Role::Rider])?;
    if let Some(exp) = expected_rider_id {
        let rider_row = sqlx::query("SELECT id FROM riders WHERE user_id = $1")
            .bind(user.user_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("Rider not found".to_string()))?;
        let actual_id: Uuid = rider_row.get("id");
        if actual_id != exp {
            return Err(AppError::Forbidden(
                "Cannot view another rider's offers".to_string(),
            ));
        }
    }

    let rows = sqlx::query(
        r#"
        SELECT o.id, o.order_id, o.status, o.score, o.expires_at
        FROM dispatch_offers o
        JOIN riders r ON r.id = o.rider_id
        WHERE r.user_id = $1 AND o.status = 'PENDING' AND o.expires_at > NOW()
        ORDER BY o.created_at DESC
        "#,
    )
    .bind(user.user_id)
    .fetch_all(&state.db)
    .await?;

    let offers = rows
        .into_iter()
        .map(|r| OfferItem {
            offer_id: r.get("id"),
            order_id: r.get("order_id"),
            status: r.get("status"),
            score: r.get("score"),
            expires_at: r.get("expires_at"),
        })
        .collect();

    Ok(Json(OffersListResponse { offers }))
}

#[utoipa::path(
    get,
    path = "/api/riders/{id}/offers",
    params(("id" = Uuid, Path, description = "Rider ID")),
    responses((status = 200, body = OffersListResponse))
)]
pub async fn list_offers_by_id(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OffersListResponse>> {
    handle_list_offers(state, user, Some(id)).await
}

pub async fn list_offers(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<OffersListResponse>> {
    handle_list_offers(state, user, None).await
}

#[utoipa::path(
    post,
    path = "/api/riders/{id}/offers/{offerId}/accept",
    params(("id" = Uuid, Path, description = "Rider ID"), ("offerId" = Uuid, Path, description = "Offer ID")),
    responses((status = 200, body = AcceptOfferResponse))
)]
pub async fn accept_offer_by_id(
    State(state): State<AppState>,
    user: AuthUser,
    Path((rider_id, offer_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<AcceptOfferResponse>> {
    user.require_role(&[Role::Rider])?;
    let rider_row = sqlx::query("SELECT id FROM riders WHERE user_id = $1")
        .bind(user.user_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("Rider not found".to_string()))?;
    let actual_id: Uuid = rider_row.get("id");
    if actual_id != rider_id {
        return Err(AppError::Forbidden(
            "Cannot accept offer for another rider".to_string(),
        ));
    }
    let order_id = dispatch::accept_offer(&state, offer_id, user.user_id).await?;
    Ok(Json(AcceptOfferResponse {
        order_id,
        status: "READY".to_string(),
    }))
}

pub async fn accept_offer(
    State(state): State<AppState>,
    user: AuthUser,
    Path(offer_id): Path<Uuid>,
) -> AppResult<Json<AcceptOfferResponse>> {
    user.require_role(&[Role::Rider])?;
    let order_id = dispatch::accept_offer(&state, offer_id, user.user_id).await?;
    Ok(Json(AcceptOfferResponse {
        order_id,
        status: "READY".to_string(),
    }))
}
