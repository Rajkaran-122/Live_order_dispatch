use axum::{extract::State, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    core::delay::classify_delay,
    error::{AppError, AppResult},
    state::AppState,
    types::Role,
};

#[derive(Serialize, ToSchema)]
pub struct DelayedOrderReport {
    pub order_id: Uuid,
    pub status: String,
    pub category: String,
    pub severity: String,
    pub explanation: String,
}

#[derive(Deserialize, ToSchema)]
pub struct SurgeRequest {
    pub multiplier: f64,
}

#[utoipa::path(
    get,
    path = "/api/admin/delays",
    responses((status = 200, body = Vec<DelayedOrderReport>))
)]
pub async fn delays(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<DelayedOrderReport>>> {
    user.require_role(&[Role::Admin])?;
    let rows = sqlx::query(
        r#"
        SELECT id, status, rider_id, created_at, updated_at
        FROM orders
        WHERE status NOT IN ('DELIVERED', 'CANCELLED')
        ORDER BY created_at ASC
        LIMIT 200
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    let now = Utc::now();
    let reports = rows
        .into_iter()
        .map(|r| {
            let status: String = r.get("status");
            let has_rider = r.get::<Option<Uuid>, _>("rider_id").is_some();
            let created_at: DateTime<Utc> = r.get("created_at");
            let updated_at: DateTime<Utc> = r.get("updated_at");
            let d = classify_delay(&status, has_rider, created_at, updated_at, now);
            DelayedOrderReport {
                order_id: r.get("id"),
                status,
                category: d.category,
                severity: d.severity,
                explanation: d.explanation,
            }
        })
        .collect();

    Ok(Json(reports))
}

#[utoipa::path(
    post,
    path = "/api/admin/surge",
    request_body = SurgeRequest,
    responses((status = 200))
)]
pub async fn surge(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<SurgeRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_role(&[Role::Admin])?;
    if !req.multiplier.is_finite() || req.multiplier < 1.0 || req.multiplier > 5.0 {
        return Err(AppError::Validation(
            "Surge multiplier must be between 1.0 and 5.0".to_string(),
        ));
    }

    sqlx::query(
        "UPDATE orders SET surge_multiplier = $1 WHERE status IN ('PLACED', 'PAID', 'ACCEPTED', 'PREPARING', 'READY')",
    )
    .bind(req.multiplier)
    .execute(&state.db)
    .await?;

    Ok(Json(
        serde_json::json!({ "surge_multiplier": req.multiplier }),
    ))
}
