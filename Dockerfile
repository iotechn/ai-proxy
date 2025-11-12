# syntax=docker/dockerfile:1.7

ARG RUST_VERSION=1.82
ARG DEBIAN_VERSION=bookworm

# ---- Build stage ----
FROM rust:${RUST_VERSION}-${DEBIAN_VERSION} AS builder
WORKDIR /app

# Cache dependencies
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo "fn main() { println!(\"build placeholder\"); }" > src/main.rs
RUN cargo build --release || true

# Build actual project
COPY . .
# This placeholder will be replaced in CI to match the repo/package name
ARG REPO_NAME=ai-proxy
RUN cargo build --release --bin ${REPO_NAME}

# ---- Runtime stage ----
FROM debian:${DEBIAN_VERSION}-slim AS runtime
WORKDIR /app
RUN apt-get update && \
    apt-get install -y --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/*

# This placeholder will be replaced in CI to match the repo/package name
ARG REPO_NAME=ai-proxy
COPY --from=builder /app/target/release/${REPO_NAME} /usr/local/bin/${REPO_NAME}

ENV RUST_LOG=info \
    RUST_BACKTRACE=1

EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/${REPO_NAME}"]


