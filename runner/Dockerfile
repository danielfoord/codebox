# syntax=docker/dockerfile:1.7
# Build context is the repo root: the runner embeds sandbox/Cargo.toml as its crate allowlist.
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /src
COPY sandbox/Cargo.toml sandbox/Cargo.toml
COPY runner runner
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/runner/target \
    cd runner && cargo build --release --locked && cp target/release/codebox-runner /usr/local/bin/

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
# Only the docker CLI: jobs run as sibling containers on the host daemon through its mounted socket.
COPY --from=docker:29-cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=build /usr/local/bin/codebox-runner /usr/local/bin/codebox-runner
ENV RUNNER_ADDR=0.0.0.0:8070
EXPOSE 8070
HEALTHCHECK --interval=5s --timeout=3s --retries=5 CMD curl -fsS http://127.0.0.1:8070/health || exit 1
CMD ["codebox-runner"]
