# Codebox architecture

A non-profit, browser-based Rust sandbox: multi-file projects in a VSCode-like editor, anonymous share links, and self-hosted sandboxed execution.

Work is tracked on GitHub: one **epic** issue per phase, with tasks as sub-issues, on the [Codebox project board](https://github.com/users/danielfoord/projects/8). This document records the design and the reasons behind it; the issues record the work.

| Phase | Epic |
|---|---|
| 0. Walking skeleton | #8 |
| 1. Editor UI | #22 |
| 2. Sandbox execution | #29 |
| 3. Persistence and sharing | #38 |
| 4. Hardening | #43 |
| 5. Later | #50 |
| Go live (VM + CD), deferred until phases 1–3 work end to end locally | #56 |

## Decisions

- **Backend: [Laravel for Rust](https://laravel.com/rust)** (`laravel-rust` 0.x, beta). Breaking changes are possible before 1.0, so the version is pinned and upgrades are deliberate. Framework docs ship with the crate: `~/.cargo/registry/src/*/laravel-rust-<version>/docs/`.
- **Frontend: Inertia + Svelte 5.** The server owns routing, handlers, validation and props, and Svelte only renders pages and components. There's no separate JSON API and no client router. The Rust starter ships React, so it was swapped by hand.
- **Execution: self-hosted sandbox** (runner service + docker + gVisor) rather than proxying play.rust-lang.org. This gives full control over crates and limits.
- **Persistence: anonymous immutable snapshots** with short share IDs, plus fork. No accounts.
- **Hosting: Oracle Cloud Always Free Ampere A1 VM** (4 OCPU / 24 GB, arm64), because sandboxed compilation needs a VM and free PaaS tiers can't run it. Fallback: Hetzner CAX11 (~€4/mo) with the same compose stack.

## System

```
browser (Inertia + Svelte + Monaco)
   │ HTTPS
Caddy (TLS, reverse proxy)
   ├── web: Laravel for Rust binary ── Postgres
   │        │ internal HTTP (private docker network, shared secret)
   └── runner: Axum service ── docker (runtime=runsc / gVisor) ── sandbox image
```

- **web** never touches the docker socket. Only **runner** does, which keeps the blast radius small.
- **runner** handles `POST /run {files, mode: build|run|test, edition, channel}`:
  1. Write the files to a tmpfs workdir.
  2. Run `docker run --runtime=runsc --network=none --read-only --memory=1g --cpus=1 --pids-limit=256 --tmpfs /tmp`, with wall timeouts (build 45s, run 10s) and a 64 KB output cap.
  3. Return `{stdout, stderr, exit_code, duration, timed_out}`.

  A global semaphore (cores/2) bounds concurrency; overflow returns 429.
- **sandbox image**: the Rust toolchain plus a Cargo project with ~50–100 allowlisted crates, vendored and pre-compiled. User builds run `cargo build --offline` against the warm `target/`. A user `Cargo.toml` is accepted, but its dependencies must be on the allowlist.
- **Project mapping**: a project is one Cargo package, with editor files mapped to `src/**/*.rs` + `Cargo.toml`. Paths can't contain `..`; limits are 50 files and 256 KB total.

## Data model

- `projects(id short_nanoid PK, parent_id NULL FK, title, edition, created_at, creator_ip_hash)`
- `project_files(project_id FK, path, content TEXT, PK(project_id, path))`

Every save creates a new snapshot ID, so links never change. A fork is a save under a new ID with `parent_id` set.

## Routes

| Route | Purpose |
|---|---|
| `GET /` | New project with a default `main.rs` |
| `GET /p/{id}` | Editor loaded with a snapshot |
| `POST /p` | Save a snapshot, then redirect to `/p/{new_id}` |
| `POST /run` | Validate, call the runner, return the output (SSE streaming later) |
| `GET /up` | Health check (built in) |

## Repository layout

```
app/        Laravel for Rust app (Inertia + Svelte pages); see app/AGENTS.md
runner/     Axum sandbox orchestration service (phase 2)
sandbox/    Toolchain image with vendored crates (phase 2)
deploy/     Production docker compose, Caddyfile, deploy.sh
docs/       This document
devbox.json, mprocs.yaml, rust-toolchain.toml
```

## Versions and pinning

- **Rust**: `rust-toolchain.toml` (1.100.1).
- **Node**: pinned to the newest devbox (nixpkgs) version, 26.11.1, in `devbox.json`, `app/.nvmrc` and the Dockerfile. All three must match, or npm writes a lockfile that CI's `npm ci` rejects. Dependabot ignores the node image for this reason.
- **Postgres**: 19 in CI and production, 18.6 locally until nixpkgs ships 19 stable. Images for 18+ keep data under `/var/lib/postgresql`.
- **TypeScript 7.1 (RC)**: svelte-check's TS 7 support needs content mappers, which arrived in 7.1. A root `"typescript": "$typescript"` npm override is needed because prerelease versions don't match `^7.1.0` peer ranges. The mapper is configured in `tsconfig.svelte.json` because vp's type-aware lint rejects mappers without `--runExternalCode`. Drop the override once 7.1 is stable.

## Local development

devbox provides the toolchain, and mprocs runs the processes (`devbox run dev`):

| proc | command |
|---|---|
| `db` | Postgres on the devbox `PGDATA` |
| `app` | `laravel dev` (server + queue + Vite) |
| `runner` | `bacon run -- -p runner` with `RUNNER_RUNTIME=runc`, since gVisor is Linux only |
| `sandbox-build` | Builds the sandbox image on demand |

## Release process

- **Trunk-based.** `main` is protected by the `main trunk` ruleset: a PR is required, the `Rust` and `Frontend` checks must pass, merges are squash-only, force pushes are blocked, and there is no bypass. Branches are short-lived, and unfinished features ship dark behind config flags.
- **Continuous deployment.** Every green CI run on `main` triggers `deploy.yml`:
  1. Build the arm64 image on `ubuntu-24.04-arm` and push it to GHCR, tagged with the commit SHA.
  2. SSH to the VM and run `deploy/deploy.sh <sha>`, which pulls the image, runs `migrate --force`, runs `up -d`, health-checks the app, and rolls back to the previous tag on failure.
  3. Smoke-test `https://$DOMAIN/up`.

  The SSH steps stay off until the repository variable `DEPLOY_ENABLED` is `true`.
