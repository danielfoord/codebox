# syntax=docker/dockerfile:1.7
# Build context is the repo root: the runner uses crates/domain, which embeds sandbox/Cargo.toml as its crate
# allowlist, crates/application, and its NATS and Docker adapters under crates/infrastructure.
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /src
COPY sandbox/Cargo.toml sandbox/Cargo.toml
COPY crates crates
COPY runner runner
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/runner/target \
    cd runner && cargo build --release --locked && cp target/release/codebox-runner /usr/local/bin/

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
# Only the docker CLI: jobs run as sibling containers on the host daemon through its mounted socket.
COPY --from=docker:29-cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=build /usr/local/bin/codebox-runner /usr/local/bin/codebox-runner
# No port: the runner connects out to NATS. It's healthy once connected and consuming.
HEALTHCHECK --interval=2s --timeout=2s --retries=30 CMD test -f /tmp/runner-ready
CMD ["codebox-runner"]
