use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::{config::Settings, redis_store::RedisStore};

#[derive(Clone)]
pub struct AppState {
    pub db: sqlx::PgPool,
    pub redis: RedisStore,
    pub settings: Arc<Settings>,
    pub tracking_tx: broadcast::Sender<TrackingBroadcast>,
    pub metrics: Arc<Metrics>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct TrackingBroadcast {
    pub order_id: Uuid,
    pub event_type: String,
    pub status: String,
    pub rider_lat: Option<f64>,
    pub rider_lng: Option<f64>,
    pub eta_seconds: Option<i64>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

#[derive(Default)]
pub struct Metrics {
    pub http_requests_total: AtomicU64,
    pub orders_created_total: AtomicU64,
    pub dispatch_offers_total: AtomicU64,
    pub dispatch_accepts_total: AtomicU64,
    pub dispatch_expiries_total: AtomicU64,
    pub payment_webhooks_total: AtomicU64,
}

impl Metrics {
    pub fn inc_requests(&self) {
        self.http_requests_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_orders(&self) {
        self.orders_created_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_offers(&self) {
        self.dispatch_offers_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_accepts(&self) {
        self.dispatch_accepts_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_expiries(&self) {
        self.dispatch_expiries_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_payments(&self) {
        self.payment_webhooks_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn render_prometheus(&self) -> String {
        format!(
            concat!(
                "# TYPE dispatchflow_http_requests_total counter\n",
                "dispatchflow_http_requests_total {}\n",
                "# TYPE dispatchflow_orders_created_total counter\n",
                "dispatchflow_orders_created_total {}\n",
                "# TYPE dispatchflow_dispatch_offers_total counter\n",
                "dispatchflow_dispatch_offers_total {}\n",
                "# TYPE dispatchflow_dispatch_accepts_total counter\n",
                "dispatchflow_dispatch_accepts_total {}\n",
                "# TYPE dispatchflow_dispatch_expiries_total counter\n",
                "dispatchflow_dispatch_expiries_total {}\n",
                "# TYPE dispatchflow_payment_webhooks_total counter\n",
                "dispatchflow_payment_webhooks_total {}\n",
            ),
            self.http_requests_total.load(Ordering::Relaxed),
            self.orders_created_total.load(Ordering::Relaxed),
            self.dispatch_offers_total.load(Ordering::Relaxed),
            self.dispatch_accepts_total.load(Ordering::Relaxed),
            self.dispatch_expiries_total.load(Ordering::Relaxed),
            self.payment_webhooks_total.load(Ordering::Relaxed),
        )
    }
}
