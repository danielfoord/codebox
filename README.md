# Codebox

A multi-file Rust sandbox for the web. Laravel for Rust + Inertia/Svelte, self-hosted sandboxed execution.

## Layout

- `app/` — the web app (Laravel for Rust, Inertia + Svelte 5, Tailwind). See `app/AGENTS.md`.
- `runner/` — sandbox orchestration service (`POST /run`).
- `sandbox/` — job image: toolchain + pre-compiled allowlisted crates.
- `deploy/` — production docker compose stack, Caddy, deploy script.
- `docs/architecture.md` — design and decisions.

Work is tracked as epics + sub-issues on the [project board](https://github.com/users/danielfoord/projects/8).

## Local development

Prerequisites: [devbox](https://www.jetify.com/devbox) (provides Rust, Node, go-task, mprocs) and Docker (Docker Desktop or OrbStack) for local infrastructure (`compose.yaml`: Postgres 19, later the sandbox runner).

```sh
devbox shell
task dev          # the whole stack in mprocs: Postgres, runner, server, queue worker, Vite → http://127.0.0.1:8000
```

The first `task dev` also sets up whatever is missing (Laravel CLI, `app/.env` with a key, npm deps, the sandbox image; the first image build takes a few minutes). Every run starts Postgres and applies pending migrations before the panes start. Quit mprocs with `q` to stop everything, Postgres included.

Other tasks (`task --list` shows all):

| Task | What it does |
|---|---|
| `task ci` | Exactly what CI runs, with `CI=true`. Run before pushing. |
| `task test` | Rust and frontend unit tests |
| `task fix` | Auto-format Rust and frontend code |
| `task migrate` | Run pending migrations |
| `task db:up` / `task db:down` | Start / stop local infra containers (data is kept in a volume) |
| `task db:reset` | Delete the database volume, recreate and migrate |
| `task db:psql` | psql into the local database |

## Release

Trunk-based: short-lived branches → PR → squash merge to `main`. Every green CI run on `main` builds an arm64 image to GHCR and deploys to the VM (`.github/workflows/deploy.yml`).
