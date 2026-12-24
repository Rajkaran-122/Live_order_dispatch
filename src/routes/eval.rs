use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    auth::{create_token, hash_password},
    error::{AppError, AppResult},
    state::AppState,
    types::{LatLng, Role},
};

#[derive(Deserialize, ToSchema)]
pub struct CreateActorsRequest {
    pub customers: usize,
    pub restaurants: usize,
    pub riders: usize,
    #[serde(default)]
    pub near: Option<LatLng>,
    #[serde(default)]
    pub rider_capacity: Option<i32>,
}

#[derive(Serialize, ToSchema)]
pub struct ActorToken {
    pub id: Uuid,
    pub token: String,
}

#[derive(Serialize, ToSchema)]
pub struct RiderActorToken {
    pub id: Uuid,
    pub token: String,
    pub capacity: i32,
}

#[derive(Serialize, ToSchema)]
pub struct CreateActorsResponse {
    pub riders: Vec<RiderActorToken>,
    pub restaurants: Vec<ActorToken>,
    pub customers: Vec<ActorToken>,
}

#[utoipa::path(
    post,
    path = "/api/eval/actors",
    request_body = CreateActorsRequest,
    responses((status = 201, body = CreateActorsResponse))
)]
pub async fn create_actors(
    State(state): State<AppState>,
    Json(req): Json<CreateActorsRequest>,
) -> AppResult<(StatusCode, Json<CreateActorsResponse>)> {
    let base = req.near.unwrap_or(LatLng {
        lat: 12.9716,
        lng: 77.5946,
    });
    if !base.is_valid() {
        return Err(AppError::Validation("Invalid near coordinates".to_string()));
    }
    let capacity = req
        .rider_capacity
        .unwrap_or(state.settings.default_rider_capacity)
        .clamp(1, 10);

    let hash = hash_password("eval-password-123")?;
    let mut tx = state.db.begin().await?;

    let mut customers = Vec::with_capacity(req.customers);
    for i in 0..req.customers {
        let email = format!("eval-cust-{}-{}@dispatchflow.local", Uuid::new_v4(), i);
        let row = sqlx::query(
            "INSERT INTO users (email, password_hash, role, full_name) VALUES ($1, $2, 'customer', $3) RETURNING id",
        )
        .bind(&email)
        .bind(&hash)
        .bind(format!("Eval Customer {i}"))
        .fetch_one(&mut *tx)
        .await?;
        let id: Uuid = row.get("id");
        let token = create_token(
            id,
            Role::Customer,
            &email,
            &state.settings.jwt_secret,
            state.settings.jwt_expiry_secs,
        )?;
        customers.push(ActorToken { id, token });
    }

    let mut restaurants = Vec::with_capacity(req.restaurants);
    for i in 0..req.restaurants {
        let email = format!("eval-rest-{}-{}@dispatchflow.local", Uuid::new_v4(), i);
        let urow = sqlx::query(
            "INSERT INTO users (email, password_hash, role, full_name) VALUES ($1, $2, 'restaurant', $3) RETURNING id",
        )
        .bind(&email)
        .bind(&hash)
        .bind(format!("Eval Restaurant {i}"))
        .fetch_one(&mut *tx)
        .await?;
        let owner_id: Uuid = urow.get("id");
        let lat = base.lat + ((i as f64) - (req.restaurants as f64 / 2.0)) * 0.002;
        let lng = base.lng + ((i as f64) - (req.restaurants as f64 / 2.0)) * 0.002;
        let rrow = sqlx::query(
            "INSERT INTO restaurants (owner_id, name, lat, lng) VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(owner_id)
        .bind(format!("Eval Kitchen {i}"))
        .bind(lat)
        .bind(lng)
        .fetch_one(&mut *tx)
        .await?;
        let rest_id: Uuid = rrow.get("id");
        let token = create_token(
            owner_id,
            Role::Restaurant,
            &email,
            &state.settings.jwt_secret,
            state.settings.jwt_expiry_secs,
        )?;
        restaurants.push(ActorToken { id: rest_id, token });
    }

    let mut riders = Vec::with_capacity(req.riders);
    let mut geo_updates = Vec::with_capacity(req.riders);
    for i in 0..req.riders {
        let email = format!("eval-rider-{}-{}@dispatchflow.local", Uuid::new_v4(), i);
        let urow = sqlx::query(
            "INSERT INTO users (email, password_hash, role, full_name) VALUES ($1, $2, 'rider', $3) RETURNING id",
        )
        .bind(&email)
        .bind(&hash)
        .bind(format!("Eval Rider {i}"))
        .fetch_one(&mut *tx)
        .await?;
        let user_id: Uuid = urow.get("id");
        let lat = base.lat + ((i % 10) as f64 - 5.0) * 0.0015;
        let lng = base.lng + ((i / 10) as f64 - 5.0) * 0.0015;
        let rrow = sqlx::query(
            "INSERT INTO riders (user_id, capacity, is_online, lat, lng, last_seen_at) VALUES ($1, $2, TRUE, $3, $4, NOW()) RETURNING id",
        )
        .bind(user_id)
        .bind(capacity)
        .bind(lat)
        .bind(lng)
        .fetch_one(&mut *tx)
        .await?;
        let rider_id: Uuid = rrow.get("id");
        let token = create_token(
            user_id,
            Role::Rider,
            &email,
            &state.settings.jwt_secret,
            state.settings.jwt_expiry_secs,
        )?;
        riders.push(RiderActorToken {
            id: rider_id,
            token,
            capacity,
        });
        geo_updates.push((rider_id, lat, lng));
    }

    tx.commit().await?;

    for (rider_id, lat, lng) in geo_updates {
        let _ = state
            .redis
            .upsert_rider_location(
                rider_id,
                lat,
                lng,
                state.settings.rider_offline_threshold_secs,
            )
            .await;
    }

    Ok((
        StatusCode::CREATED,
        Json(CreateActorsResponse {
            riders,
            restaurants,
            customers,
        }),
    ))
}
