# syntax=docker/dockerfile:1.7
# Build context is the repo root (`docker build -f app/Dockerfile .`): the app depends on crates/domain
# (which embeds sandbox/Cargo.toml as its crate allowlist), crates/application, crates/infrastructure/postgres (which
# embeds the migrations) and crates/infrastructure/nats, and serves the browser's
# rust-analyzer, built from crates/analyzer over the sandbox's project. app/Dockerfile.dockerignore trims the context.

# rust-analyzer for the browser: the wasm module, and `extract`, which packs sources for it.
FROM rust:1.100.1-trixie AS analyzer-build
RUN cargo install wasm-bindgen-cli --version 0.2.130 --locked
WORKDIR /src/crates/analyzer
COPY crates/analyzer ./
# rust-toolchain.toml adds the wasm target and rust-src on first use.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/crates/analyzer/target \
    cargo build --release --locked --lib --target wasm32-unknown-unknown \
    && cargo build --release --locked --features extract --bin extract \
    && wasm-bindgen --target web --out-dir /pkg target/wasm32-unknown-unknown/release/codebox_analyzer.wasm \
    && cp target/release/extract /usr/local/bin/extract

# The packs: the sandbox's project, loaded as rust-analyzer loads it, on the sandbox's toolchain.
FROM rust:1.100.1-slim-trixie AS analyzer-packs
RUN rustup component add rust-src \
    && apt-get update \
    && apt-get install -y --no-install-recommends brotli \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /playground
COPY sandbox/Cargo.toml sandbox/Cargo.lock ./
COPY sandbox/src ./src
RUN cargo fetch --locked
COPY --from=analyzer-build /usr/local/bin/extract /usr/local/bin/extract
COPY --from=analyzer-build /pkg /pkg
RUN extract . /out /pkg/codebox_analyzer.js /pkg/codebox_analyzer_bg.wasm
# Compressed once here, at the strongest levels, so serving them costs no CPU: the app sends the copy the
# browser accepts (handlers/analyzer_files.rs). Brotli for HTTPS; gzip for the rest (Chrome offers brotli
# only over HTTPS). The manifest is tiny and changes with every build.
RUN find /out -type f ! -name manifest.json -exec brotli --best --keep {} + \
    && find /out -type f ! -name manifest.json ! -name '*.br' -exec gzip --best --keep {} +

# What `task analyzer:build` writes to app/public/analyzer (`--target analyzer --output ...`).
FROM scratch AS analyzer
COPY --from=analyzer-packs /out /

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
COPY --from=analyzer / ./public/analyzer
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
