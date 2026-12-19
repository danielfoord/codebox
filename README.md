# Codebox

A multi-file Rust sandbox for the web. Laravel for Rust + Inertia/Svelte, self-hosted sandboxed execution.

## Layout

- `app/` — the web app (Laravel for Rust, Inertia + Svelte 5, Tailwind). See `app/AGENTS.md`.
- `runner/` — job worker: pulls runs from NATS JetStream, executes them in gVisor sandbox containers, streams events back. Wiring only.
- `crates/domain/` — the domain: projects, runs, snapshots and sharing rules, with no IO.
- `crates/application/` — the use cases, and the ports (traits) they need from outside.
- `crates/infrastructure/` — the adapters that implement the ports, one crate per technology: `postgres` (unit of work, repositories, records, migrations), `nats` (run queue, events, worker), `docker` (sandbox).
- `sandbox/` — job image: toolchain + pre-compiled allowlisted crates.
- `deploy/` — production docker compose stack, Caddy, deploy script.
- `docs/architecture.md` — design and decisions.

Work is tracked as epics + sub-issues on the [project board](https://github.com/users/danielfoord/projects/8).

## Local development

Prerequisites: [devbox](https://www.jetify.com/devbox) (provides Rust, Node, go-task, mprocs) and Docker (Docker Desktop or OrbStack) for local infrastructure (`compose.yaml`: Postgres 19, NATS, Jaeger, the sandbox runner).

```sh
devbox shell
task dev          # the whole stack in mprocs: Postgres, NATS, runner, server, queue worker, Vite → http://127.0.0.1:8000
```

The first `task dev` also sets up whatever is missing (Laravel CLI, `app/.env` with a key, npm deps, the sandbox image; the first image build takes a few minutes). Every run starts Postgres, NATS and Jaeger and applies pending migrations before the panes start. Quit mprocs with `q` to stop everything, containers included. Traces from the server and the runner show up in Jaeger at http://127.0.0.1:16686.

Other tasks (`task --list` shows all):

| Task | What it does |
|---|---|
| `task ci` | Exactly what CI runs, with `CI=true`. Run before pushing. |
| `task test` | Unit tests (app, domain, application, infrastructure, runner, analyzer) |
| `task e2e` | End-to-end tests in Google Chrome against the whole stack (`app/e2e/`); reuses a running `task dev` |
| `task fix` | Auto-format Rust and frontend code |
| `task migrate` | Run pending migrations |
| `task infra:up` / `task db:down` | Start / stop local infra containers: Postgres, NATS, Jaeger (database data is kept in a volume) |
| `task db:reset` | Delete the database volume, recreate and migrate |
| `task db:psql` | psql into the local database |

## Release

Trunk-based: short-lived branches → PR → squash merge to `main`. Every green CI run on `main` builds an arm64 image to GHCR and deploys to the VM (`.github/workflows/deploy.yml`).
