# DispatchFlow — Tomato Live

[![DispatchFlow CI](https://github.com/Rajkaran-122/Live_order_dispatch/actions/workflows/ci.yml/badge.svg)](https://github.com/Rajkaran-122/Live_order_dispatch/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/Rust-2021-000000?logo=rust)](https://www.rust-lang.org/)
[![Swagger UI](https://img.shields.io/badge/API-Swagger-85EA2D?logo=swagger)](https://live-order-dispatch-api.onrender.com/docs/)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**India AI Open Round 2 · Software Engineer (Backend) · Tomato Live**  
Repository maintainer: [Rajkaran Yadav](https://github.com/Rajkaran-122)

DispatchFlow is a Rust backend for food-order processing, payment verification, asynchronous rider dispatch, real-time tracking, and grounded customer support. It uses PostgreSQL for transactional state and Redis for geospatial lookups, dispatch streams, and rate limiting. A React dashboard is included for local demonstrations; the deployed backend is the evaluation target.

## Live deployment

| Resource | URL |
|---|---|
| **Public backend** | [live-order-dispatch-api.onrender.com](https://live-order-dispatch-api.onrender.com/) |
| **Interactive Swagger UI** | [`/docs/`](https://live-order-dispatch-api.onrender.com/docs/) |
| OpenAPI JSON | [`/openapi.json`](https://live-order-dispatch-api.onrender.com/openapi.json) |
| Liveness | [`/health/live`](https://live-order-dispatch-api.onrender.com/health/live) |
| Readiness (PostgreSQL + Redis) | [`/health/ready`](https://live-order-dispatch-api.onrender.com/health/ready) |
| Prometheus metrics | [`/metrics`](https://live-order-dispatch-api.onrender.com/metrics) |
| Verified CI run | [GitHub Actions — 9 tests passed](https://github.com/Rajkaran-122/Live_order_dispatch/actions/runs/52102666773) |

The Swagger page was confirmed accessible on 27 December 2026. The endpoint links above are provided for independent smoke testing; passing CI is not a substitute for testing the live order workflow and dispatch workload.

## Architecture

```mermaid
flowchart LR
    C["Customer / Restaurant / Rider / Admin"]
    subgraph APP["Render web service — Rust / Axum (SERVER_ROLE=all)"]
        API["REST API<br/>JWT / validation / rate limits"]
        PAY["Payment handler<br/>HMAC + idempotency"]
        RELAY["Outbox relay<br/>200ms polling"]
        WORKER["Dispatch consumer<br/>offers + reservation"]
        PRES["Presence sweeper"]
        HUB["SSE event hub<br/>snapshot + updates"]
        SUP["Support tools<br/>status + delay"]
        API --> PAY
        API --> SUP
        API --> HUB
        WORKER --> HUB
    end
    PG[("PostgreSQL<br/>orders / riders / offers / payments")]
    R[("Redis<br/>GEO / Streams / rate limiting")]
    LLM["Optional OpenAI-compatible LLM"]
    C -->|"HTTPS / JSON"| API
    HUB -->|"SSE status / location / ETA"| C
    API --> PG
    API -->|"GEOADD + rate limit"| R
    PAY --> PG
    SUP --> PG
    SUP --> LLM
    PG -->|"Due READY orders"| RELAY
    RELAY -->|"XADD"| R
    R -->|"XREADGROUP"| WORKER
    WORKER -->|"GEOSEARCH"| R
    WORKER -->|"Transactions + row locks"| PG
    PRES --> PG
    PRES -->|"ZREM offline riders"| R
```

The HTTP handler only marks an order `READY` and schedules it for dispatch. The background relay and consumer handle rider selection independently of the request. API and workers run together in one instance because the tracking broadcast is in-process.

### Order lifecycle

```mermaid
stateDiagram-v2
    [*] --> PLACED: Create order
    PLACED --> ACCEPTED: Restaurant / admin, payment PAID
    ACCEPTED --> READY: Restaurant / admin
    READY --> PICKED_UP: Assigned rider / admin
    PICKED_UP --> DELIVERED: Assigned rider / admin
    PLACED --> CANCELLED: Customer / restaurant / admin
    ACCEPTED --> CANCELLED: Customer / restaurant / admin
    DELIVERED --> [*]
    CANCELLED --> [*]
```

Payment status is separate from order status. A successful signed payment changes `payment_status` from `PENDING` to `PAID`; the restaurant can then accept the order. Amounts are integer minor currency units. The lifecycle above is the canonical database-supported path.

### Concurrency and failure handling

- **Idempotent orders:** a unique index on `(customer_id, idempotency_key)` protects parallel creation; a payload hash detects reuse of the same key with changed content (HTTP 409). Replaying the same request returns HTTP 200 and `idempotent-replayed: true`.
- **Single assignment:** the order row is locked and rechecked before offering or accepting; a partial unique index permits one pending offer per order. Acceptance changes offer status and order assignment in one transaction.
- **Capacity:** an offer reserves capacity atomically, and acceptance converts that reservation into an active order. PostgreSQL enforces `active_orders_count + reserved_orders_count <= capacity`. Delivery releases active capacity.
- **Offer timeout:** the default expiry is 30 seconds. Late acceptance is rejected (409); expiration releases the reservation and the relay schedules another dispatch attempt.
- **Location and liveness:** rider pings update PostgreSQL and Redis GEO with a heartbeat TTL. Riders silent for 60 seconds are marked offline by the presence sweeper and excluded from dispatch.
- **Retryability:** the relay leases due orders using `FOR UPDATE SKIP LOCKED` and sets the next retry time before enqueueing into Redis Streams. The order remains eligible for future retry if enqueue or processing fails. This is at-least-once retry behavior, not exactly-once message delivery.
- **Payment safety:** HMAC-SHA256 verification covers the timestamp and exact raw body. A freshness check, amount comparison, and unique event ID prevent duplicate payment effects.
- **Tracking:** authorized SSE subscriptions get an initial database snapshot and subsequent in-process events; a 15-second keepalive supports long-lived streams. ETA uses Haversine distance and an estimated urban speed, not traffic-aware navigation.

See [ARCHITECTURE.md](ARCHITECTURE.md) for the detailed design and [the SQL schema](migrations/001_initial_schema.sql) for the authoritative constraints.

## Challenge coverage

| Requirement | Implementation | Verification |
|---|---|---|
| M1 — JWT, roles, validation, consistent errors | Argon2, JWT, RBAC, error envelope | Auth unit test passes; endpoint RBAC requires live testing |
| M2 — State machine and idempotency | PostgreSQL state checks, unique keys, payload hash | Transition/payment domain tests pass; concurrent creation not yet measured |
| M3 — Rider location and offline detection | Redis GEO, presence sweeper, 60s threshold | Redis URL parsing tested; live presence behavior not yet measured |
| M4 — Asynchronous dispatch and capacity | Outbox relay, Redis Streams, row locks, reservation counter, 30s TTL | Implemented; dispatch race and load tests pending |
| M5 — Real-time tracking and ETA | Authorized SSE, snapshot, status/location updates, Haversine ETA | ETA/route tests pass; live SSE delivery pending |
| M6 — Signed, idempotent mock payments | Raw-body HMAC, timestamp, event uniqueness | HMAC format and payment gating tests pass; live webhook replay/rejection pending |
| M7 — Grounded AI support | Authorized database tools, delay classification, optional LLM | Delay classifier passes; live LLM/tool-call evaluation pending |
| G1 — Dispatch race integration tests | Concurrency safeguards in source | Dedicated real-database race integration tests still needed |
| G2 — Simulator | 100 moving riders, 300 orders, 120-second rider window | Script included; full workload not yet measured |
| Bonus — Route batching | Greedy multi-stop planning | Route tests pass |
| Bonus — Surge-aware assignment | Distance + load + surge score | Scoring/surge tests pass |
| Bonus — Rate limiting | Redis Lua limiter, authenticated actor keys | Implemented; load behavior not yet measured |

## Technology stack

| Layer | Technology |
|---|---|
| Backend | Rust (2021 edition), Tokio, Axum 0.8, Tower |
| Persistence | PostgreSQL 16, SQLx migrations |
| Geospatial / queue | Redis 7-compatible service, GEO, Streams, Lua |
| Security | JWT (HS256), Argon2, HMAC-SHA256 |
| Realtime | Server-sent events (SSE), Tokio broadcast |
| AI support | OpenAI-compatible chat completions API with tools; deterministic fallback |
| Documentation / operations | Utoipa Swagger UI (vendored assets), JSON logs, Prometheus metrics |
| Optional frontend | React 18, TypeScript, Vite |
| Delivery | Docker, Render, GitHub Actions |

## Repository layout

```text
src/
  auth.rs           JWT, password hashing and auth extractor
  config.rs         Environment-driven configuration
  error.rs          Common application error envelope
  redis_store.rs    GEO, dispatch streams and rate limits
  routes/           REST APIs, evaluation hooks, SSE and health checks
  core/             Dispatch, state machine, ETA, scoring, AI support
  workers/          Relay, stream consumer and presence sweeper
  bin/simulator.rs  Workload simulator
migrations/         PostgreSQL schema and constraints
tests/              Domain, auth, routing, HMAC and Redis URL tests
web/                Optional React/TypeScript frontend
docs/DEPLOYMENT.md  Render deployment guide
ARCHITECTURE.md      System design
AI_USAGE.md          AI assistance disclosure
Dockerfile           Multi-stage backend build
docker-compose.yml   Local PostgreSQL, Redis and API
render.yaml          Render Blueprint
```

## Quick start (local)

### Docker Compose

Requires Docker with Compose v2.

```sh
git clone https://github.com/Rajkaran-122/Live_order_dispatch.git
cd Live_order_dispatch
docker compose up -d --build
curl -f http://localhost:8080/health/ready
```

Browse [http://localhost:8080/docs/](http://localhost:8080/docs/). The Compose file uses `.env.example` for development and overrides the datastore URLs with its internal service names. Do not use those development credentials in a public deployment.

### Native Rust

Install a current stable Rust toolchain, PostgreSQL 16+, and Redis 7+.

```sh
docker compose up -d postgres redis
cp .env.example .env
cargo run --release --bin dispatchflow
```

Database migrations run automatically at startup.

### Optional frontend

Run the API locally on port 8080, then:

```sh
cd web
npm install
npm run dev
```

Open [http://localhost:5173](http://localhost:5173). Vite proxies `/api` and `/health` to the local backend. The frontend is retained in the repository and is not required for the public backend evaluation. Production frontend hosting would need its own API proxy or base URL configuration.

## Configuration

Copy [`.env.example`](.env.example) for native development. Environment variables are resolved by `src/config.rs`; Render's injected `PORT` takes precedence over `SERVER_PORT`.

| Variable | Development default / purpose |
|---|---|
| `SERVER_HOST` | `0.0.0.0` |
| `PORT` / `SERVER_PORT` | Render-injected port / local `8080` |
| `SERVER_ROLE` | `all` — API and background workers |
| `BODY_LIMIT_BYTES` | `1048576` |
| `REQUEST_TIMEOUT_SECS` | `30` (ordinary HTTP routes) |
| `DATABASE_URL` | `postgres://dispatchflow:dispatchflow@localhost:5432/dispatchflow` |
| `DATABASE_MAX_CONNECTIONS` | `30` |
| `REDIS_URL` | `redis://localhost:6379`; `rediss://` supported |
| `JWT_SECRET` | Set a strong randomly generated secret for deployment |
| `JWT_EXPIRY_SECS` | `86400` |
| `PAYMENT_WEBHOOK_SECRET` | `whsec_aiopen_r2_test` (public challenge test value only) |
| `PAYMENT_TIMESTAMP_TOLERANCE_SECS` | `300` |
| `DISPATCH_OFFER_TTL_SECS` | `30` |
| `DISPATCH_RETRY_INTERVAL_SECS` | `10` |
| `DISPATCH_SEARCH_RADIUS_KM` | `5.0` |
| `RIDER_OFFLINE_THRESHOLD_SECS` | `60` |
| `DEFAULT_RIDER_CAPACITY` | `2` |
| `RATE_LIMIT_REQUESTS_PER_MIN` | `600` per authenticated actor (IP fallback) |
| `LLM_API_KEY` | Optional, kept private; deterministic fallback if unset |
| `LLM_API_URL` | `https://api.openai.com/v1/chat/completions` |
| `LLM_MODEL` | `gpt-4o-mini` |
| `EVAL_ENABLED` | `true` for challenge evaluation; disable in production |
| `AUTO_ACCEPT_PAID_ORDERS` | `false`; evaluation flow requires explicit restaurant acceptance |

## API reference

All protected endpoints require `Authorization: Bearer <JWT>`. The mandatory paths below match the evaluation contract; the status route also accepts PATCH for compatibility (the current OpenAPI annotation documents PATCH).

| Method | Endpoint | Access / purpose |
|---|---|---|
| POST | `/api/eval/actors` | Evaluation-only actor provisioning |
| POST | `/api/orders` | Customer/admin; send the `Idempotency-Key` header |
| POST | `/api/orders/{id}/status` | Authorized actor; update lifecycle |
| GET | `/api/orders/{id}` | Authorized order participant |
| POST | `/api/riders/{id}/location` | Rider location ping |
| GET | `/api/riders/{id}/offers` | Rider; pending offers |
| POST | `/api/riders/{id}/offers/{offerId}/accept` | Rider; accept offer |
| GET | `/api/orders/{id}/track` | Authorized SSE subscriber |
| POST | `/api/payments/webhook` | Signed mock provider event |
| POST | `/api/support/ask` | Authenticated, authorized order support |
| GET | `/docs/` | Interactive Swagger UI |

Additional routes: `POST /api/auth/register`, `POST /api/auth/login`, `GET /api/auth/me`, `GET /api/orders`, `GET /api/restaurants`, `GET /api/riders/me`, `GET /api/orders/{id}/route`, `GET /api/admin/delays`, `POST /api/admin/surge`, plus rider self-service aliases.

Application errors use the envelope below (framework-level extraction and timeout errors may differ):

```json
{"error":{"code":"CONFLICT","message":"Conflict: Offer has expired"}}
```

### Test accounts

There are no shared public administrator credentials. With the evaluation flag enabled, provision fresh customer, restaurant, and rider accounts using the exact hook below; its returned tokens are the test logins.

```sh
BASE=https://live-order-dispatch-api.onrender.com
curl -sS -X POST "$BASE/api/eval/actors" \
  -H "Content-Type: application/json" \
  -d '{"riders":1,"restaurants":1,"customers":1,"near":{"lat":12.9716,"lng":77.5946},"rider_capacity":2}'
```

Response shape (illustrative; real IDs are UUIDs and tokens are JWTs):

```json
{
  "riders": [{"id":"<rider-id>","token":"<rider-jwt>","capacity":2}],
  "restaurants": [{"id":"<restaurant-id>","token":"<restaurant-jwt>"}],
  "customers": [{"id":"<customer-id>","token":"<customer-jwt>"}]
}
```

The rider and restaurant IDs here are their domain entity IDs; JWT claims identify the owning user. Public registration rejects the admin role.

## End-to-end example

The following shell walkthrough requires `curl`, `jq`, and `openssl`. Run it against your own local or evaluation deployment using only synthetic test data. It illustrates the API contract and is not a recorded successful benchmark.

### 1. Provision actors and create an idempotent order

```sh
BASE=http://localhost:8080
# To test the public evaluation backend instead:
# BASE=https://live-order-dispatch-api.onrender.com
RUN_ID="$(date +%s)-$$"

ACTORS=$(curl -fsS -X POST "$BASE/api/eval/actors" \
  -H 'Content-Type: application/json' \
  -d '{"riders":1,"restaurants":1,"customers":1,"near":{"lat":12.9716,"lng":77.5946},"rider_capacity":2}')
CUSTOMER_TOKEN=$(echo "$ACTORS" | jq -r '.customers[0].token')
RESTAURANT_ID=$(echo "$ACTORS" | jq -r '.restaurants[0].id')
RESTAURANT_TOKEN=$(echo "$ACTORS" | jq -r '.restaurants[0].token')
RIDER_ID=$(echo "$ACTORS" | jq -r '.riders[0].id')
RIDER_TOKEN=$(echo "$ACTORS" | jq -r '.riders[0].token')

ORDER_BODY=$(jq -cn --arg restaurant "$RESTAURANT_ID" \
  '{restaurant_id:$restaurant,items:[{name:"Biryani",quantity:1,price_cents:25000}],delivery_lat:12.975,delivery_lng:77.598}')

ORDER=$(curl -fsS -X POST "$BASE/api/orders" \
  -H "Authorization: Bearer $CUSTOMER_TOKEN" \
  -H "Idempotency-Key: order-$RUN_ID" \
  -H 'Content-Type: application/json' --data-binary "$ORDER_BODY")
ORDER_ID=$(echo "$ORDER" | jq -r '.id')
TOTAL=$(echo "$ORDER" | jq -r '.total')
echo "$ORDER" | jq '{id,status,total,payment_status}'
```

Repeat the exact POST with the same idempotency key to verify that the returned order ID remains unchanged. Use a different key for a new order.

### 2. Send a signed payment

```sh
WEBHOOK_SECRET=whsec_aiopen_r2_test
TS=$(date +%s)
BODY=$(jq -cn --arg event "evt-$RUN_ID" --arg id "$ORDER_ID" --argjson amount "$TOTAL" \
  '{id:$event,type:"payment.succeeded",data:{order_id:$id,amount:$amount}}')
SIG=$(printf '%s.%s' "$TS" "$BODY" | openssl dgst -sha256 -hmac "$WEBHOOK_SECRET" | awk '{print $NF}')

curl -fsS -X POST "$BASE/api/payments/webhook" \
  -H "X-Signature: t=$TS,v1=$SIG" \
  -H 'Content-Type: application/json' --data-binary "$BODY"
```

Sign the exact bytes sent over HTTP. Replays of the same event return `processed:false,idempotent_replay:true` without a second payment effect. Forged or stale signatures are rejected.

### 3. Report rider location, accept the order, then mark it ready

```sh
curl -fsS -X POST "$BASE/api/riders/$RIDER_ID/location" \
  -H "Authorization: Bearer $RIDER_TOKEN" -H 'Content-Type: application/json' \
  -d '{"lat":12.972,"lng":77.595}'

for STATUS in ACCEPTED READY; do
  curl -fsS -X POST "$BASE/api/orders/$ORDER_ID/status" \
    -H "Authorization: Bearer $RESTAURANT_TOKEN" -H 'Content-Type: application/json' \
    -d "{\"status\":\"$STATUS\"}"
done
```

### 4. Poll and accept the asynchronous rider offer

```sh
# Repeat this GET until a pending offer appears; keep location pings active.
curl -fsS "$BASE/api/riders/$RIDER_ID/offers" \
  -H "Authorization: Bearer $RIDER_TOKEN"

OFFERS=$(curl -fsS "$BASE/api/riders/$RIDER_ID/offers" \
  -H "Authorization: Bearer $RIDER_TOKEN")
OFFER_ID=$(echo "$OFFERS" | jq -r --arg id "$ORDER_ID" '.offers[] | select(.order_id == $id) | .offer_id')
# Run the POST only when OFFER_ID is non-empty, within the 30s offer window.
curl -fsS -X POST "$BASE/api/riders/$RIDER_ID/offers/$OFFER_ID/accept" \
  -H "Authorization: Bearer $RIDER_TOKEN"
```

### 5. Track the assigned rider and complete the order

In a separate terminal, use the customer token and order ID:

```sh
curl -N "$BASE/api/orders/$ORDER_ID/track" \
  -H "Authorization: Bearer $CUSTOMER_TOKEN"
```

The SSE stream sends `snapshot`, `rider_assigned`, `location_update`, and `status_changed` events when applicable. Continue location pings every five seconds; the ETA is updated from the known coordinates and delivery stage.

```sh
for STATUS in PICKED_UP DELIVERED; do
  curl -fsS -X POST "$BASE/api/orders/$ORDER_ID/status" \
    -H "Authorization: Bearer $RIDER_TOKEN" -H 'Content-Type: application/json' \
    -d "{\"status\":\"$STATUS\"}"
done
curl -fsS "$BASE/api/orders/$ORDER_ID" \
  -H "Authorization: Bearer $CUSTOMER_TOKEN"
```

### 6. Ask grounded customer support

```sh
curl -fsS -X POST "$BASE/api/support/ask" \
  -H "Authorization: Bearer $CUSTOMER_TOKEN" -H 'Content-Type: application/json' \
  --data-binary "$(jq -cn --arg id "$ORDER_ID" '{order_id:$id,question:"Where is my order and why is it late?"}')"
```

The response contains `answer`, `order_id`, `delay_classification`, `tool_traces`, and `used_llm`. The backend authorizes the order lookup before producing context. With an LLM key configured, the support handler can call the `get_order_status` tool; with no key or a provider failure, it returns a deterministic answer from the same database facts. The live provider configuration and model output have not been independently evaluated.

## Testing and verification

The [successful CI run](https://github.com/Rajkaran-122/Live_order_dispatch/actions/runs/52102666773) for commit [`8aa852f`](https://github.com/Rajkaran-122/Live_order_dispatch/commit/8aa852f45257c8d79b80fb92238033f16b68a775) completed on 27 December 2026.

| Check | Verified result |
|---|---|
| `cargo fmt --check` | Passed |
| `cargo clippy --all-targets -- -D warnings` | Passed |
| `cargo test --all-targets` | **9 passed, 0 failed, 0 ignored** |
| Render Docker release build | Completed in deployment logs |
| Public Swagger UI | Accessible |
| End-to-end live API / SSE and 300-order load run | Not yet independently verified |

Coverage includes JWT/password hashing, state-machine authorization, payment gating, HMAC format, delay classification, ETA, route batching, surge scoring, and Redis plain/TLS URL parsing. These are domain/configuration tests; they do not constitute a concurrent database dispatch integration test.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

### Workload simulator

With the test API running locally:

```sh
SIM_BASE_URL=http://localhost:8080 \
PAYMENT_WEBHOOK_SECRET=whsec_aiopen_r2_test \
cargo run --release --bin simulator
```

The existing simulator provisions 50 customers, 10 restaurants and 100 riders, sends location pings every 5 seconds, polls offers and creates 300 orders. It prints assigned/delivered totals and checks duplicate assignment and rider capacity violations. Run against a controlled test instance; the script uses a 120-second rider window and fixed payment-event identifiers, so use a fresh test datastore for repeat runs. No full workload throughput, latency or zero-violation benchmark is claimed until the run is measured.

## Render deployment

The public evaluation backend runs on Render using the multi-stage [Dockerfile](Dockerfile). To reproduce:

1. Create a Render Docker web service from this repository, or use [render.yaml](render.yaml) as a Blueprint with PostgreSQL and Redis-compatible Key Value.
2. Configure the PostgreSQL connection URL and Redis connection URL in the Render Environment settings. For a same-region Render Key Value instance, use its internal `redis://` URL. For Upstash or another TLS provider, use its TCP connection URL beginning with `rediss://`, **not** its HTTPS REST URL.
3. Set a generated `JWT_SECRET`, `SERVER_ROLE=all`, `EVAL_ENABLED=true`, `AUTO_ACCEPT_PAID_ORDERS=false`, and the evaluation webhook secret `whsec_aiopen_r2_test`. Configure optional LLM provider variables securely. Render supplies `PORT`; configure the health check at `/health/ready`.
4. Deploy the latest commit. SQL migrations run on startup, and the service binds to `0.0.0.0:$PORT`.
5. Keep one backend instance until tracking is moved to a cross-process event bus. Ensure the service and backing datastores remain available throughout the evaluation period.

```sh
BASE=https://live-order-dispatch-api.onrender.com
curl -f "$BASE/health/live"
curl -f "$BASE/health/ready"
curl -f "$BASE/openapi.json" >/dev/null
```

If startup reports an invalid Redis URL, copy the real Redis TCP connection string from the provider into Render; do not add quotes, REST URLs or CLI commands. Vendored Swagger assets remove the build-time dependency on downloading Swagger with curl.

See [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) for further deployment details.

## Trade-offs and next steps

- PostgreSQL is the consistency authority. Redis accelerates candidate selection and message delivery, but retry timing, end-to-end throughput and capacity safety need workload measurement.
- In-process SSE broadcasting simplifies a single deployment; cross-replica tracking and durable event replay require a shared event bus.
- ETA is a distance-based estimate with assumed speed, not a live routing/traffic result.
- Harden remaining input validation and framework-level error mapping, enforce all order ownership checks including the optional route endpoint, and add explicit real-database race and payment replay integration tests.
- Exercise the live 100-rider / 300-order workload, verify SSE delivery and LLM grounding, and add a reproducible load report. Disable evaluation actor provisioning outside the challenge.
- Commit dependency lockfiles and pin the Rust toolchain for reproducible builds. Verify uptime and datastore retention through 31 January 2027.

## AI assistance and license

AI assistance was used for code review, CI formatting/lint fixes, fixes to Swagger and middleware compilation, Redis TLS configuration, test corrections, deployment troubleshooting and documentation. See [AI_USAGE.md](AI_USAGE.md) for the repository's disclosure. Review and understand each implementation and disclose any reused work and its license accurately for the challenge walkthrough.

[MIT License](LICENSE).
