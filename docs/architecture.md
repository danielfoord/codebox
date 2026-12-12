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
- **runner** (`runner/`, Axum) handles `POST /run {files, mode: build|run|test}`, authenticated with a bearer token (`RUNNER_TOKEN`):
  1. It validates the project: `Cargo.toml` or `.rs` modules under `src/`, `src/main.rs` required, at most 50 files and 256 KiB, and `Cargo.toml` dependencies only from the allowlist.
  2. It waits up to 10s for a free slot (`RUNNER_CONCURRENCY`, default 2). Requests still waiting after that get a 429.
  3. It runs `docker run --rm -i --runtime $RUNNER_RUNTIME --network none --cap-drop ALL --security-opt no-new-privileges --memory 1g --cpus 1 --pids-limit 256 --ulimit fsize=100MiB` and writes `src/` into the container as a tar stream on stdin. Nothing is bind-mounted, so the runner can itself run in a container against the host daemon (docker socket mounted).
  4. Each stream is capped at 64 KB. The sandbox stops builds after 45s and runs after 10s (exit 124), the runner kills a job after 70s, and a drop guard kills the container if the request is abandoned.
  5. It returns `{stdout, stderr, exit_code, timed_out, truncated, duration_ms}`.
  6. **gVisor is enforced.** Docker only starts and manages the job containers; the runtime is what isolates them. The default `runc` runs user code on the host kernel, so the runner refuses to start with any runtime other than `runsc` unless `RUNNER_ALLOW_INSECURE_RUNTIME=true`. Only the local compose file sets that.
- **sandbox image** (`sandbox/`): Rust plus the allowlisted crates in `sandbox/Cargo.toml`, pre-compiled for `dev` and `test`, running as the unprivileged `sandbox` user.
  - **The image owns the manifest.** A user's `Cargo.toml` is only checked against the allowlist, which the runner embeds from `sandbox/Cargo.toml`, so the two can't drift apart. Builds then use the image's manifest and lockfile, so they always hit the warm `target/`.
  - **Files are extracted with fresh mtimes** (`tar -m`). Cargo decides what to rebuild by mtime, so archived timestamps older than the pre-built `target/` would make it run the image's placeholder binary.
- **Project mapping**: a project is one Cargo package, with editor files mapped to `src/**/*.rs` + `Cargo.toml`.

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
runner/     Axum sandbox orchestration service
sandbox/    Job image: toolchain + pre-compiled allowlisted crates
deploy/     Production docker compose, Caddyfile, deploy.sh
docs/       This document
compose.yaml (local infra), Taskfile.yml, mprocs.yaml, devbox.json, rust-toolchain.toml
```

## Versions and pinning

- **Rust**: `rust-toolchain.toml` (1.100.1).
- **Node**: pinned to the newest devbox (nixpkgs) version, 26.11.1, in `devbox.json`, `app/.nvmrc` and the Dockerfile. All three must match, or npm writes a lockfile that CI's `npm ci` rejects. Dependabot ignores the node image for this reason.
- **Postgres**: 19 in CI and production, 18.6 locally until nixpkgs ships 19 stable. Images for 18+ keep data under `/var/lib/postgresql`.
- **TypeScript 7.1 (RC)**: svelte-check's TS 7 support needs content mappers, which arrived in 7.1. A root `"typescript": "$typescript"` npm override is needed because prerelease versions don't match `^7.1.0` peer ranges. The mapper is configured in `tsconfig.svelte.json` because vp's type-aware lint rejects mappers without `--runExternalCode`. Drop the override once 7.1 is stable.

## Local development

One command: `devbox shell` then `task dev`.
- devbox provides the toolchain (Rust, Node, go-task, mprocs).
- Infrastructure runs in Docker (`compose.yaml`).
- `task dev` sets up whatever is missing (Laravel CLI, `app/.env` + key, npm deps, sandbox image), then starts Postgres and runs migrations, starts the runner, and launches mprocs.
- Quitting mprocs stops everything, containers included.

| pane | runs |
|---|---|
| `db` | `docker compose logs -f db` (Postgres 19; the container is owned by `task dev`) |
| `runner` | The runner container (`docker compose up --build` + logs). Restart the pane to rebuild it. It uses `RUNNER_RUNTIME=runc`, since gVisor is Linux only. |
| `server` | `npm run dev:server` (nodemon + `cargo run`) |
| `queue` | `npm run dev:queue` |
| `vite` | `npm run dev:vite` |
| `sandbox-build` | `task sandbox:build`, on demand after changing `sandbox/` |

`task ci` runs exactly what CI runs, with `CI=true`, including the sandbox integration tests. Run it before pushing.

## Release process

- **Trunk-based.** `main` is protected by the `main trunk` ruleset: a PR is required, the `Rust` and `Frontend` checks must pass, merges are squash-only, force pushes are blocked, and there is no bypass. Branches are short-lived, and unfinished features ship dark behind config flags.
- **Continuous deployment.** Every green CI run on `main` triggers `deploy.yml`:
  1. Build the arm64 image on `ubuntu-24.04-arm` and push it to GHCR, tagged with the commit SHA.
  2. SSH to the VM and run `deploy/deploy.sh <sha>`, which pulls the image, runs `migrate --force`, runs `up -d`, health-checks the app, and rolls back to the previous tag on failure.
  3. Smoke-test `https://$DOMAIN/up`.

  The SSH steps stay off until the repository variable `DEPLOY_ENABLED` is `true`.
