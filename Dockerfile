# syntax=docker/dockerfile:1
# WebMailA web edition — Svelte 5 frontend + Rust (Axum) backend + OnlyOffice-ready

# ---------- 1. Frontend (Svelte 5 + Vite) ----------
FROM node:24-bookworm-slim AS web-builder
WORKDIR /app
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./web/
RUN --mount=type=cache,target=/pnpm-store \
    corepack pnpm --dir web install --frozen-lockfile --store-dir /pnpm-store
COPY web ./web
RUN corepack pnpm --dir web build

# ---------- 2. Backend (Rust / Axum) ----------
FROM rust:1-bookworm AS server-builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# src-tauri is a workspace member; copy its manifest & sources so Cargo can resolve
# the workspace, but only build the standalone webmail-server binary.
COPY src-tauri ./src-tauri
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p webmail-server && \
    cp target/release/webmail-server /usr/local/bin/webmail-server

# ---------- 3. Runtime ----------
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl tzdata \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=server-builder /usr/local/bin/webmail-server /usr/local/bin/webmail-server
COPY --from=web-builder /app/web/dist /app/webdist

ENV WEBMAIL_HOST=0.0.0.0 \
    WEBMAIL_PORT=8080 \
    WEBMAIL_DATA_DIR=/data \
    WEBMAIL_STATIC_DIR=/app/webdist \
    WEBMAIL_PUBLIC_URL=http://localhost:8080 \
    TZ=Asia/Taipei

VOLUME ["/data"]
EXPOSE 8080

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1

ENTRYPOINT ["webmail-server"]
