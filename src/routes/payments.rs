use axum::{body::Bytes, extract::State, http::HeaderMap, Json};
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use sqlx::Row;
use subtle::ConstantTimeEq;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    error::{AppError, AppResult},
    state::AppState,
};

type HmacSha256 = Hmac<Sha256>;

#[derive(Deserialize, ToSchema)]
pub struct PaymentWebhookData {
    pub order_id: Uuid,
    pub amount: i64,
}

#[derive(Deserialize, ToSchema)]
pub struct PaymentWebhookPayload {
    pub id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub data: PaymentWebhookData,
}

#[derive(Serialize, ToSchema)]
pub struct PaymentWebhookResponse {
    pub processed: bool,
    pub idempotent_replay: bool,
}

#[utoipa::path(
    post,
    path = "/api/payments/webhook",
    request_body = PaymentWebhookPayload,
    responses((status = 200, body = PaymentWebhookResponse))
)]
pub async fn webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Json<PaymentWebhookResponse>> {
    let sig_header = headers
        .get("x-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::Unauthorized("Missing X-Signature header".to_string()))?;

    let mut timestamp_opt: Option<i64> = None;
    let mut v1_opt: Option<&str> = None;
    for part in sig_header.split(',') {
        let part = part.trim();
        if let Some(t) = part.strip_prefix("t=") {
            timestamp_opt = t.parse::<i64>().ok();
        } else if let Some(v1) = part.strip_prefix("v1=") {
            v1_opt = Some(v1);
        }
    }

    let timestamp = timestamp_opt.ok_or_else(|| {
        AppError::Unauthorized("Missing or invalid t= in X-Signature".to_string())
    })?;
    let sig_hex =
        v1_opt.ok_or_else(|| AppError::Unauthorized("Missing v1= in X-Signature".to_string()))?;

    let now_ts = Utc::now().timestamp();
    if (now_ts - timestamp).abs() > state.settings.payment_timestamp_tolerance_secs {
        return Err(AppError::Unauthorized(
            "Stale webhook timestamp".to_string(),
        ));
    }

    let provided_mac = hex::decode(sig_hex)
        .map_err(|_| AppError::Unauthorized("Malformed signature hex".to_string()))?;

    let mut mac = HmacSha256::new_from_slice(state.settings.payment_webhook_secret.as_bytes())
        .map_err(|e| AppError::Internal(format!("HMAC init error: {e}")))?;
    mac.update(format!("{timestamp}.").as_bytes());
    mac.update(&body);
    let expected_mac = mac.finalize().into_bytes();

    if provided_mac.ct_eq(&expected_mac[..]).unwrap_u8() != 1 {
        return Err(AppError::Unauthorized(
            "Invalid webhook signature".to_string(),
        ));
    }

    let payload: PaymentWebhookPayload = serde_json::from_slice(&body)
        .map_err(|e| AppError::Validation(format!("Invalid webhook JSON: {e}")))?;

    let mut tx = state.db.begin().await?;

    let order_row = sqlx::query("SELECT total_amount_cents FROM orders WHERE id = $1 FOR UPDATE")
        .bind(payload.data.order_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Order not found".to_string()))?;

    let expected_amount: i64 = order_row.get("total_amount_cents");
    if payload.data.amount != expected_amount {
        return Err(AppError::Validation(format!(
            "Payment amount mismatch: expected {expected_amount}, got {}",
            payload.data.amount
        )));
    }

    let inserted = sqlx::query(
        r#"
        INSERT INTO payment_events (event_id, order_id, event_type, amount_cents, signature)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (event_id) DO NOTHING
        RETURNING id
        "#,
    )
    .bind(&payload.id)
    .bind(payload.data.order_id)
    .bind(&payload.event_type)
    .bind(payload.data.amount)
    .bind(sig_hex)
    .fetch_optional(&mut *tx)
    .await?;

    if inserted.is_none() {
        tx.commit().await?;
        return Ok(Json(PaymentWebhookResponse {
            processed: false,
            idempotent_replay: true,
        }));
    }

    if payload.event_type == "payment.succeeded" {
        sqlx::query(
            r#"
            UPDATE orders
            SET payment_status = 'PAID',
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(payload.data.order_id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    state.metrics.inc_payments();

    Ok(Json(PaymentWebhookResponse {
        processed: true,
        idempotent_replay: false,
    }))
}
