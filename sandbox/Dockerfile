# syntax=docker/dockerfile:1.7
# Toolchain plus pre-compiled allowlisted crates. Jobs run as the unprivileged `sandbox` user,
# with no network, and build offline against the warm target/ directory.
FROM rust:1.100.1-slim-trixie

ENV CARGO_INCREMENTAL=0 \
    CARGO_TERM_COLOR=never

RUN useradd --create-home --uid 1000 sandbox \
    && mkdir /playground \
    && chown -R sandbox /playground "$CARGO_HOME"

USER sandbox
WORKDIR /playground

COPY --chown=sandbox Cargo.toml Cargo.lock ./
COPY --chown=sandbox src ./src
RUN cargo fetch --locked \
    && cargo build --locked --offline \
    && cargo test --locked --offline --no-run

COPY --chmod=755 run.sh /usr/local/bin/sandbox-run
ENTRYPOINT ["/usr/local/bin/sandbox-run"]
