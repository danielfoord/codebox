#!/bin/sh
# Entry point for one sandboxed job. Reads the project's src/ directory as a tar stream on stdin.
# Exit status 124 means a time limit was hit.
set -eu
mode=${1:?usage: sandbox-run build|run|test}

rm -rf src
mkdir src
# -m stamps files with the current time: cargo rebuilds by mtime, and the pre-built target/ is newer than
# any archived timestamp, so preserved mtimes would make it run the image's placeholder binary.
tar -x -m -f - -C src --no-same-owner

case "$mode" in
    build) exec timeout --kill-after=2 45 cargo build --offline --quiet ;;
    run)
        timeout --kill-after=2 45 cargo build --offline --quiet
        exec timeout --kill-after=2 10 ./target/debug/playground
        ;;
    test) exec timeout --kill-after=2 45 cargo test --offline --quiet ;;
    *)
        echo "unknown mode: $mode" >&2
        exit 2
        ;;
esac
