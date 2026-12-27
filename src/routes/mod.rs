pub mod admin;
pub mod auth;
pub mod eval;
pub mod health;
pub mod middleware;
pub mod orders;
pub mod payments;
pub mod riders;
pub mod support;
pub mod tracking;

use std::time::Duration;
use axum::{
    http::{header, HeaderName},
    middleware::from_fn_with_state,
    routing::get,
    Json, Router,
};
use tower::ServiceBuilder;
use tower_http::{
    catch_panic::CatchPanicLayer,
    cors::{Any, CorsLayer},
    limit::RequestBodyLimitLayer,
    timeout::TimeoutLayer,
};
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::{error::AppError, state::AppState};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "DispatchFlow API",
        version = "0.1.0",
        description = "Distributed food delivery dispatch, live SSE tracking, and AI support backend"
    ),
    paths(
        health::live,
        health::ready,
        auth::register,
        auth::login,
        auth::me,
        orders::create,
        orders::list,
        orders::get,
        orders::change_status,
        orders::route,
        orders::list_restaurants,
        riders::get_me,
        riders::report_location_by_id,
        riders::list_offers_by_id,
        riders::accept_offer_by_id,
        tracking::track,
        payments::webhook,
        support::ask,
        admin::delays,
        admin::surge,
        eval::create_actors,
    )
)]
pub struct ApiDoc;

pub fn build_router(state: AppState) -> Router {
    let mut api_router = Router::new()
        .route("/", get(|| async { axum::response::Redirect::temporary("/docs") }))
        .route("/health/live", get(health::live))
        .route("/health/ready", get(health::ready))
        .route("/metrics", get(health::metrics));

    if state.settings.server_role.serves_api() {
        api_router = api_router
            .route("/api/auth/register", axum::routing::post(auth::register))
            .route("/api/auth/login", axum::routing::post(auth::login))
            .route("/api/auth/me", get(auth::me))
            .route(
                "/api/orders",
                axum::routing::post(orders::create).get(orders::list),
            )
            .route("/api/orders/{id}", get(orders::get))
            .route(
                "/api/orders/{id}/status",
                axum::routing::post(orders::change_status).patch(orders::change_status),
            )
            .route("/api/orders/{id}/route", get(orders::route))
            .route("/api/restaurants", get(orders::list_restaurants))
            .route("/api/riders/me", get(riders::get_me))
            .route(
                "/api/riders/{id}/location",
                axum::routing::post(riders::report_location_by_id),
            )
            .route(
                "/api/riders/location",
                axum::routing::post(riders::report_location),
            )
            .route(
                "/api/riders/{id}/offers",
                get(riders::list_offers_by_id),
            )
            .route("/api/riders/offers", get(riders::list_offers))
            .route(
                "/api/riders/{id}/offers/{offerId}/accept",
                axum::routing::post(riders::accept_offer_by_id),
            )
            .route(
                "/api/riders/offers/{id}/accept",
                axum::routing::post(riders::accept_offer),
            )
            .route(
                "/api/payments/webhook",
                axum::routing::post(payments::webhook),
            )
            .route("/api/support/ask", axum::routing::post(support::ask))
            .route("/api/admin/delays", get(admin::delays))
            .route("/api/admin/surge", axum::routing::post(admin::surge));

        if state.settings.eval_enabled {
            api_router = api_router.route(
                "/api/eval/actors",
                axum::routing::post(eval::create_actors),
            );
        }
    }

    let timed = api_router.layer(TimeoutLayer::new(Duration::from_secs(
        state.settings.request_timeout_secs,
    )));

    let mut router = timed;
    if state.settings.server_role.serves_api() {
        router = router.route("/api/orders/{id}/track", get(tracking::track));
        let openapi = ApiDoc::openapi();
        let spec = Json(openapi.clone());
        router = router
            .route(
                "/openapi.json",
                get(move || std::future::ready(spec.clone())),
            )
            .merge(SwaggerUi::new("/docs").url("/docs/openapi.json", openapi));
    }

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            HeaderName::from_static("idempotency-key"),
        ])
        .expose_headers([
            header::RETRY_AFTER,
            HeaderName::from_static("x-request-id"),
            HeaderName::from_static("idempotent-replayed"),
            HeaderName::from_static("x-ratelimit-limit"),
            HeaderName::from_static("x-ratelimit-remaining"),
        ]);

    let layers = ServiceBuilder::new()
        .layer(from_fn_with_state(state.clone(), middleware::observe))
        .layer(CatchPanicLayer::custom(middleware::on_panic))
        .layer(cors)
        .layer(RequestBodyLimitLayer::new(state.settings.body_limit_bytes))
        .layer(from_fn_with_state(state.clone(), middleware::rate_limit));

    router
        .method_not_allowed_fallback(async || AppError::MethodNotAllowed)
        .layer(layers)
        .with_state(state)
}
