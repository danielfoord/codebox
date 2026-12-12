# Codebox

A multi-file Rust sandbox for the web. Laravel for Rust + Inertia/Svelte, self-hosted sandboxed execution.

## Layout

- `app/` — the web app (Laravel for Rust, Inertia + Svelte 5, Tailwind). See `app/AGENTS.md`.
- `runner/` — sandbox orchestration service (phase 2).
- `sandbox/` — toolchain image user code compiles in (phase 2).
- `deploy/` — production docker compose stack, Caddy, deploy script.
- `docs/architecture.md` — design and decisions.

Work is tracked as epics + sub-issues on the [project board](https://github.com/users/danielfoord/projects/8).

## Local development

Prereqs: [devbox](https://www.jetify.com/devbox), Docker (OrbStack/Docker Desktop) for the sandbox.

```sh
devbox run setup                 # Laravel CLI + local Postgres cluster/database
devbox shell
cd app && npm ci && laravel migrate && cd ..
devbox run dev                   # mprocs: db, app (server + queue + vite)
devbox run test
```

App: http://127.0.0.1:8000

## Release

Trunk-based: short-lived branches → PR → squash merge to `main`. Every green CI run on `main` builds an arm64 image to GHCR and deploys to the VM (`.github/workflows/deploy.yml`).
