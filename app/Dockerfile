# syntax=docker/dockerfile:1.7
# Build context is the repo root (`docker build -f app/Dockerfile .`): the app depends on crates/protocol,
# which embeds sandbox/Cargo.toml as its crate allowlist. app/Dockerfile.dockerignore trims the context.

FROM node:26.11.1-trixie-slim AS assets
WORKDIR /src
COPY app/package.json app/package-lock.json ./
RUN npm ci
COPY app/ .
RUN npm run build

FROM rust:1.100.1-trixie AS server
WORKDIR /src
COPY sandbox/Cargo.toml sandbox/Cargo.toml
COPY crates crates
COPY app app
WORKDIR /src/app
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/app/target \
    cargo build --release --locked && cp target/release/app /usr/local/bin/codebox

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home /app codebox
WORKDIR /app
COPY --from=server /usr/local/bin/codebox /app/codebox
COPY --from=assets /src/public ./public
COPY app/resources/views ./resources/views
COPY --chown=codebox app/storage ./storage
USER codebox
ENV APP_ENV=production \
    APP_DEBUG=false \
    SERVER_HOST=0.0.0.0 \
    SERVER_PORT=8000
EXPOSE 8000
HEALTHCHECK --interval=10s --timeout=3s --retries=5 CMD curl -fsS http://127.0.0.1:8000/up || exit 1
CMD ["/app/codebox"]
