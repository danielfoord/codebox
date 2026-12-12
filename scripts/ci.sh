#!/usr/bin/env bash
# Run the same steps as .github/workflows/ci.yml, with CI=true, before pushing.
set -euo pipefail
export CI=true
cd "$(dirname "$0")/../app"

started_db=0
if ! pg_isready -h 127.0.0.1 -p "$PGPORT" -q; then
  pg_ctl -D "$PGDATA" -o "-k $PGHOST -h 127.0.0.1 -p $PGPORT" -l "$PGDATA/../pg.log" -w start >/dev/null
  started_db=1
fi
trap '[ "$started_db" = 1 ] && pg_ctl -D "$PGDATA" -w stop >/dev/null' EXIT

step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

step "Rust: fmt";      cargo fmt --check
step "Rust: clippy";   cargo clippy --all-targets -- -D warnings
step "Rust: test";     cargo test

step "Frontend: install";        npm ci --no-audit --no-fund
step "Frontend: typecheck";      npm run types:check
step "Frontend: lint + format";  npm run check
step "Frontend: unit tests";     npm test
step "Frontend: build";          npm run build

printf '\n\033[32mCI checks passed\033[0m\n'
