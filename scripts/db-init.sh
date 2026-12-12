#!/usr/bin/env bash
# Initialise the local Postgres cluster (devbox-managed PGDATA) and create the app database.
set -euo pipefail
if [ ! -f "$PGDATA/PG_VERSION" ]; then
  initdb -D "$PGDATA" -U postgres --auth=trust >/dev/null
  echo "initdb done: $PGDATA"
fi
if ! pg_isready -h 127.0.0.1 -p "$PGPORT" -q; then
  pg_ctl -D "$PGDATA" -o "-k $PGHOST -h 127.0.0.1 -p $PGPORT" -w start >/dev/null
  started=1
fi
psql -h 127.0.0.1 -p "$PGPORT" -U postgres -tc "SELECT 1 FROM pg_database WHERE datname='codebox'" | grep -q 1 \
  || createdb -h 127.0.0.1 -p "$PGPORT" -U postgres codebox
[ "${started:-0}" = 1 ] && pg_ctl -D "$PGDATA" -w stop >/dev/null
echo "database ready: codebox"
