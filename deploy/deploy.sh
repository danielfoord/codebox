#!/usr/bin/env bash
# Usage: deploy.sh <image-tag>. Runs on the VM from /opt/codebox.
# Pulls the new image, migrates, restarts, and rolls back if /up stays unhealthy.
set -euo pipefail
cd "$(dirname "$0")"

new_tag=$1
prev_tag=$(cat .current_tag 2>/dev/null || echo "")

run() { IMAGE_TAG=$1 docker compose "${@:2}"; }

run "$new_tag" pull web
run "$new_tag" up -d db
run "$new_tag" run --rm --no-deps web /app/codebox migrate --force
run "$new_tag" up -d --remove-orphans

for _ in $(seq 1 30); do
  if [ "$(docker inspect -f '{{.State.Health.Status}}' "$(run "$new_tag" ps -q web)")" = healthy ]; then
    echo "$new_tag" > .current_tag
    docker image prune -f >/dev/null
    echo "deployed $new_tag"
    exit 0
  fi
  sleep 2
done

echo "web unhealthy after deploy of $new_tag" >&2
if [ -n "$prev_tag" ]; then
  echo "rolling back to $prev_tag" >&2
  run "$prev_tag" up -d web
fi
exit 1
