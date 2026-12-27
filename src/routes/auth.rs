use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    auth::{create_token, hash_password, verify_password, AuthUser},
    error::{AppError, AppResult},
    state::AppState,
    types::Role,
};

#[derive(Deserialize, ToSchema)]
pub struct RegisterRequest {
    pub email: String,
    pub password: String,
    pub full_name: String,
    pub role: Role,
}

#[derive(Deserialize, ToSchema)]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
}

#[derive(Serialize, ToSchema)]
pub struct AuthResponse {
    pub token: String,
    pub user_id: Uuid,
    pub role: Role,
    pub email: String,
}

#[derive(Serialize, ToSchema)]
pub struct MeResponse {
    pub user_id: Uuid,
    pub role: Role,
    pub email: String,
}

#[utoipa::path(
    post,
    path = "/api/auth/register",
    request_body = RegisterRequest,
    responses((status = 201, body = AuthResponse))
)]
pub async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> AppResult<(StatusCode, Json<AuthResponse>)> {
    if req.role == Role::Admin {
        return Err(AppError::Forbidden(
            "Public admin registration is not permitted".to_string(),
        ));
    }
    if !req.email.contains('@') || req.password.len() < 6 || req.full_name.trim().is_empty() {
        return Err(AppError::Validation(
            "Valid email, password (>= 6 chars), and full_name are required".to_string(),
        ));
    }

    let hash = hash_password(&req.password)?;
    let mut tx = state.db.begin().await?;

    let row = sqlx::query(
        r#"
        INSERT INTO users (email, password_hash, role, full_name)
        VALUES ($1, $2, $3, $4)
        RETURNING id
        "#,
    )
    .bind(req.email.trim().to_lowercase())
    .bind(hash)
    .bind(req.role.as_str())
    .bind(req.full_name.trim())
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if let sqlx::Error::Database(db_err) = &e {
            if db_err.is_unique_violation() {
                return AppError::Conflict("Email already registered".to_string());
            }
        }
        AppError::Database(e)
    })?;

    let user_id: Uuid = row.get("id");

    if req.role == Role::Rider {
        sqlx::query("INSERT INTO riders (user_id, capacity) VALUES ($1, $2)")
            .bind(user_id)
            .bind(state.settings.default_rider_capacity)
            .execute(&mut *tx)
            .await?;
    } else if req.role == Role::Restaurant {
        sqlx::query("INSERT INTO restaurants (owner_id, name, lat, lng) VALUES ($1, $2, $3, $4)")
            .bind(user_id)
            .bind(format!("{}'s Kitchen", req.full_name.trim()))
            .bind(12.9716)
            .bind(77.5946)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;

    let token = create_token(
        user_id,
        req.role,
        &req.email,
        &state.settings.jwt_secret,
        state.settings.jwt_expiry_secs,
    )?;

    Ok((
        StatusCode::CREATED,
        Json(AuthResponse {
            token,
            user_id,
            role: req.role,
            email: req.email,
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/auth/login",
    request_body = LoginRequest,
    responses((status = 200, body = AuthResponse))
)]
pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    let row = sqlx::query("SELECT id, password_hash, role, email FROM users WHERE email = $1")
        .bind(req.email.trim().to_lowercase())
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::Unauthorized("Invalid credentials".to_string()))?;

    let hash: String = row.get("password_hash");
    if !verify_password(&req.password, &hash)? {
        return Err(AppError::Unauthorized("Invalid credentials".to_string()));
    }

    let user_id: Uuid = row.get("id");
    let role_str: String = row.get("role");
    let role = Role::from_str(&role_str)
        .ok_or_else(|| AppError::Internal("Unknown user role".to_string()))?;
    let email: String = row.get("email");

    let token = create_token(
        user_id,
        role,
        &email,
        &state.settings.jwt_secret,
        state.settings.jwt_expiry_secs,
    )?;

    Ok(Json(AuthResponse {
        token,
        user_id,
        role,
        email,
    }))
}

#[utoipa::path(
    get,
    path = "/api/auth/me",
    responses((status = 200, body = MeResponse))
)]
pub async fn me(user: AuthUser) -> Json<MeResponse> {
    Json(MeResponse {
        user_id: user.user_id,
        role: user.role,
        email: user.email,
    })
}
