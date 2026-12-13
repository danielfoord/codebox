# Codebox architecture

A non-profit, browser-based Rust sandbox: multi-file projects in a VSCode-like editor, anonymous share links, and self-hosted sandboxed execution with live output.

Work is tracked on GitHub: one **epic** issue per phase, with tasks as sub-issues, on the [Codebox project board](https://github.com/users/danielfoord/projects/8). This document records the design and the reasons behind it; the issues record the work.

| Phase | Epic |
|---|---|
| 0. Walking skeleton | #8 |
| 1. Editor UI | #22 |
| 2. Sandbox execution, queued and streamed | #29 |
| 2b. Rust tooling: Clippy, rustfmt, nightly, rust-analyzer | #50 |
| 3. Persistence and sharing | #38 |
| 4. Hardening | #43 |
| Go live (VM + CD), deferred until phases 1–3 work end to end locally | #56 |

## Decisions

- **Backend: [Laravel for Rust](https://laravel.com/rust)** (`laravel-rust` 0.x, beta). Breaking changes are possible before 1.0, so the version is pinned and upgrades are deliberate. Framework docs ship with the crate: `~/.cargo/registry/src/*/laravel-rust-<version>/docs/`.
- **Frontend: Inertia + Svelte 5.** The server owns routing, handlers, validation and props, and Svelte only renders pages and components. There's no separate JSON API and no client router; the run endpoints below are the one exception, because live output doesn't fit a page visit. The Rust starter ships React, so it was swapped by hand.
- **Execution: self-hosted sandbox** (runner + docker + gVisor) rather than proxying play.rust-lang.org. This gives full control over crates and limits.
- **Run pipeline: NATS JetStream + SSE.** Web never calls the runner directly. It publishes a job to a work queue and streams the run's events back to the browser over server-sent events. See [Run pipeline](#run-pipeline).
- **Persistence: anonymous immutable snapshots** with short share IDs, plus fork. No accounts.
- **Hosting: Oracle Cloud Always Free Ampere A1 VM** (4 OCPU / 24 GB, arm64), because sandboxed compilation needs a VM and free PaaS tiers can't run it. Fallback: Hetzner CAX11 (~€4/mo) with the same compose stack.

## System

```mermaid
flowchart LR
    browser["Browser<br/>Inertia + Svelte + Monaco"]

    subgraph vm["VM (docker compose)"]
        caddy["Caddy<br/>TLS, reverse proxy"]
        web["web<br/>Laravel for Rust"]
        pg[("Postgres<br/>projects, files")]
        nats[["NATS JetStream<br/>RUN_JOBS, RUN_EVENTS"]]
        runner["runner ×N<br/>no inbound port"]
        dockerd["docker daemon"]
        job1["job container<br/>gVisor (runsc)"]
        job2["job container<br/>gVisor (runsc)"]
    end

    browser -- "HTTPS: pages, POST /runs, SSE" --> caddy
    caddy --> web
    web --> pg
    web -- "publish jobs<br/>read events" --> nats
    runner -- "pull jobs<br/>publish events" --> nats
    runner -- "docker socket" --> dockerd
    dockerd --> job1
    dockerd --> job2
```

| Component | Role | Reaches |
|---|---|---|
| **web** | Pages, validation, persistence, `POST /runs`, the SSE stream | Postgres, NATS |
| **NATS** | Work queue for jobs, short-lived log of run events, cancel signals | nothing; others connect to it |
| **runner** | Pulls jobs, runs them in sandbox containers, publishes events | NATS, the docker socket |
| **job container** | One per run: compiles and runs user code under gVisor, no network | nothing |

Only the runner holds the docker socket, which is root on the host. It connects **out** to NATS and listens on nothing, so no request path leads to it. Web never touches docker.

## Run pipeline

### Flow

```mermaid
sequenceDiagram
    autonumber
    participant B as Browser
    participant W as web
    participant N as NATS JetStream
    participant R as runner
    participant C as job container (gVisor)

    B->>W: POST /runs {mode, channel, files}
    W->>W: validate (codebox-protocol)
    W->>N: publish runs.jobs {run_id, mode, channel, files}
    N-->>W: ack (queued)
    W-->>B: 202 {run_id}
    B->>W: GET /runs/{id}/events (EventSource)
    W->>N: ordered consumer on runs.{id}.events
    Note over R: pulls only when it has a free slot
    N->>R: job
    R->>N: event: stage = building
    N-->>W: event
    W-->>B: SSE event
    R->>C: docker run -d, then docker exec: extract, build
    C-->>R: compiler output
    R->>N: events: output (stderr chunks)
    R->>C: docker exec: run / test
    C-->>R: program output
    R->>N: events: stage = running, output (stdout chunks)
    R->>N: event: exited {code, duration_ms, timed_out, truncated}
    R->>N: ack job
    R->>C: docker rm -f
    N-->>W: remaining events
    W-->>B: SSE events, then close

    opt Stop button
        B->>W: POST /runs/{id}/cancel
        W->>N: publish runs.{id}.cancel
        N->>R: cancel
        R->>C: docker rm -f
        R->>N: event: exited {cancelled: true}
    end
```

1. **Submit.** Web validates the project with the shared `codebox-protocol` crate, generates an unguessable run id (UUID v4), publishes the job with `Nats-Msg-Id` set to the run id, so a retried publish isn't queued twice, and publishes a `queued` event so the stream has something to show at once. It answers `202 {run_id}`. If the queue is full, the publish is rejected and web returns 429.
2. **Stream.** The browser opens an `EventSource` on `/runs/{id}/events`. Web serves it with Laravel's `EventStream`, fed by an ordered JetStream consumer filtered to `runs.{id}.events`. Events are stored in the stream, so a browser that connects late, or reconnects with `Last-Event-ID` (the stream sequence), replays everything it missed. The response ends after the final event.
3. **Execute.** A runner pulls a job only when it has a free slot, so extra work waits in the queue instead of being refused, and adding runners adds capacity. It starts one idle container per job and drives it with `docker exec`, one stage at a time (extract → build → run, test-build → test, clippy, or format → export), so each stage has its own timeout, exit code and stage event.
4. **Finish.** The runner publishes the final event, acks the job, and removes the container.
5. **Shutdown.** On SIGTERM a runner stops pulling, finishes its open pull (at most 2 s) and hands back anything it brings (nak), then lets jobs in progress finish. Its stop grace period (75 s) covers the longest job.

### Job lifecycle

```mermaid
stateDiagram-v2
    [*] --> queued: POST /runs
    queued --> expired: not picked up within 2 min
    queued --> building: runner pulls job
    building --> running: build ok (mode run or test)
    building --> exited: build failed, or mode build, clippy or format
    running --> exited: process ends
    building --> timed_out: 45 s
    running --> timed_out: 10 s
    building --> cancelled: Stop
    running --> cancelled: Stop
    building --> failed: runner or docker error
    running --> failed: runner or docker error
    expired --> [*]
    exited --> [*]
    timed_out --> [*]
    cancelled --> [*]
    failed --> [*]
```

`timed_out` and `cancelled` are reported as `exited` events with a flag set; `failed` means the platform broke, not the user's code. A job whose runner dies mid-run is redelivered once; output from the lost attempt may appear before the retry's.

### NATS layout

| Name | Kind | Subjects | Settings | Purpose |
|---|---|---|---|---|
| `RUN_JOBS` | stream | `runs.jobs` | work-queue retention, max age 2 min, max 100 messages (new ones rejected) | The queue. Old jobs expire because their user has given up. |
| `runners` | durable pull consumer on `RUN_JOBS` | | explicit ack, ack wait 90 s with in-progress acks, max deliver 2 | Shared by every runner; each job goes to one. |
| `RUN_EVENTS` | stream | `runs.*.events` | limits retention, memory storage, max age 5 min, max 256 MiB | Replayable per-run event log for SSE. |
| — | core subject | `runs.{id}.cancel` | not stored | Stop requests, heard by the runner that owns the job. |

Services create streams and consumers at startup with idempotent `get_or_create` calls; nothing is configured by hand.

### Messages

Defined once in `crates/protocol` and used by both web and runner. All are JSON. A run id must be a canonical lowercase UUID, which keeps it unguessable and safe to embed in a subject.

```jsonc
// runs.jobs
{ "run_id": "6f1c…", "mode": "run", "channel": "stable", "files": [{ "path": "src/main.rs", "content": "fn main() {}" }] }
// mode: run | build | test | clippy | format
// channel: stable (the default when absent) | nightly

// runs.{id}.events: one of
{ "type": "queued" }                                     // published by web
{ "type": "stage", "stage": "building" }                 // building | running
{ "type": "output", "stream": "stderr", "data": "   Compiling playground…\n" }
{ "type": "formatted", "files": [{ "path": "src/main.rs", "content": "fn main() {}\n" }] }  // format mode: files rustfmt changed
{ "type": "exited", "stage": "running", "code": 0, "duration_ms": 412,
  "timed_out": false, "cancelled": false, "truncated": false }
{ "type": "failed", "reason": "sandbox_start" }
// reason: sandbox_start | sandbox_crashed | unpack | format_unreadable | queue_full
//       | queue_unavailable | no_report | invalid_job
```

Failures are catalogued, never free text: `RunFailure` in `crates/protocol` is the list of reasons, and the browser words each one for people (`failureMessages` in `resources/js/lib/run.svelte.ts`, a `Record` keyed by reason, so a new reason can't ship unworded). The browser streams a run's events as server-sent events named `run` (`RUN_EVENT` on both sides). `POST /runs` refusals carry `StoreError`'s message with a 422, 429 or 503.

Format mode runs `cargo fmt` in the sandbox, then reads `src/` back as a tar stream (capped at 1 MiB) and sends only the files rustfmt changed. The editor applies them only to files that haven't been edited since the request, as a single undoable edit.

The channel picks the toolchain. The sandbox image holds both the pinned stable and a pinned, dated nightly (`NIGHTLY_TOOLCHAIN` in `sandbox/Dockerfile`), each with its own pre-built `target/` directory, because cargo rebuilds every dependency when the compiler changes. The runner starts the job container with `SANDBOX_CHANNEL`, and `sandbox-stage` turns it into `RUSTUP_TOOLCHAIN` and `CARGO_TARGET_DIR`. A single image was measured against a separate nightly image: they come to about the same size (2.8 GB, against 1.85 GB for stable alone), and one image keeps the runner, CI and deploys simple. Warm builds take the same time on either channel. Upgrade nightly like stable: on purpose, by changing the date.

Output is batched (flushed every ~50 ms or 4 KiB) to keep the message count down, and each stream is capped at 64 KiB; the rest is drained and dropped, and `truncated` is set.

## Sandbox

- **Image** (`sandbox/`): Rust plus the allowlisted crates in `sandbox/Cargo.toml`, pre-compiled for `dev` and `test`, running as the unprivileged `sandbox` user.
  - **The image owns the manifest.** A user's `Cargo.toml` is only checked against the allowlist, which `codebox-protocol` embeds from `sandbox/Cargo.toml`, so the two can't drift apart. Builds use the image's manifest and lockfile, so they always hit the warm `target/`.
  - **Files are extracted with fresh mtimes** (`tar -m`). Cargo decides what to rebuild by mtime, so archived timestamps older than the pre-built `target/` would make it run the image's placeholder binary.
- **Container limits**: `--runtime runsc --network none --cap-drop ALL --security-opt no-new-privileges --memory 1g --memory-swap 1g --cpus 1 --ulimit fsize=100MiB --ulimit nofile=1024 --ulimit nproc=256`. Nothing is bind-mounted: source goes in as a tar stream on stdin, so the runner can itself run in a container against the host daemon.
- **Process limit**: gVisor applies cgroup limits (memory, CPU, pids) to its own host process, not to the tasks inside the sandbox, so `--pids-limit` doesn't stop a fork bomb there. gVisor's kernel does enforce `RLIMIT_NPROC`, and per sandbox, so under `runsc` the runner sets `--ulimit nproc=256`. Under `runc` (local dev) it sets `--pids-limit 256` instead, because `RLIMIT_NPROC` counts a user's processes across the whole host.
- **Time limits**: build 45 s, run 10 s, enforced per stage by the runner, which kills the container when a limit is hit.
- **gVisor is enforced.** Docker only starts and manages the containers; the runtime is what isolates them. The default `runc` runs user code on the host kernel, so the runner refuses to start with any runtime other than `runsc` unless `RUNNER_ALLOW_INSECURE_RUNTIME=true`. Only the local compose file sets that, because gVisor is Linux only (#62). CI runs the sandbox and worker tests under `runsc` (#35).
- **Project mapping**: a project is one Cargo package: `Cargo.toml` plus `.rs` modules under `src/`, `src/main.rs` required, at most 50 files and 256 KiB.

## Data model

```mermaid
erDiagram
    projects ||--o{ project_files : contains
    projects ||--o{ projects : "forked into"
    projects {
        string id PK "short nanoid"
        string parent_id FK "nullable"
        string title
        string edition
        timestamp created_at
        string creator_ip_hash
    }
    project_files {
        string project_id PK, FK
        string path PK
        text content
    }
```

Every save creates a new snapshot ID, so links never change. A fork is a save under a new ID with `parent_id` set. Runs aren't stored in Postgres: their events live in NATS for five minutes.

## Routes

| Route | Purpose |
|---|---|
| `GET /` | New project with the starter files |
| `GET /p/{id}` | Editor loaded with a snapshot |
| `POST /p` | Save a snapshot, then redirect to `/p/{new_id}` |
| `POST /runs` | Validate and queue a run; `202 {run_id}`, or 422 / 429 |
| `GET /runs/{id}/events` | SSE stream of the run's events, replayable with `Last-Event-ID` |
| `POST /runs/{id}/cancel` | Stop the run |
| `GET /up` | Health check (built in) |

## Repository layout

```
app/              Laravel for Rust app (Inertia + Svelte pages); see app/AGENTS.md
runner/           Job worker: JetStream consumer + sandbox orchestration
crates/protocol/  Shared job and event types, project validation, crate allowlist
sandbox/          Job image: toolchain + pre-compiled allowlisted crates
deploy/           Production docker compose, Caddyfile, deploy.sh
docs/             This document
compose.yaml (local infra), Taskfile.yml, mprocs.yaml, devbox.json, rust-toolchain.toml
```

## Versions and pinning

- **Rust**: `rust-toolchain.toml` (1.100.1).
- **Node**: pinned to the newest devbox (nixpkgs) version, 26.11.1, in `devbox.json`, `app/.nvmrc` and the Dockerfile. All three must match, or npm writes a lockfile that CI's `npm ci` rejects. Dependabot ignores the node image for this reason.
- **Postgres**: 19 (`postgres:19-alpine`) everywhere. Images for 18+ keep data under `/var/lib/postgresql`.
- **NATS**: `nats:2.15.3-alpine`, client `async-nats` 0.53.
- **TypeScript 7.1 (RC)**: svelte-check's TS 7 support needs content mappers, which arrived in 7.1. A root `"typescript": "$typescript"` npm override is needed because prerelease versions don't match `^7.1.0` peer ranges. The mapper is configured in `tsconfig.svelte.json` because vp's type-aware lint rejects mappers without `--runExternalCode`. Drop the override once 7.1 is stable.

## Local development

One command: `devbox shell` then `task dev`.

```mermaid
flowchart TD
    dev["task dev"] --> setup["setup if missing:<br/>Laravel CLI, app/.env + key,<br/>npm deps, sandbox image"]
    setup --> infra["docker compose up --wait:<br/>Postgres, NATS"]
    infra --> migrate["laravel migrate"]
    migrate --> runner["docker compose up --build runner"]
    runner --> mprocs["mprocs"]
    mprocs --> panes["panes: db, nats, runner,<br/>server, queue, vite"]
    mprocs -- "q" --> stop["docker compose stop"]
```

- devbox provides the toolchain (Rust, Node, go-task, mprocs). Infrastructure runs in Docker (`compose.yaml`).
- Quitting mprocs stops everything, containers included.

| pane | runs |
|---|---|
| `db` | `docker compose logs -f db` (the container is owned by `task dev`) |
| `nats` | `docker compose logs -f nats` |
| `runner` | The runner container (`docker compose up --build` + logs). Restart the pane to rebuild it. Uses `runc` with the insecure-runtime opt-in, since gVisor is Linux only. |
| `server` | `npm run dev:server` (nodemon + `cargo run`) |
| `queue` | `npm run dev:queue` |
| `vite` | `npm run dev:vite` |
| `sandbox-build` | `task sandbox:build`, on demand after changing `sandbox/` |

`task ci` runs exactly what CI runs, with `CI=true`, including the sandbox integration tests. Run it before pushing.

## Release process

```mermaid
flowchart LR
    branch["short-lived branch"] --> pr["pull request"]
    pr --> ci{"CI: Rust, Runner,<br/>Frontend"}
    ci -- "green + squash merge" --> main["main"]
    main --> ci2{"CI on main"}
    ci2 -- green --> images["build arm64 images<br/>push to GHCR (sha tag)"]
    images --> deploy["SSH: deploy.sh sha<br/>pull, migrate, up -d"]
    deploy --> health{"health check"}
    health -- ok --> smoke["smoke test /up"]
    health -- fail --> rollback["roll back to previous tag"]
```

- **Trunk-based.** `main` is protected by the `main trunk` ruleset: a PR is required, the required checks must pass, merges are squash-only, force pushes are blocked, and there is no bypass. Branches are short-lived, and unfinished features ship dark behind config flags.
- **Continuous deployment.** Every green CI run on `main` triggers `deploy.yml`, which builds the images on `ubuntu-24.04-arm`, pushes them to GHCR, and deploys over SSH with automatic rollback. The SSH steps stay off until the repository variable `DEPLOY_ENABLED` is `true`.
