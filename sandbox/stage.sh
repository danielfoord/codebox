#!/bin/sh
# One stage of a sandboxed job. The runner starts the container idle, then runs these in order with
# `docker exec`, so each stage gets its own output, exit code and time limit (enforced by the runner).
set -eu

case "${1:?usage: sandbox-stage extract|build|run|test-build|test|clippy|format|export}" in
    extract)
        # Reads the project's src/ directory as a tar stream on stdin.
        # -m stamps files with the current time: cargo rebuilds by mtime, and the pre-built target/ is newer than
        # any archived timestamp, so preserved mtimes would make it run the image's placeholder binary.
        rm -rf src
        mkdir src
        exec tar -x -m -f - -C src --no-same-owner
        ;;
    build) exec cargo build --offline --quiet ;;
    run) exec ./target/debug/playground ;;
    test-build) exec cargo test --offline --quiet --no-run ;;
    test) exec cargo test --offline --quiet ;;
    clippy) exec cargo clippy --offline --quiet ;;
    format) exec cargo fmt ;;
    # Writes src/ as a tar stream to stdout: how the formatted sources get back to the runner.
    export) exec tar -c -f - -C src . ;;
    *)
        echo "unknown stage: $1" >&2
        exit 2
        ;;
esac
