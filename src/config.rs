use std::env;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerRole {
    All,
    Api,
    Worker,
}

impl ServerRole {
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "api" => Self::Api,
            "worker" => Self::Worker,
            _ => Self::All,
        }
    }

    pub fn serves_api(&self) -> bool {
        matches!(self, Self::All | Self::Api)
    }

    pub fn runs_workers(&self) -> bool {
        matches!(self, Self::All | Self::Worker)
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub server_host: String,
    pub server_port: u16,
    pub server_role: ServerRole,
    pub body_limit_bytes: usize,
    pub request_timeout_secs: u64,
    pub database_url: String,
    pub database_max_connections: u32,
    pub redis_url: String,
    pub jwt_secret: String,
    pub jwt_expiry_secs: i64,
    pub payment_webhook_secret: String,
    pub payment_timestamp_tolerance_secs: i64,
    pub dispatch_offer_ttl_secs: i64,
    pub dispatch_retry_interval_secs: i64,
    pub dispatch_search_radius_km: f64,
    pub rider_offline_threshold_secs: i64,
    pub default_rider_capacity: i32,
    pub rate_limit_requests_per_min: u64,
    pub llm_api_key: Option<String>,
    pub llm_api_url: String,
    pub llm_model: String,
    pub eval_enabled: bool,
    pub auto_accept_paid_orders: bool,
}

impl Settings {
    pub fn from_env() -> Self {
        Self {
            server_host: env_or("SERVER_HOST", "0.0.0.0"),
            server_port: env::var("PORT")
                .ok()
                .or_else(|| env::var("SERVER_PORT").ok())
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(8080),
            server_role: ServerRole::from_str(&env_or("SERVER_ROLE", "all")),
            body_limit_bytes: env_parse("BODY_LIMIT_BYTES", 1_048_576),
            request_timeout_secs: env_parse("REQUEST_TIMEOUT_SECS", 30),
            database_url: env_or(
                "DATABASE_URL",
                "postgres://dispatchflow:dispatchflow@localhost:5432/dispatchflow",
            ),
            database_max_connections: env_parse("DATABASE_MAX_CONNECTIONS", 30),
            redis_url: env_or("REDIS_URL", "redis://localhost:6379"),
            jwt_secret: env_or(
                "JWT_SECRET",
                "change-me-in-production-use-at-least-32-chars",
            ),
            jwt_expiry_secs: env_parse("JWT_EXPIRY_SECS", 86400),
            payment_webhook_secret: env_or("PAYMENT_WEBHOOK_SECRET", "whsec_aiopen_r2_test"),
            payment_timestamp_tolerance_secs: env_parse("PAYMENT_TIMESTAMP_TOLERANCE_SECS", 300),
            dispatch_offer_ttl_secs: env_parse("DISPATCH_OFFER_TTL_SECS", 30),
            dispatch_retry_interval_secs: env_parse("DISPATCH_RETRY_INTERVAL_SECS", 10),
            dispatch_search_radius_km: env_parse("DISPATCH_SEARCH_RADIUS_KM", 5.0),
            rider_offline_threshold_secs: env_parse("RIDER_OFFLINE_THRESHOLD_SECS", 60),
            default_rider_capacity: env_parse("DEFAULT_RIDER_CAPACITY", 2),
            rate_limit_requests_per_min: env_parse("RATE_LIMIT_REQUESTS_PER_MIN", 600),
            llm_api_key: env::var("LLM_API_KEY")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            llm_api_url: env_or("LLM_API_URL", "https://api.openai.com/v1/chat/completions"),
            llm_model: env_or("LLM_MODEL", "gpt-4o-mini"),
            eval_enabled: env_parse("EVAL_ENABLED", true),
            auto_accept_paid_orders: env_parse("AUTO_ACCEPT_PAID_ORDERS", false),
        }
    }
}

fn env_or(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_parse<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|v| v.parse::<T>().ok())
        .unwrap_or(default)
}
