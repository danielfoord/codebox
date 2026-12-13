# syntax=docker/dockerfile:1.7
# Toolchain plus pre-compiled allowlisted crates. Jobs run as the unprivileged `sandbox` user,
# with no network, and build offline against the warm target/ directory. See stage.sh.
FROM rust:1.100.1-slim-trixie

# The nightly channel is pinned to a dated build and upgraded deliberately, like stable. stage.sh selects it
# when the job's container is started with SANDBOX_CHANNEL=nightly.
ENV CARGO_INCREMENTAL=0 \
    CARGO_TERM_COLOR=never \
    NIGHTLY_TOOLCHAIN=nightly-2026-12-12

# rust-analyzer and rust-src (the standard library's source, which rust-analyzer indexes) serve analyzer
# sessions; see docs/architecture.md, *Code intelligence*.
RUN rustup component add clippy rustfmt rust-analyzer rust-src \
    && rustup toolchain install "$NIGHTLY_TOOLCHAIN" --profile minimal --component clippy,rustfmt,rust-analyzer,rust-src \
    && useradd --create-home --uid 1000 sandbox \
    && mkdir /playground \
    && chown -R sandbox /playground "$CARGO_HOME"

USER sandbox
WORKDIR /playground

COPY --chown=sandbox Cargo.toml Cargo.lock ./
COPY --chown=sandbox src ./src
RUN cargo fetch --locked \
    && cargo build --locked --offline \
    && cargo test --locked --offline --no-run \
    && cargo clippy --locked --offline
# Nightly gets its own warm target directory: cargo rebuilds every dependency when the compiler changes.
RUN export RUSTUP_TOOLCHAIN="$NIGHTLY_TOOLCHAIN" CARGO_TARGET_DIR=target/nightly \
    && cargo build --locked --offline \
    && cargo test --locked --offline --no-run \
    && cargo clippy --locked --offline

COPY --chmod=755 stage.sh /usr/local/bin/sandbox-stage
# Idle until the runner execs the stages. The timeout is a backstop: the container (started with --rm)
# goes away on its own even if the runner dies mid-job.
CMD ["sleep", "120"]
