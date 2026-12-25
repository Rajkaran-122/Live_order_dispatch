use std::sync::Arc;
use dispatchflow::{
    config::Settings,
    redis_store::RedisStore,
    state::{AppState, Metrics},
};
use sqlx::postgres::PgPoolOptions;
use tokio::sync::broadcast;

pub async fn try_build_test_state() -> Option<AppState> {
    let db_url = std::env::var("DATABASE_URL").ok()?;
    let redis_url = std::env::var("REDIS_URL").ok()?;
    let db = PgPoolOptions::new()
        .max_connections(5)
        .connect(&db_url)
        .await
        .ok()?;
    sqlx::migrate!("./migrations").run(&db).await.ok()?;
    let redis = RedisStore::connect(&redis_url).await.ok()?;
    let (tracking_tx, _) = broadcast::channel(256);
    Some(AppState {
        db,
        redis,
        settings: Arc::new(Settings::from_env()),
        tracking_tx,
        metrics: Arc::new(Metrics::default()),
    })
}
