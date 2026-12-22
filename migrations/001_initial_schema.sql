-- DispatchFlow Initial PostgreSQL Schema
-- Enforces domain invariants via CHECK constraints and partial unique indexes.

CREATE EXTENSION IF NOT EXISTS "uuid-ossp";

CREATE TABLE users (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    email TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('customer', 'restaurant', 'rider', 'admin')),
    full_name TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE restaurants (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    owner_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    lat DOUBLE PRECISION NOT NULL CHECK (lat BETWEEN -90.0 AND 90.0),
    lng DOUBLE PRECISION NOT NULL CHECK (lng BETWEEN -180.0 AND 180.0),
    is_open BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE riders (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id UUID NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    capacity INTEGER NOT NULL DEFAULT 2 CHECK (capacity > 0 AND capacity <= 10),
    active_orders_count INTEGER NOT NULL DEFAULT 0 CHECK (active_orders_count >= 0),
    reserved_orders_count INTEGER NOT NULL DEFAULT 0 CHECK (reserved_orders_count >= 0),
    is_online BOOLEAN NOT NULL DEFAULT FALSE,
    lat DOUBLE PRECISION CHECK (lat IS NULL OR (lat BETWEEN -90.0 AND 90.0)),
    lng DOUBLE PRECISION CHECK (lng IS NULL OR (lng BETWEEN -180.0 AND 180.0)),
    last_seen_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_rider_total_capacity CHECK (active_orders_count + reserved_orders_count <= capacity)
);

CREATE INDEX idx_riders_online ON riders (is_online, active_orders_count, reserved_orders_count) WHERE is_online = TRUE;

CREATE TABLE orders (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    customer_id UUID NOT NULL REFERENCES users(id),
    restaurant_id UUID NOT NULL REFERENCES restaurants(id),
    rider_id UUID REFERENCES riders(id),
    status TEXT NOT NULL DEFAULT 'PLACED' CHECK (
        status IN ('PLACED', 'ACCEPTED', 'READY', 'PICKED_UP', 'DELIVERED', 'CANCELLED')
    ),
    payment_status TEXT NOT NULL DEFAULT 'PENDING' CHECK (
        payment_status IN ('PENDING', 'PAID', 'FAILED', 'REFUNDED')
    ),
    items JSONB NOT NULL,
    total_amount_cents BIGINT NOT NULL CHECK (total_amount_cents > 0),
    surge_multiplier DOUBLE PRECISION NOT NULL DEFAULT 1.0 CHECK (surge_multiplier >= 1.0),
    delivery_lat DOUBLE PRECISION NOT NULL CHECK (delivery_lat BETWEEN -90.0 AND 90.0),
    delivery_lng DOUBLE PRECISION NOT NULL CHECK (delivery_lng BETWEEN -180.0 AND 180.0),
    idempotency_key TEXT,
    idempotency_payload_hash TEXT,
    next_dispatch_at TIMESTAMPTZ,
    delay_reason TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Idempotent order creation per customer
CREATE UNIQUE INDEX idx_orders_customer_idempotency
    ON orders (customer_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

-- Fast outbox polling for due dispatch orders
CREATE INDEX idx_orders_next_dispatch
    ON orders (next_dispatch_at)
    WHERE next_dispatch_at IS NOT NULL AND status = 'READY' AND rider_id IS NULL;

CREATE INDEX idx_orders_customer ON orders (customer_id, created_at DESC);
CREATE INDEX idx_orders_restaurant ON orders (restaurant_id, created_at DESC);
CREATE INDEX idx_orders_rider ON orders (rider_id, status) WHERE rider_id IS NOT NULL;

CREATE TABLE dispatch_offers (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    order_id UUID NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    rider_id UUID NOT NULL REFERENCES riders(id) ON DELETE CASCADE,
    status TEXT NOT NULL DEFAULT 'PENDING' CHECK (
        status IN ('PENDING', 'ACCEPTED', 'EXPIRED', 'DECLINED', 'CANCELLED')
    ),
    score DOUBLE PRECISION NOT NULL DEFAULT 0.0,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- At most one active PENDING offer per order at any instant
CREATE UNIQUE INDEX idx_offers_one_pending_per_order
    ON dispatch_offers (order_id)
    WHERE status = 'PENDING';

CREATE INDEX idx_offers_rider_pending
    ON dispatch_offers (rider_id, expires_at)
    WHERE status = 'PENDING';

CREATE TABLE payment_events (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    event_id TEXT NOT NULL UNIQUE,
    order_id UUID NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    amount_cents BIGINT NOT NULL CHECK (amount_cents >= 0),
    signature TEXT NOT NULL,
    processed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE order_events (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    order_id UUID NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
    actor_id UUID REFERENCES users(id),
    from_status TEXT,
    to_status TEXT NOT NULL,
    note TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_order_events_order ON order_events (order_id, created_at ASC);
