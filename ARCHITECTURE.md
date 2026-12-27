# DispatchFlow Architecture

This document describes the architecture, concurrency invariants, and data flows of **DispatchFlow** based strictly on the implemented source code.

---

## 1. High-Level System Architecture

```mermaid
flowchart LR
    classDef client fill:#e3f2fd,stroke:#1565c0,color:#0d47a1
    classDef api fill:#e8f5e9,stroke:#2e7d32,color:#1b5e20
    classDef worker fill:#fff3e0,stroke:#ef6c00,color:#e65100
    classDef storage fill:#f3e5f5,stroke:#6a1b9a,color:#4a148c
    classDef ext fill:#eceff1,stroke:#455a64,color:#263238

    subgraph Clients
        CUST["Customer"]:::client
        REST["Restaurant"]:::client
        RID["Rider"]:::client
        ADM["Admin"]:::client
    end

    subgraph API["Axum API Layer (src/routes/)"]
        MW["Middleware<br/>rate_limit · observe · AuthUser"]:::api
        ORD["orders · payments · riders"]:::api
        SUP["support::ask"]:::api
        HUB["tracking_tx<br/>broadcast::Sender"]:::api
    end

    subgraph Workers["Background Workers (src/workers/)"]
        RELAY["relay::run_relay"]:::worker
        CONS["consumer::run_consumer"]:::worker
        PRES["presence::run_presence_sweeper"]:::worker
    end

    PG[("PostgreSQL<br/>sqlx::PgPool")]:::storage
    REDIS[("Redis<br/>GEO · Streams · Rate Limit")]:::storage
    LLM["LLM API<br/>OpenAI-Compatible"]:::ext

    CUST & REST & RID & ADM --> MW
    MW --> ORD & SUP
    ORD -->|Transactions & Outbox| PG
    ORD -->|GEOADD / Lua RL| REDIS
    ORD -->|Publish| HUB
    HUB -->|SSE /api/orders/:id/track| CUST
    SUP -->|Authorized Query| PG
    SUP -->|Tool Calling| LLM

    RELAY -->|Poll next_dispatch_at| PG
    RELAY -->|XADD dispatch:stream| REDIS
    REDIS -->|XREADGROUP| CONS
    CONS -->|dispatch_order| PG
    CONS -->|GEOSEARCH| REDIS
    PRES -->|last_seen_at > 60s| PG
    PRES -->|ZREM riders:geo| REDIS
```

---

## 2. Order Lifecycle State Machine

Implemented in `OrderStatus::can_transition` (`src/types.rs`) and `routes::orders::change_status` (`src/routes/orders.rs`):

```mermaid
stateDiagram-v2
    [*] --> PLACED: POST /api/orders
    PLACED --> ACCEPTED: Restaurant / admin (payment_status = PAID)
    ACCEPTED --> READY: Restaurant / admin (sets next_dispatch_at)
    READY --> PICKED_UP: Assigned rider / admin
    PICKED_UP --> DELIVERED: Assigned rider / admin (releases active capacity)
    PLACED --> CANCELLED: Customer / restaurant / admin
    ACCEPTED --> CANCELLED: Customer / restaurant / admin
    DELIVERED --> [*]
    CANCELLED --> [*]
```

---

## 3. Dispatch and Rider-Acceptance Sequence

Implemented in `core::dispatch::dispatch_order` and `core::dispatch::accept_offer` (`src/core/dispatch.rs`):

```mermaid
sequenceDiagram
    participant R as Restaurant
    participant API as orders::change_status
    participant PG as PostgreSQL
    participant RELAY as relay::run_relay
    participant RED as Redis Stream & GEO
    participant CONS as consumer::run_consumer
    participant RID as Rider

    R->>API: POST /api/orders/{id}/status (READY)
    API->>PG: UPDATE status='READY', next_dispatch_at=NOW()
    RELAY->>PG: SELECT ... FOR UPDATE SKIP LOCKED
    RELAY->>PG: Push next_dispatch_at = NOW() + 10s
    RELAY->>RED: XADD dispatch:stream (order_id)
    CONS->>RED: XREADGROUP dispatch_workers
    CONS->>RED: GEOSEARCH riders:geo
    CONS->>PG: Lock order FOR UPDATE SKIP LOCKED
    CONS->>PG: Reserve rider capacity atomically
    CONS->>PG: INSERT dispatch_offers (PENDING, 30s TTL)
    CONS->>RED: XACK message_id
    RID->>API: POST /api/riders/{id}/offers/{offerId}/accept
    API->>PG: Lock order -> offer -> rider FOR UPDATE
    API->>PG: Convert reservation to active order
    API->>PG: UPDATE orders SET rider_id, next_dispatch_at=NULL
```

---

## 4. Offer Expiration and Reassignment Sequence

```mermaid
sequenceDiagram
    participant RELAY as relay::run_relay
    participant PG as PostgreSQL
    participant CONS as consumer::run_consumer
    participant RED as Redis GEO

    Note over PG: 30s offer TTL elapses without acceptance
    RELAY->>PG: Lease order (next_dispatch_at <= NOW())
    RELAY->>RED: XADD dispatch:stream (order_id)
    CONS->>RED: GEOSEARCH riders:geo
    CONS->>PG: Lock order FOR UPDATE SKIP LOCKED
    CONS->>PG: Expire offer and release reservation
    CONS->>PG: Filter riders NOT IN (EXPIRED, DECLINED)
    CONS->>PG: Reserve new rider slot and insert PENDING offer
```

---

## 5. Payment Webhook Verification and Idempotency Flow

Implemented in `routes::payments::webhook` (`src/routes/payments.rs`):

```mermaid
flowchart TD
    A["POST /api/payments/webhook"] --> B{"X-Signature<br/>HMAC-SHA256 valid?"}
    B -- No --> C["401 Unauthorized"]
    B -- Yes --> D{"Timestamp within<br/>tolerance_secs?"}
    D -- No --> C
    D -- Yes --> AM{"Order exists and<br/>amount matches?"}
    AM -- No --> ERR["404 / 400"]
    AM -- Yes --> E["INSERT INTO payment_events<br/>ON CONFLICT (event_id) DO NOTHING"]
    E --> F{"Row inserted?"}
    F -- No --> G["200 OK (idempotent_replay: true)"]
    F -- Yes --> H["For payment.succeeded:<br/>UPDATE payment_status='PAID'"]
    H --> I["200 OK (processed: true)"]
```

---

## 6. Database Entity-Relationship Diagram

Defined in `migrations/001_initial_schema.sql`:

```mermaid
erDiagram
    USERS ||--o| RIDERS : "has profile"
    USERS ||--o{ RESTAURANTS : "owns"
    USERS ||--o{ ORDERS : "places"
    RESTAURANTS ||--o{ ORDERS : "receives"
    RIDERS ||--o{ ORDERS : "delivers"
    ORDERS ||--o{ DISPATCH_OFFERS : "generates"
    RIDERS ||--o{ DISPATCH_OFFERS : "receives"
    ORDERS ||--o{ PAYMENT_EVENTS : "records"
    ORDERS ||--o{ ORDER_EVENTS : "audits"

    USERS {
        uuid id PK
        text email UK
        text role
    }
    RIDERS {
        uuid id PK
        uuid user_id FK
        int capacity
        int active_orders_count
        int reserved_orders_count
        bool is_online
        timestamptz last_seen_at
    }
    ORDERS {
        uuid id PK
        uuid customer_id FK
        uuid restaurant_id FK
        uuid rider_id FK
        text status
        text payment_status
        text idempotency_key
        timestamptz next_dispatch_at
    }
    DISPATCH_OFFERS {
        uuid id PK
        uuid order_id FK
        uuid rider_id FK
        text status
        timestamptz expires_at
    }
    PAYMENT_EVENTS {
        uuid id PK
        text event_id UK
        uuid order_id FK
    }
```

---

## 7. Deployment Architecture

Configured via `Dockerfile`, `docker-compose.yml`, and `ServerRole` (`src/config.rs`):

```mermaid
flowchart TB
    classDef svc fill:#e8f5e9,stroke:#2e7d32,color:#1b5e20
    classDef db fill:#f3e5f5,stroke:#6a1b9a,color:#4a148c

    LB["HTTPS / SSE Clients<br/>Render public URL"] --> APP["Single Render web service<br/>SERVER_ROLE=all"]:::svc
    APP --> PG[("PostgreSQL 16<br/>:5432")]:::db
    APP --> REDIS[("Redis-compatible service<br/>TCP or TLS")]:::db
```

---

## 8. Grounded AI Support Tool-Calling Workflow

Implemented in `core::support::answer_support_query` (`src/core/support.rs`):

```mermaid
flowchart TD
    A["POST /api/support/ask"] --> B["fetch_authorized_order_summary<br/>(RBAC check by user_id & role)"]
    B -- Unauthorized --> C["403 Forbidden"]
    B -- Authorized --> D["core::delay::classify_delay"]
    D --> E{"LLM_API_KEY<br/>configured?"}
    E -- Yes --> F["POST LLM_API_URL<br/>with get_order_status tool"]
    F --> G["Return provider answer using authorized context"]
    E -- No --> H["Return deterministic<br/>grounded fallback"]
    F -- Provider error --> H
```


## 9. Invariants and operational trade-offs

- The PostgreSQL schema permits the canonical order lifecycle above; payment status is separate from order status. A signed payment does not automatically accept an order.
- A database partial unique index permits at most one PENDING offer per order. An offer reserves a rider slot, acceptance converts the reservation to an active delivery, and expiration releases it. The database CHECK constraint enforces active orders plus reserved orders at or below capacity.
- A late acceptance returns a conflict and cannot assign the order. The relay makes unassigned READY orders due again; Redis Streams provide asynchronous work delivery, not exactly-once processing.
- Location updates write both Redis GEO and the PostgreSQL rider row. Redis supports nearby-candidate lookup while PostgreSQL remains the assignment authority. The presence sweeper excludes riders silent for the configured threshold.
- The in-process SSE hub is suitable for a single web service. Separate API and worker processes or multiple replicas would require shared event publication to preserve tracking updates. Reconnecting clients receive a fresh snapshot; durable replay is not implemented.
- Current verification: 9 domain/configuration tests and strict Clippy pass in the [verified CI run](https://github.com/Rajkaran-122/Live_order_dispatch/actions/runs/52102666773). Real dispatch races and the full simulator workload remain unmeasured. See the [README](README.md) for the live endpoint, test workflow, and limitations.
