use anyhow::Context;
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;
use tokio::sync::broadcast;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use dispatchflow::{
    config::Settings,
    redis_store::RedisStore,
    routes::build_router,
    state::{AppState, Metrics},
    workers,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "dispatchflow=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer().json())
        .init();

    let settings = Arc::new(Settings::from_env());

    let mut db_opt = None;
    for attempt in 1..=5 {
        match PgPoolOptions::new()
            .max_connections(settings.database_max_connections)
            .connect(&settings.database_url)
            .await
        {
            Ok(pool) => {
                db_opt = Some(pool);
                break;
            }
            Err(e) if attempt < 5 => {
                tracing::warn!(attempt, error = %e, "Postgres not ready, retrying in 2s...");
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            Err(e) => return Err(e.into()),
        }
    }
    let db = db_opt.expect("Postgres pool initialized");

    sqlx::migrate!("./migrations").run(&db).await?;

    let redis = RedisStore::connect(settings.redis_url.trim())
        .await
        .context("REDIS_URL must be a reachable redis:// or rediss:// connection URL")?;
    let (tracking_tx, _) = broadcast::channel(4096);

    let state = AppState {
        db,
        redis,
        settings: settings.clone(),
        tracking_tx,
        metrics: Arc::new(Metrics::default()),
    };

    if settings.server_role.runs_workers() {
        workers::spawn_all(state.clone());
    }

    let addr = format!("{}:{}", settings.server_host, settings.server_port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(address = %addr, role = ?settings.server_role, "DispatchFlow listening");

    let app = build_router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("Shutdown signal received, draining connections");
        })
        .await?;

    Ok(())
}
