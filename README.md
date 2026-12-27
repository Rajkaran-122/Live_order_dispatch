# DispatchFlow

**Author:** Rajkaran Yadav ([@Rajkaran-122](https://github.com/Rajkaran-122))  
**Challenge:** India AI Open Round 2 — Tomato Live

DispatchFlow is a distributed food delivery dispatch, live tracking, and AI support backend built with **Rust**, **Axum**, **PostgreSQL (`sqlx`)**, and **Redis**.

---

## Live Demo and API Documentation

- **API Base URL (local):** `http://localhost:8080`
- **Interactive Swagger UI:** `http://localhost:8080/docs`
- **OpenAPI JSON Spec:** `http://localhost:8080/openapi.json`
- **Prometheus Metrics:** `http://localhost:8080/metrics`
- **Health Probes:** `GET /health/live` and `GET /health/ready`

*(No public staging URL is configured in this repository; run locally via Docker Compose or Cargo.)*

---

## Architecture Diagram

```mermaid
flowchart LR
    classDef client fill:#e3f2fd,stroke:#1565c0,color:#0d47a1
    classDef api fill:#e8f5e9,stroke:#2e7d32,color:#1b5e20
    classDef worker fill:#fff3e0,stroke:#ef6c00,color:#e65100
    classDef storage fill:#f3e5f5,stroke:#6a1b9a,color:#4a148c
    classDef ext fill:#eceff1,stroke:#455a64,color:#263238

    C["Clients<br/>Customer · Restaurant · Rider · Admin"]:::client
    API["Axum API Gateway<br/>JWT Auth · Rate Limit · Validation"]:::api
    PG[("PostgreSQL<br/>Orders · Offers · Riders · Payments")]:::storage
    R[("Redis<br/>GEO · Dispatch Stream · Rate Limit")]:::storage
    RELAY["Relay Worker<br/>relay::run_relay"]:::worker
    CONS["Dispatch Consumer<br/>consumer::run_consumer"]:::worker
    PRES["Presence Sweeper<br/>presence::run_presence_sweeper"]:::worker
    HUB["Tracking Hub<br/>broadcast::Sender"]:::api
    LLM["LLM API<br/>OpenAI-Compatible"]:::ext

    C -->|HTTPS / JSON| API
    API -->|Transactions & Outbox| PG
    API -->|GEOADD / Lua Rate Limit| R
    API -->|Tool-Calling Support| LLM
    API -->|Publish Events| HUB
    HUB -->|SSE /api/orders/:id/track| C

    RELAY -->|Poll next_dispatch_at| PG
    RELAY -->|XADD dispatch:stream| R
    R -->|XREADGROUP| CONS
    CONS -->|FOR UPDATE SKIP LOCKED| PG
    CONS -->|GEOSEARCH| R
    PRES -->|Expire > 60s| PG
    PRES -->|ZREM riders:geo| R
```

---

## Key Engineering Guarantees

- **Zero Duplicate Rider Assignments:** Enforced by `idx_offers_one_pending_per_order` partial unique index, `FOR UPDATE SKIP LOCKED` in `core::dispatch::dispatch_order`, and `FOR UPDATE` row locks in `core::dispatch::accept_offer`.
- **Atomic Capacity Enforcement:** `riders.active_orders_count` is incremented with `WHERE active_orders_count < capacity` and guarded by `CHECK (active_orders_count >= 0 AND active_orders_count <= capacity)`.
- **Consistent Lock Ordering:** All multi-table transactions lock `orders` → `dispatch_offers` → `riders` to prevent deadlocks.
- **Worker Crash Recovery:** `orders.next_dispatch_at` acts as a transactional outbox; if a consumer crashes before `XACK`, the order becomes due again in 10 seconds.
- **Payment Replay Protection:** HMAC-SHA256 constant-time verification (`subtle::ConstantTimeEq`), timestamp freshness window, and `payment_events.event_id` uniqueness.

---

## Mandatory and Bonus Feature Checklist

| Requirement | Status | Implementation |
|---|---|---|
| JWT auth, 4 roles, validation, error envelope | Implemented | `src/auth.rs`, `src/error.rs`, `src/routes/auth.rs` |
| Transactional order state machine & idempotency | Implemented | `src/types.rs`, `src/routes/orders.rs`, `migrations/001_initial_schema.sql` |
| Redis GEO ingestion & 60s offline detection | Implemented | `src/redis_store.rs`, `src/routes/riders.rs`, `src/workers/presence.rs` |
| Durable async dispatch, 30s offer TTL, capacity | Implemented | `src/core/dispatch.rs`, `src/workers/relay.rs`, `src/workers/consumer.rs` |
| SSE tracking with dynamic ETA | Implemented | `src/routes/tracking.rs`, `src/core/eta.rs` |
| HMAC-SHA256 payment webhook & replay protection | Implemented | `src/routes/payments.rs` |
| Real LLM tool calling & delay classification | Implemented | `src/core/support.rs`, `src/core/delay.rs` |
| **Bonus:** Two-order route batching | Implemented | `core::eta::plan_route`, `GET /api/orders/{id}/route` |
| **Bonus:** Surge-aware rider assignment | Implemented | `core::scoring::score_rider`, `POST /api/admin/surge` |
| **Bonus:** Distributed Redis rate limiting | Implemented | `RedisStore::check_rate_limit`, `routes::middleware::rate_limit` |
| **Eval Hook:** Actor provisioning | Implemented | `POST /api/eval/actors` (`src/routes/eval.rs`) |
| **Simulator:** 300 orders / 100 riders / 120s | Implemented | `src/bin/simulator.rs` |

---

## Technology Stack

- **Language & Runtime:** Rust (2021 edition), Tokio
- **Web Framework:** Axum 0.8, Tower / Tower-HTTP
- **Database:** PostgreSQL 16 via `sqlx` 0.8 (async, migrations)
- **Cache & Streams:** Redis 7 via `redis` 0.27 (`GEOADD`, `GEOSEARCH`, `XADD`, `XREADGROUP`, Lua scripts)
- **Security:** `jsonwebtoken`, `argon2`, `hmac`, `sha2`, `subtle`
- **API Docs & Observability:** `utoipa`, `utoipa-swagger-ui`, `tracing` (JSON), Prometheus `/metrics`

---

## Local Setup

### Option 1: Docker Compose (Recommended)

```sh
docker compose up -d --build
```

### Option 2: Native Cargo

1. Start PostgreSQL 16 and Redis 7.
2. Copy `.env.example` to `.env` and adjust `DATABASE_URL` and `REDIS_URL`.
3. Run the server (migrations execute automatically on startup):

```sh
cargo run --release
```

---

## Environment Variables

See [`.env.example`](.env.example) for all defaults:

| Variable | Description | Default |
|---|---|---|
| `SERVER_HOST` / `SERVER_PORT` | Bind address and port | `0.0.0.0` / `8080` |
| `SERVER_ROLE` | Process role: `all`, `api`, or `worker` | `all` |
| `DATABASE_URL` | PostgreSQL connection string | `postgres://dispatchflow:dispatchflow@localhost:5432/dispatchflow` |
| `REDIS_URL` | Redis connection string | `redis://localhost:6379` |
| `JWT_SECRET` | HS256 signing secret | `change-me-in-production-use-at-least-32-chars` |
| `PAYMENT_WEBHOOK_SECRET` | HMAC-SHA256 webhook secret | `whsec_dispatchflow_dev_secret` |
| `DISPATCH_OFFER_TTL_SECS` | Offer expiry window | `30` |
| `RIDER_OFFLINE_THRESHOLD_SECS` | Heartbeat timeout | `60` |
| `RATE_LIMIT_REQUESTS_PER_MIN` | Per-IP rate limit | `120` |
| `LLM_API_KEY` | Optional OpenAI-compatible API key | *(empty — uses deterministic fallback)* |

---

## Test Accounts and API Examples

Provision test actors via the evaluation hook (`EVAL_ENABLED=true`):

```sh
curl -X POST http://localhost:8080/api/eval/actors \
  -H "Content-Type: application/json" \
  -d '{"customers": 1, "restaurants": 1, "riders": 1}'
```

Create an idempotent order:

```sh
curl -X POST http://localhost:8080/api/orders \
  -H "Authorization: Bearer <CUSTOMER_TOKEN>" \
  -H "Idempotency-Key: order-001" \
  -H "Content-Type: application/json" \
  -d '{"restaurant_id":"<RESTAURANT_ID>","items":[{"name":"Biryani","quantity":1,"price_cents":25000}],"delivery_lat":12.975,"delivery_lng":77.598}'
```

---

## Concurrency Safety Explanation

See [ARCHITECTURE.md](ARCHITECTURE.md) for full details. In summary, DispatchFlow prevents race conditions and deadlocks by:
1. Using `FOR UPDATE SKIP LOCKED` when leasing outbox orders in `workers/relay.rs` and `core/dispatch.rs`.
2. Enforcing strict lock ordering (`orders` → `dispatch_offers` → `riders`) in `core::dispatch::accept_offer`.
3. Backing capacity limits with both SQL predicates (`WHERE active_orders_count < capacity`) and PostgreSQL `CHECK` constraints.

---

## Actual Benchmark Results

*Not executed in the current build environment because `rustc`, `cargo`, `docker`, PostgreSQL, and Redis are not installed on the host machine. Run `cargo run --release --bin simulator` against a running instance to collect live 300-order / 100-rider benchmark metrics.*

---

## Testing Instructions

```sh
# Unit & domain logic tests
cargo test --all-targets

# Load simulator (300 orders, 100 moving riders, 120 seconds)
cargo run --release --bin simulator
```

---

## Deployment Instructions

1. Build and push the container using [`Dockerfile`](Dockerfile).
2. Deploy with PostgreSQL 16+ and Redis 7+ (e.g., via [`docker-compose.yml`](docker-compose.yml) or Kubernetes).
3. For Render, create a Blueprint from [`render.yaml`](render.yaml), or connect the web service to PostgreSQL and Key Value in the same region. Use `SERVER_ROLE=all` on one instance so worker events reach the in-process SSE gateway.
4. Set `DATABASE_URL` to the PostgreSQL internal connection URL and `REDIS_URL` to the Key Value internal connection URL (for example, `redis://red-abc123:6379`). The Blueprint provides these values automatically for new linked services. For an external Redis service, use its Redis TCP/TLS URL (`rediss://`), not an HTTPS REST API URL, instance ID, or CLI command. Do not include surrounding quotation marks or commit real connection strings.
5. Verify `/health/ready` and `/docs` on the deployed service. If startup fails with `Redis URL did not parse`, check the API service's `REDIS_URL` in the Render Environment settings and redeploy.

---

## Architectural Trade-offs

- **PostgreSQL Outbox + Redis Streams vs. In-Memory Queue:** Trades ~200ms relay polling latency for durability across worker crashes and Redis restarts.
- **Haversine ETA vs. External Routing APIs:** Eliminates external API latency and rate limits while providing deterministic sub-millisecond ETA updates.

---

## AI Usage Disclosure

See [AI_USAGE.md](AI_USAGE.md).

---

## License and Required Attribution

MIT License. Developed by **Rajkaran Yadav** (`Rajkaran-122`).
