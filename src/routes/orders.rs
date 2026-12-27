use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    core::eta::{plan_route, ActiveDelivery, RouteStop},
    error::{AppError, AppResult},
    state::{AppState, TrackingBroadcast},
    types::{LatLng, OrderItem, OrderStatus, Role},
};

#[derive(Deserialize, ToSchema)]
pub struct CreateOrderRequest {
    pub restaurant_id: Uuid,
    pub items: Vec<OrderItem>,
    pub delivery_lat: f64,
    pub delivery_lng: f64,
}

#[derive(Serialize, ToSchema)]
pub struct OrderResponse {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub restaurant_id: Uuid,
    pub rider_id: Option<Uuid>,
    pub status: String,
    pub payment_status: String,
    pub total: i64,
    pub total_amount_cents: i64,
    pub surge_multiplier: f64,
    pub delivery_lat: f64,
    pub delivery_lng: f64,
    pub created_at: DateTime<Utc>,
}

#[derive(Deserialize, ToSchema)]
pub struct ChangeStatusRequest {
    pub status: OrderStatus,
}

#[derive(Serialize, ToSchema)]
pub struct RestaurantResponse {
    pub id: Uuid,
    pub name: String,
    pub lat: f64,
    pub lng: f64,
    pub is_open: bool,
}

#[utoipa::path(
    post,
    path = "/api/orders",
    request_body = CreateOrderRequest,
    responses((status = 201, body = OrderResponse), (status = 200, body = OrderResponse))
)]
pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Json(req): Json<CreateOrderRequest>,
) -> AppResult<(StatusCode, HeaderMap, Json<OrderResponse>)> {
    user.require_role(&[Role::Customer, Role::Admin])?;

    if req.items.is_empty() {
        return Err(AppError::Validation(
            "Order must contain at least one item".to_string(),
        ));
    }
    let delivery = LatLng {
        lat: req.delivery_lat,
        lng: req.delivery_lng,
    };
    if !delivery.is_valid() {
        return Err(AppError::Validation(
            "Invalid delivery coordinates".to_string(),
        ));
    }

    let total_cents: i64 = req
        .items
        .iter()
        .map(|i| i.price_cents * i.quantity as i64)
        .sum();
    if total_cents <= 0 {
        return Err(AppError::Validation(
            "Total amount must be positive".to_string(),
        ));
    }

    let idempotency_key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let items_json = serde_json::to_value(&req.items)
        .map_err(|e| AppError::Internal(format!("JSON error: {e}")))?;

    use sha2::{Digest, Sha256};
    let payload_hash = {
        let mut hasher = Sha256::new();
        hasher.update(req.restaurant_id.as_bytes());
        hasher.update(items_json.to_string().as_bytes());
        hasher.update(req.delivery_lat.to_bits().to_le_bytes());
        hasher.update(req.delivery_lng.to_bits().to_le_bytes());
        hex::encode(hasher.finalize())
    };

    if let Some(ref key) = idempotency_key {
        let inserted = sqlx::query(
            r#"
            INSERT INTO orders (
                customer_id, restaurant_id, items, total_amount_cents,
                delivery_lat, delivery_lng, idempotency_key, idempotency_payload_hash
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (customer_id, idempotency_key) WHERE idempotency_key IS NOT NULL DO NOTHING
            RETURNING id, customer_id, restaurant_id, rider_id, status, payment_status,
                      total_amount_cents, surge_multiplier, delivery_lat, delivery_lng, created_at
            "#,
        )
        .bind(user.user_id)
        .bind(req.restaurant_id)
        .bind(&items_json)
        .bind(total_cents)
        .bind(req.delivery_lat)
        .bind(req.delivery_lng)
        .bind(key)
        .bind(&payload_hash)
        .fetch_optional(&state.db)
        .await?;

        if let Some(row) = inserted {
            state.metrics.inc_orders();
            return Ok((
                StatusCode::CREATED,
                HeaderMap::new(),
                Json(row_to_order(&row)),
            ));
        }

        let existing = sqlx::query(
            r#"
            SELECT id, customer_id, restaurant_id, rider_id, status, payment_status,
                   total_amount_cents, surge_multiplier, delivery_lat, delivery_lng,
                   created_at, idempotency_payload_hash
            FROM orders
            WHERE customer_id = $1 AND idempotency_key = $2
            "#,
        )
        .bind(user.user_id)
        .bind(key)
        .fetch_one(&state.db)
        .await?;

        let stored_hash: Option<String> = existing.get("idempotency_payload_hash");
        if stored_hash.as_deref() != Some(payload_hash.as_str()) {
            return Err(AppError::Conflict(
                "Idempotency-Key reused with different request payload".to_string(),
            ));
        }

        let mut resp_headers = HeaderMap::new();
        resp_headers.insert("idempotent-replayed", "true".parse().unwrap());
        return Ok((StatusCode::OK, resp_headers, Json(row_to_order(&existing))));
    }

    let row = sqlx::query(
        r#"
        INSERT INTO orders (
            customer_id, restaurant_id, items, total_amount_cents,
            delivery_lat, delivery_lng
        )
        VALUES ($1, $2, $3, $4, $5, $6)
        RETURNING id, customer_id, restaurant_id, rider_id, status, payment_status,
                  total_amount_cents, surge_multiplier, delivery_lat, delivery_lng, created_at
        "#,
    )
    .bind(user.user_id)
    .bind(req.restaurant_id)
    .bind(&items_json)
    .bind(total_cents)
    .bind(req.delivery_lat)
    .bind(req.delivery_lng)
    .fetch_one(&state.db)
    .await?;

    state.metrics.inc_orders();
    Ok((
        StatusCode::CREATED,
        HeaderMap::new(),
        Json(row_to_order(&row)),
    ))
}

#[utoipa::path(
    get,
    path = "/api/orders",
    responses((status = 200, body = Vec<OrderResponse>))
)]
pub async fn list(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<OrderResponse>>> {
    let rows = match user.role {
        Role::Admin => {
            sqlx::query(
                r#"
                SELECT id, customer_id, restaurant_id, rider_id, status, payment_status,
                       total_amount_cents, surge_multiplier, delivery_lat, delivery_lng, created_at
                FROM orders ORDER BY created_at DESC LIMIT 100
                "#,
            )
            .fetch_all(&state.db)
            .await?
        }
        Role::Customer => {
            sqlx::query(
                r#"
                SELECT id, customer_id, restaurant_id, rider_id, status, payment_status,
                       total_amount_cents, surge_multiplier, delivery_lat, delivery_lng, created_at
                FROM orders WHERE customer_id = $1 ORDER BY created_at DESC LIMIT 100
                "#,
            )
            .bind(user.user_id)
            .fetch_all(&state.db)
            .await?
        }
        Role::Restaurant => {
            sqlx::query(
                r#"
                SELECT o.id, o.customer_id, o.restaurant_id, o.rider_id, o.status, o.payment_status,
                       o.total_amount_cents, o.surge_multiplier, o.delivery_lat, o.delivery_lng, o.created_at
                FROM orders o
                JOIN restaurants r ON r.id = o.restaurant_id
                WHERE r.owner_id = $1 ORDER BY o.created_at DESC LIMIT 100
                "#,
            )
            .bind(user.user_id)
            .fetch_all(&state.db)
            .await?
        }
        Role::Rider => {
            sqlx::query(
                r#"
                SELECT o.id, o.customer_id, o.restaurant_id, o.rider_id, o.status, o.payment_status,
                       o.total_amount_cents, o.surge_multiplier, o.delivery_lat, o.delivery_lng, o.created_at
                FROM orders o
                JOIN riders rd ON rd.id = o.rider_id
                WHERE rd.user_id = $1 ORDER BY o.created_at DESC LIMIT 100
                "#,
            )
            .bind(user.user_id)
            .fetch_all(&state.db)
            .await?
        }
    };

    Ok(Json(rows.iter().map(row_to_order).collect()))
}

#[utoipa::path(
    get,
    path = "/api/orders/{id}",
    params(("id" = Uuid, Path, description = "Order ID")),
    responses((status = 200, body = OrderResponse))
)]
pub async fn get(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OrderResponse>> {
    let row = sqlx::query(
        r#"
        SELECT o.id, o.customer_id, o.restaurant_id, o.rider_id, o.status, o.payment_status,
               o.total_amount_cents, o.surge_multiplier, o.delivery_lat, o.delivery_lng, o.created_at,
               r.owner_id AS restaurant_owner_id, rd.user_id AS rider_user_id
        FROM orders o
        JOIN restaurants r ON r.id = o.restaurant_id
        LEFT JOIN riders rd ON rd.id = o.rider_id
        WHERE o.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Order not found".to_string()))?;

    let order = row_to_order(&row);
    let restaurant_owner_id: Uuid = row.get("restaurant_owner_id");
    let rider_user_id: Option<Uuid> = row.get("rider_user_id");
    let authorized = match user.role {
        Role::Admin => true,
        Role::Customer => order.customer_id == user.user_id,
        Role::Restaurant => restaurant_owner_id == user.user_id,
        Role::Rider => rider_user_id == Some(user.user_id),
    };
    if !authorized {
        return Err(AppError::Forbidden(
            "Not authorized to view this order".to_string(),
        ));
    }
    Ok(Json(order))
}

#[utoipa::path(
    patch,
    path = "/api/orders/{id}/status",
    params(("id" = Uuid, Path, description = "Order ID")),
    request_body = ChangeStatusRequest,
    responses((status = 200, body = OrderResponse))
)]
pub async fn change_status(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<ChangeStatusRequest>,
) -> AppResult<Json<OrderResponse>> {
    let mut tx = state.db.begin().await?;

    let row = sqlx::query(
        r#"
        SELECT o.id, o.customer_id, o.restaurant_id, o.rider_id, o.status, o.payment_status,
               o.total_amount_cents, o.surge_multiplier, o.delivery_lat, o.delivery_lng, o.created_at,
               r.owner_id AS restaurant_owner_id, rd.user_id AS rider_user_id
        FROM orders o
        JOIN restaurants r ON r.id = o.restaurant_id
        LEFT JOIN riders rd ON rd.id = o.rider_id
        WHERE o.id = $1
        FOR UPDATE OF o
        "#,
    )
    .bind(id)
    .fetch_optional(&mut *tx)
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
            "Not authorized to modify this order".to_string(),
        ));
    }

    let current_status_str: String = row.get("status");
    let current = OrderStatus::from_str(&current_status_str)
        .ok_or_else(|| AppError::Internal("Invalid stored status".to_string()))?;

    if !current.can_transition(req.status, user.role) {
        return Err(AppError::InvalidTransition(format!(
            "Cannot transition from {} to {} as {}",
            current.as_str(),
            req.status.as_str(),
            user.role.as_str()
        )));
    }

    let payment_status: String = row.get("payment_status");
    if req.status == OrderStatus::Accepted && payment_status != "PAID" {
        return Err(AppError::InvalidTransition(
            "Order must be PAID before transitioning to ACCEPTED".to_string(),
        ));
    }

    let next_dispatch_at: Option<DateTime<Utc>> = if req.status == OrderStatus::Ready {
        Some(Utc::now())
    } else {
        None
    };

    let updated = sqlx::query(
        r#"
        UPDATE orders
        SET status = $1,
            next_dispatch_at = COALESCE($2, next_dispatch_at),
            updated_at = NOW()
        WHERE id = $3
        RETURNING id, customer_id, restaurant_id, rider_id, status, payment_status,
                  total_amount_cents, surge_multiplier, delivery_lat, delivery_lng, created_at
        "#,
    )
    .bind(req.status.as_str())
    .bind(next_dispatch_at)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;

    // Decrement rider active_orders_count on terminal delivery/cancellation
    if matches!(req.status, OrderStatus::Delivered | OrderStatus::Cancelled) {
        if let Some(rider_id) = row.get::<Option<Uuid>, _>("rider_id") {
            sqlx::query(
                "UPDATE riders SET active_orders_count = GREATEST(0, active_orders_count - 1) WHERE id = $1",
            )
            .bind(rider_id)
            .execute(&mut *tx)
            .await?;
        }
    }

    sqlx::query(
        "INSERT INTO order_events (order_id, actor_id, from_status, to_status) VALUES ($1, $2, $3, $4)",
    )
    .bind(id)
    .bind(user.user_id)
    .bind(current.as_str())
    .bind(req.status.as_str())
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    let _ = state.tracking_tx.send(TrackingBroadcast {
        order_id: id,
        event_type: "status_changed".to_string(),
        status: req.status.as_str().to_string(),
        rider_lat: None,
        rider_lng: None,
        eta_seconds: None,
        timestamp: Utc::now(),
    });

    Ok(Json(row_to_order(&updated)))
}

#[utoipa::path(
    get,
    path = "/api/orders/{id}/route",
    params(("id" = Uuid, Path, description = "Order ID")),
    responses((status = 200, body = Vec<RouteStop>))
)]
pub async fn route(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<Uuid>,
) -> AppResult<Json<Vec<RouteStop>>> {
    let row = sqlx::query(
        r#"
        SELECT o.id, o.status, o.delivery_lat, o.delivery_lng, o.rider_id,
               r.lat AS rest_lat, r.lng AS rest_lng,
               rd.lat AS rider_lat, rd.lng AS rider_lng
        FROM orders o
        JOIN restaurants r ON r.id = o.restaurant_id
        LEFT JOIN riders rd ON rd.id = o.rider_id
        WHERE o.id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("Order not found".to_string()))?;

    let start = LatLng {
        lat: row
            .get::<Option<f64>, _>("rider_lat")
            .unwrap_or_else(|| row.get("rest_lat")),
        lng: row
            .get::<Option<f64>, _>("rider_lng")
            .unwrap_or_else(|| row.get("rest_lng")),
    };
    let status: String = row.get("status");
    let deliveries = vec![ActiveDelivery {
        order_id: id,
        restaurant: LatLng {
            lat: row.get("rest_lat"),
            lng: row.get("rest_lng"),
        },
        dropoff: LatLng {
            lat: row.get("delivery_lat"),
            lng: row.get("delivery_lng"),
        },
        picked_up: status == "PICKED_UP" || status == "DELIVERED",
    }];

    Ok(Json(plan_route(start, &deliveries)))
}

#[utoipa::path(
    get,
    path = "/api/restaurants",
    responses((status = 200, body = Vec<RestaurantResponse>))
)]
pub async fn list_restaurants(
    State(state): State<AppState>,
) -> AppResult<Json<Vec<RestaurantResponse>>> {
    let rows = sqlx::query("SELECT id, name, lat, lng, is_open FROM restaurants ORDER BY name ASC")
        .fetch_all(&state.db)
        .await?;

    Ok(Json(
        rows.into_iter()
            .map(|r| RestaurantResponse {
                id: r.get("id"),
                name: r.get("name"),
                lat: r.get("lat"),
                lng: r.get("lng"),
                is_open: r.get("is_open"),
            })
            .collect(),
    ))
}

fn row_to_order(row: &sqlx::postgres::PgRow) -> OrderResponse {
    let total_amount_cents: i64 = row.get("total_amount_cents");
    OrderResponse {
        id: row.get("id"),
        customer_id: row.get("customer_id"),
        restaurant_id: row.get("restaurant_id"),
        rider_id: row.get("rider_id"),
        status: row.get("status"),
        payment_status: row.get("payment_status"),
        total: total_amount_cents,
        total_amount_cents,
        surge_multiplier: row.get("surge_multiplier"),
        delivery_lat: row.get("delivery_lat"),
        delivery_lng: row.get("delivery_lng"),
        created_at: row.get("created_at"),
    }
}
