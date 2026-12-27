FROM rust:1.84-slim-bookworm AS builder
WORKDIR /app

RUN apt-get update && apt-get install -y pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml ./
COPY src ./src
COPY migrations ./migrations

RUN cargo build --release --bin dispatchflow --bin simulator

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/dispatchflow /usr/local/bin/dispatchflow
COPY --from=builder /app/target/release/simulator /usr/local/bin/simulator
COPY migrations /app/migrations

WORKDIR /app
EXPOSE 8080
CMD ["dispatchflow"]
