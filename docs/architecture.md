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
- **Not Laravel's queues or broadcasting.** A run needs a job handed to a worker, its output streamed to the browser in order with replay after a reconnect, and a cancel that reaches the one worker running it; rust-analyzer needs a live two-way channel. Laravel's queue covers only the hand-off (and its database driver polls). Broadcasting goes through Reverb, which serves only development locally and is a managed Laravel Cloud service in production, delivers through queued jobs that can arrive out of order, and keeps no history to replay. Neither can signal a job in progress. NATS does all four in one small self-hosted service. It also keeps the runner, which holds the Docker socket (root on the host), a separate binary: a Laravel queue worker is the app itself, with the database credentials and app key alongside.
- **Persistence: immutable snapshots** with short share IDs, plus fork. Sharing and forking never need an account. Accounts are planned for saving projects to come back to; the `users` table from the starter is kept for them (see *Data model*).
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

## Code intelligence (rust-analyzer)

Completions, hover, signature help, go-to-definition and inline diagnostics come from a real rust-analyzer, one per editor session, running in a sandbox container like a run's. The browser speaks LSP over a WebSocket; web relays it through NATS to the runner that owns the container. Web still never touches docker, and the runner still listens on nothing.

```mermaid
flowchart LR
    browser["Monaco + LSP client"]
    web["web<br/>WebSocket relay"]
    nats[["NATS core<br/>lsp.{session}.*"]]
    runner["runner<br/>analyzer pool"]
    ra["analyzer container<br/>gVisor, no network<br/>rust-analyzer on stdio"]

    browser -- "ws: /analyzer/{channel}<br/>one JSON-RPC message per frame" --> web
    web -- "lsp.start (request)<br/>lsp.{session}.in" --> nats
    runner -- "lsp.{session}.out<br/>lsp.{session}.alive" --> nats
    runner -- "docker exec -i" --> ra
```

Measured in the sandbox image (runc, 1 CPU): loading and indexing the allowlisted crates (2.3 M lines) takes 8–12 s and ~1.07 GB; once indexed, a completion takes 0.02–0.12 s.

### Decisions

| Question | Decision | Why |
|---|---|---|
| Where the WebSocket ends | **web**: `GET /analyzer/{channel}` takes hyper's `OnUpgrade` and runs tokio-tungstenite on it | Laravel's own WebSockets are Reverb: the Pusher protocol, server-to-browser broadcasts, and managed hosting in production. LSP needs a raw two-way socket, and Laravel for Rust serves connections with upgrades enabled. The runner can't take it: it has no inbound port, by design. |
| How web reaches the analyzer | **NATS core** subjects, not JetStream | LSP traffic is live and worthless after the fact; a lost session is restarted, not replayed. Runners stay horizontally scalable and inbound-free. |
| Browser client | **Our own**: a small JSON-RPC connection and the LSP types the editor uses (`resources/js/lib/analyzer.ts`), registering Monaco providers (`analyzer-monaco.ts`). No new dependencies | `monaco-languageclient` needs `monaco-editor` replaced with `@codingame/monaco-vscode-editor-api` (an npm override of the whole editor), which puts our Monarch grammar, themes and bundle size at risk for five features. |
| Who speaks for the client | **The runner** sends `initialize`, declares the client's capabilities and answers `workspace/configuration` | A warm analyzer is initialized before anyone asks for it, so the runner answers the browser's `initialize` with the stored result. Owning the settings also means a browser can't point `check.overrideCommand` at an arbitrary program. |
| What the analyzer sees | The image's `/playground` workspace. Sources travel through LSP (`didOpen`/`didChange`/`didClose`), and the runner writes them to `src/` before passing on each `didSave` | The image owns `Cargo.toml` (see *Sandbox*), so every session has the same dependency graph and only sources need syncing. rust-analyzer resolves `mod` declarations against files it only knows through `didOpen`, but `cargo check` reads the disk. |
| Check command | **clippy**, on the image's own `target/` | The image already ran clippy, so the first check is warm (a cold `cargo check` doubled the time to ready). Each container has its own copy of `target/`, so checks never contend with runs. |
| Start-up | **A warm pool**: each runner keeps indexed analyzers ready | Every session's workspace is identical, so an analyzer indexed ahead of time is interchangeable. A container serves one session and is then destroyed, never reused. |
| Channel | The analyzer runs on the session's channel (stable or nightly), with `rust-analyzer` and `rust-src` installed for both toolchains | A stable analyzer flags nightly feature gates as errors (E0554). Only stable has a warm pool; nightly sessions start cold. |

### Session lifecycle

1. **Start.** The editor opens the socket on its first focus or edit, not on page load, and shows *rust-analyzer starting…* in the status bar. Web creates an unguessable session id, subscribes to the session's subjects, and sends `lsp.start {session, channel}` as a NATS request to the `analyzers` queue group. A runner with a free slot subscribes too, replies `started`, and claims a warm analyzer or starts one; a full runner refuses, and web asks again, up to three times.
2. **Sync.** The client sends `initialize`, which the runner answers, then `didOpen` for every `src/**/*.rs` file, `didChange` (the whole text) on every edit, and `didOpen`/`didClose` as files come and go. The client diffs the workspace against what it has sent, so typing, rustfmt, new files and resets all take the same path. Monaco's model URIs (`file:///src/main.rs`) map to `file:///playground/src/main.rs`. *rust-analyzer indexing…* turns into *rust-analyzer ready* when rust-analyzer reports itself quiescent (`experimental/serverStatus`); a warm analyzer's status is replayed at once.
3. **Relay.** Each WebSocket text frame is one JSON-RPC message. Web forwards frames to `lsp.{session}.in` and `lsp.{session}.out` to the socket without reading them. The runner turns them into LSP's stdio framing (`Content-Length`) and back.
4. **Diagnostics.** rust-analyzer's own diagnostics arrive as you type. The client sends `didSave` after 1.5 s without edits (and once after opening); the runner writes the sources to the container and passes it on, and rust-analyzer runs clippy, whose errors (type mismatches among them) arrive as more diagnostics.
5. **Stop.** On the first of: the socket closes; 10 min without a message from the browser; 2 h total. The runner removes the container and refills the pool.

### Liveness and limits

- The runner publishes `lsp.{session}.alive` every 10 s from the moment it accepts a session, launch included. Web closes the socket with `lost` if it hears nothing for 30 s. The runner stops a session whose browser has been silent past the idle limit, so a crashed web can't leak analyzers.
- **Per container:** 1.5 GB memory (the index alone is ~1.07 GB), 1 CPU, no network, gVisor, otherwise the same caps as a run.
- **Containers end with their runner.** Every container carries the label `codebox.runner=<RUNNER_NAME>`. After its jobs drain on shutdown, the runner removes all of its own and waits for docker to finish: dropping a container only starts a `docker rm`, which dies with the runner's process. On startup it removes any its name left behind (a kill, an OOM, a reboot). Runners sharing a Docker daemon need different names.
- **Per runner:** `RUNNER_ANALYZERS` sessions (default 6) plus `RUNNER_ANALYZER_POOL` warm ones (default 1). On the 24 GB VM that is about 10 GB alongside two runs.
- **Per socket:** 1 MiB per message (NATS's default `max_payload`, less headroom) and 100 messages a second (a keystroke sends a change and a completion request, and cancellations besides). **Per address:** 2 open sessions.
- The socket only accepts our own `Origin`: browsers don't apply CORS or CSRF protection to WebSockets.

### What it executes

rust-analyzer runs build scripts and proc macros, but only those of the allowlisted crates, pre-built into the image. A project can't add its own: only `src/**/*.rs` reaches the sandbox and the image's manifest is used, so there is no `build.rs` and no proc-macro crate of the user's. Clippy compiles user code but never runs it. The container is still gVisor-isolated with no network, as if it did.

### Failure modes

Every way a session ends is catalogued, like run failures: `AnalyzerFailure` in `crates/protocol`, sent as the reason of a WebSocket close with code 4000 (the application range), and worded for people by `analyzerMessages` in the client. The editor keeps working without the analyzer in all of them.

| Reason | When | Client |
|---|---|---|
| `capacity` | No runner had a free slot after three asks | *rust-analyzer is busy right now*; tries again on activity, a minute later at the earliest |
| `idle` | 10 min without a message | Quietly off; restarts on the next focus or edit |
| `lifetime` | 2 h total | Quietly off; restarts on the next focus or edit |
| `crashed` | rust-analyzer exited, was OOM-killed, or didn't start | *rust-analyzer stopped*; one automatic restart, then a Restart button |
| `lost` | No heartbeat for 30 s (the runner died) | Reconnects with backoff (2 s doubling to 60 s); files are re-sent |
| `unavailable` | No runner answered, or NATS is unreachable from web | Reconnects with backoff |
| `too_many_sessions` | The address already has 2 sessions open | A Restart button |
| `over_limit` | A message over 1 MiB, or over 100 a second | A Restart button |

A socket that drops without a reason (a deploy, the network) reconnects with backoff to a new session. A new session is cheap with the warm pool, so sessions aren't resumed.

### Testing

- **Runner integration** (`runner/tests/analyzer.rs`, Docker and NATS, gVisor in CI): through NATS, a session completes `std::coll`, hovers and goes to a definition in a file the analyzer only knows through `didOpen`, and reports clippy's type error after a save; a full runner refuses; a killed container ends the session as `crashed`.
- **App** (`app/tests/analyzer.rs`): the relay against a fake runner over real NATS: messages pass both ways in order, the runner's reason closes the socket, a full runner is retried, no runner is `unavailable`, a silent one `lost`, an oversized message `over_limit` and stops the runner; requests that aren't upgrades, or come from another origin, are refused.
- **Client** (`analyzer.test.ts`): close reasons, URIs, JSON-RPC routing and cancellation, sync (opens, changes, closes, the save delay) and the recovery table.
- **E2E** (Playwright): a type error gets a squiggle, hovering a function shows its signature, and typing `std::coll` offers `collections`.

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

`users` (the starter's table: name, email, password) is migrated but unused until accounts arrive; how projects belong to users is designed with that feature.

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
