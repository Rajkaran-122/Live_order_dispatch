use axum::{
    body::Body,
    extract::{Request, State},
    http::{header::HeaderName, HeaderValue},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::any::Any;
use uuid::Uuid;

use crate::{error::AppError, state::AppState};

pub async fn observe(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    state.metrics.inc_requests();
    let req_id = Uuid::new_v4().to_string();
    let method = req.method().clone();
    let path = req.uri().path().to_string();

    let mut resp = next.run(req).await;
    if let Ok(val) = HeaderValue::from_str(&req_id) {
        resp.headers_mut()
            .insert(HeaderName::from_static("x-request-id"), val);
    }
    tracing::info!(request_id = %req_id, method = %method, path = %path, status = %resp.status().as_u16(), "HTTP request");
    resp
}

pub async fn rate_limit(
    State(state): State<AppState>,
    req: Request<Body>,
    next: Next,
) -> Result<Response, AppError> {
    let key = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("global");

    let limit = state.settings.rate_limit_requests_per_min;
    if let Ok((allowed, remaining, retry_after)) = state.redis.check_rate_limit(key, limit, 60).await
    {
        if !allowed {
            return Err(AppError::RateLimited {
                retry_after_secs: retry_after,
            });
        }
        let mut resp = next.run(req).await;
        if let Ok(v) = HeaderValue::from_str(&limit.to_string()) {
            resp.headers_mut()
                .insert(HeaderName::from_static("x-ratelimit-limit"), v);
        }
        if let Ok(v) = HeaderValue::from_str(&remaining.to_string()) {
            resp.headers_mut()
                .insert(HeaderName::from_static("x-ratelimit-remaining"), v);
        }
        return Ok(resp);
    }

    Ok(next.run(req).await)
}

pub fn on_panic(_err: Box<dyn Any + Send + 'static>) -> Response {
    AppError::Internal("Unhandled server panic".to_string()).into_response()
}
