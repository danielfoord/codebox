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
- **Not Laravel's queues or broadcasting.** A run needs a job handed to a worker, its output streamed to the browser in order with replay after a reconnect, and a cancel that reaches the one worker running it; Laravel's queue covers only the hand-off (and its database driver polls). Broadcasting goes through Reverb, which serves only development locally and is a managed Laravel Cloud service in production, delivers through queued jobs that can arrive out of order, and keeps no history to replay. Neither can signal a job in progress. NATS does all three in one small self-hosted service. It also keeps the runner, which holds the Docker socket (root on the host), a separate binary: a Laravel queue worker is the app itself, with the database credentials and app key alongside.
- **A fixed resource budget.** The server's cost has a ceiling that doesn't grow with visitors: nothing starts a process per visitor or session, and work that can happen in the browser does (rust-analyzer, see *Code intelligence*). Under more load than the budget covers, the service degrades (runs queue, then are refused with 429) rather than growing.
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
    W->>W: validate (codebox-domain)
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
    R->>N: event: exited {code, duration_ms, timed_out, out_of_memory, truncated}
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

1. **Submit.** Web validates the project with the shared `codebox-domain` crate, generates an unguessable run id (UUID v4), publishes the job with `Nats-Msg-Id` set to the run id, so a retried publish isn't queued twice, and publishes a `queued` event so the stream has something to show at once. It answers `202 {run_id}`. If the queue is full, the publish is rejected and web returns 429.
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
    building --> out_of_memory: 1 GiB
    running --> out_of_memory: 1 GiB
    building --> cancelled: Stop
    running --> cancelled: Stop
    building --> failed: runner or docker error
    running --> failed: runner or docker error
    expired --> [*]
    exited --> [*]
    timed_out --> [*]
    out_of_memory --> [*]
    cancelled --> [*]
    failed --> [*]
```

`timed_out`, `out_of_memory` and `cancelled` are reported as `exited` events with a flag set, and no exit code; `failed` means the platform broke, not the user's code. A job whose runner dies mid-run is redelivered once; output from the lost attempt may appear before the retry's.

### NATS layout

| Name | Kind | Subjects | Settings | Purpose |
|---|---|---|---|---|
| `RUN_JOBS` | stream | `runs.jobs` | work-queue retention, max age 2 min, max 100 messages (new ones rejected) | The queue. Old jobs expire because their user has given up. |
| `runners` | durable pull consumer on `RUN_JOBS` | | explicit ack, ack wait 90 s with in-progress acks, max deliver 2 | Shared by every runner; each job goes to one. |
| `RUN_EVENTS` | stream | `runs.*.events` | limits retention, memory storage, max age 5 min, max 256 MiB | Replayable per-run event log for SSE. |
| — | core subject | `runs.{id}.cancel` | not stored | Stop requests, heard by the runner that owns the job. |

Services create streams and consumers at startup with idempotent `get_or_create` calls; nothing is configured by hand.

### Messages

Defined once in `crates/domain` and used by both web and runner: the run request, the events and the failures. All are JSON. A run id must be a canonical lowercase UUID, which keeps it unguessable and safe to embed in a subject.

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
  "timed_out": false, "cancelled": false, "out_of_memory": false, "truncated": false }
{ "type": "failed", "reason": "sandbox_start" }
// reason: sandbox_start | sandbox_crashed | unpack | format_unreadable | queue_full
//       | queue_unavailable | no_report | invalid_job
```

Failures are catalogued, never free text: `RunFailure` in `crates/domain` is the list of reasons, and the browser words each one for people (`failureMessages` in `resources/js/lib/run.svelte.ts`, a `Record` keyed by reason, so a new reason can't ship unworded). The browser streams a run's events as server-sent events named `run` (`RUN_EVENT` on both sides). `POST /runs` refusals carry `StoreError`'s message with a 422, 429 or 503.

Format mode runs `cargo fmt` in the sandbox, then reads `src/` back as a tar stream (capped at 1 MiB) and sends only the files rustfmt changed. The editor applies them only to files that haven't been edited since the request, as a single undoable edit.

The channel picks the toolchain. The sandbox image holds both the pinned stable and a pinned, dated nightly (`NIGHTLY_TOOLCHAIN` in `sandbox/Dockerfile`), each with its own pre-built `target/` directory, because cargo rebuilds every dependency when the compiler changes. The runner starts the job container with `SANDBOX_CHANNEL`, and `sandbox-stage` turns it into `RUSTUP_TOOLCHAIN` and `CARGO_TARGET_DIR`. A single image was measured against a separate nightly image: they come to about the same size (2.8 GB, against 1.85 GB for stable alone), and one image keeps the runner, CI and deploys simple. Warm builds take the same time on either channel. Upgrade nightly like stable: on purpose, by changing the date.

Output is batched (flushed every ~50 ms or 4 KiB) to keep the message count down, and each stream is capped at 64 KiB; the rest is drained and dropped, and `truncated` is set.

## Code intelligence (rust-analyzer)

Completions, hover, signature help, go-to-definition and inline diagnostics come from a real rust-analyzer, compiled to WebAssembly and running in a Web Worker in the visitor's own tab. The server only serves static files: rust-analyzer costs it no process, memory or CPU per visitor, so it scales with the CDN-able bytes, not with sessions.

```mermaid
flowchart LR
    editor["Monaco + LSP client<br/>analyzer.svelte.ts"]
    worker["Web Worker<br/>rust-analyzer (wasm)"]
    files[("public/analyzer/<br/>module, crate graph,<br/>source packs")]

    editor -- "postMessage<br/>one JSON-RPC message each" --> worker
    worker -- "fetch once, then cached" --> files
```

### What ships

`crates/analyzer` builds two things (`task analyzer:build`, the `analyzer` stage of `app/Dockerfile`):

- **The module**: rust-analyzer's `ra_ap_*` crates and a small language server over them (`src/server.rs`), compiled to `wasm32-unknown-unknown` with wasm-bindgen bindings (`src/wasm.rs`). The browser has no threads, file system or clock, so it builds with `--cfg no_salsa_async_drops` and a 16 MiB stack, applies changes without timing them, and two `ra_ap` crates carry one-line patches (`crates/analyzer/patches/README.md`).
- **The packs**: `extract` loads the sandbox's project exactly as rust-analyzer does (build scripts run, so `include!(concat!(env!("OUT_DIR"), ...))` works), on the sandbox's toolchain, and writes the crate graph (`graph-*.json`: crates, cfgs, env, dependencies) and one pack of sources per library: the standard library and each crate. Only files a crate's module tree reaches are kept, and build machine paths become virtual ones (`/rustlib`, `/registry`, `/playground`).

Every file is named by a hash of its content, and `manifest.json` names the current ones, so everything but the manifest caches for good. The build also compresses each file once, at brotli's and gzip's strongest levels, and `GET /analyzer/{file}` (`handlers/analyzer_files.rs`, ahead of `public/`) sends the copy the browser accepts, so serving costs no CPU; hashed files are marked immutable. A first visit downloads about 4.8 MB for the standard library alone (2.6 MB of it the module), 7.4 MB with every crate; later visits download nothing. On the VM's 10 TB a month of free egress, that is about two million first visits.

### Decisions

| Question | Decision | Why |
|---|---|---|
| Where rust-analyzer runs | **In the browser** | The first design ran one rust-analyzer per editor session in a sandbox container: 1.5 GB each, six per runner. That's a server cost that grows with visitors, which Codebox can't afford (see *Decisions*). In the browser the cost is the visitor's, and the service has nothing to run out of. |
| Which crates load | The standard library, plus the allowlisted crates the project's `Cargo.toml` lists (`dependencyNames` in `cargo.ts`), with what they depend on | Loading all of them takes about twice as long and twice the memory. A changed dependency list reloads rust-analyzer 1.5 s after `Cargo.toml` settles; the packs come from the browser's cache. |
| Proc macros | **Not expanded.** Proc-macro crates load (so `#[derive(Serialize)]` resolves) and report expansion as disabled, which the server doesn't show | Expanding means running native code. Without it rust-analyzer can't see derived impls; `disable_experimental` keeps that from turning into false errors (*`Serialize` is not implemented*). |
| Toolchain | Stable's standard library for both channels | The packs come from one toolchain. Nightly-only APIs may show as unknown; runs and builds are unaffected. |
| `cargo check` | None | It needs a compiler. rust-analyzer's own diagnostics (type mismatches, unresolved names, missing modules, and so on) cover what the editor shows; the full compiler runs with Build and Run. |
| Browser client | **Our own**: a small JSON-RPC connection and the LSP types the editor uses (`resources/js/lib/analyzer.ts`), registering Monaco providers (`analyzer-monaco.ts`). No new dependencies | `monaco-languageclient` needs `monaco-editor` replaced with `@codingame/monaco-vscode-editor-api`, which puts our Monarch grammar, themes and bundle size at risk for five features. |

### Lifecycle

1. **Start.** The editor starts the worker on its first focus or edit, not on page load, and shows *rust-analyzer loading…*. The worker fetches the manifest, the module and the packs the project needs, and builds rust-analyzer's database; messages sent meanwhile wait (`AnalyzerHost`).
2. **Sync.** The client sends `initialize`, then `didOpen` for every `src/**/*.rs` file, `didChange` (the whole text) on every edit, and `didOpen`/`didClose` as files come and go. The client diffs the workspace against what it has sent, so typing, rustfmt, new files and resets all take the same path. Files are `file:///playground/src/...` to rust-analyzer.
3. **Diagnostics.** 200 ms after changes settle the worker publishes diagnostics for every open file, with the version they describe; the client drops any for text that has since changed. The first ones index the standard library and crates, after which `experimental/serverStatus` says quiescent and the status bar shows *rust-analyzer ready*.
4. **Stop.** When the editor goes away the worker is terminated, and its memory with it.

Measured in Chrome on an M-series Mac: loading and indexing the standard library alone takes about 5 s and 350 MB; with five crates 9 s and 600 MB; with all fifteen 11 s and 700 MB. Then an edit's diagnostics take a few milliseconds and a completion about 0.1 s. At 4× CPU throttling (a slow phone) the first take about 20 s.

### Failure modes

Catalogued like run failures (`AnalyzerFailure`, worded by `analyzerMessages`). The editor keeps working without rust-analyzer in all of them.

| Reason | When | Client |
|---|---|---|
| `download` | A file failed to download (the network; a deploy between the manifest and the rest) | *Couldn't download rust-analyzer*; retries with backoff (2 s doubling to 60 s) |
| `crashed` | rust-analyzer panicked or ran out of memory, or the worker failed | *rust-analyzer stopped*; one automatic restart, then a Restart button |
| `unsupported` | The browser has no Web Workers or WebAssembly | Says so; a Restart button |

### Testing

- **Server** (`crates/analyzer/tests/server.rs`, native): JSON-RPC in and out. Without the standard library: capabilities and readiness, a type error with its document version, completion, hover, go-to-definition and signature help, modules as files come and go, UTF-16 positions. Over the built packs (`--include-ignored`): the standard library, and serde, serde_json and tokio with their derives and attributes raising no false errors.
- **Client** (`analyzer.test.ts`, `cargo.test.ts`): URIs, JSON-RPC routing and cancellation, the worker's queueing, debounce and crash handling, sync (opens, changes, closes, reloads on new dependencies), the recovery table, and reading dependencies from `Cargo.toml`.
- **E2E** (Playwright, the real worker): a type error gets a squiggle, hovering a function shows its signature, typing `std::coll` offers `collections`, every edit is seen, and a crate `Cargo.toml` lists is known.

## Sandbox

- **Image** (`sandbox/`): Rust plus the allowlisted crates in `sandbox/Cargo.toml`, pre-compiled for `dev` and `test`, running as the unprivileged `sandbox` user.
  - **The image owns the manifest.** A user's `Cargo.toml` is only checked against the allowlist, which `codebox-domain` embeds from `sandbox/Cargo.toml`, so the two can't drift apart. Builds use the image's manifest and lockfile, so they always hit the warm `target/`.
  - **Files are extracted with fresh mtimes** (`tar -m`). Cargo decides what to rebuild by mtime, so archived timestamps older than the pre-built `target/` would make it run the image's placeholder binary.
- **Container limits**: `--runtime runsc --network none --cap-drop ALL --security-opt no-new-privileges --memory 1g --memory-swap 1g --cpus 1 --ulimit fsize=100MiB --ulimit nofile=1024 --ulimit nproc=256`. Nothing is bind-mounted: source goes in as a tar stream on stdin, so the runner can itself run in a container against the host daemon. Containers aren't started with `--rm`: one that dies stays until the runner removes it, so the runner can still ask Docker why. The sandbox suite (`crates/infrastructure/docker/tests/sandbox.rs`, run under `runsc` in CI) checks each limit, and that a job sees only the image's environment and its own processes, as a user with no capabilities.
- **Memory limit**: past 1 GiB the run ends as `out_of_memory`, which the runner reads from Docker (`State.OOMKilled`). Under `runc` the kernel kills the program and the container lives on; under `runsc` the limit applies to gVisor's own host process, so the whole sandbox is killed, and its `docker exec` reports gVisor's lost connection on stderr. Either way the next job gets a new container.
- **Process limit**: gVisor applies cgroup limits (memory, CPU, pids) to its own host process, not to the tasks inside the sandbox, so `--pids-limit` doesn't stop a fork bomb there. gVisor's kernel does enforce `RLIMIT_NPROC`, and per sandbox, so under `runsc` the runner sets `--ulimit nproc=256`. Under `runc` (local dev) it sets `--pids-limit 256` instead, because `RLIMIT_NPROC` counts a user's processes across the whole host.
- **Time limits**: build 45 s, run 10 s, enforced per stage by the runner, which kills the container when a limit is hit.
- **Containers end with their runner.** Every container carries the label `codebox.runner=<RUNNER_NAME>`. After its jobs drain on shutdown, the runner removes all of its own and waits for docker to finish: dropping a container only starts a `docker rm`, which dies with the runner's process. On startup it removes any its name left behind (a kill, an OOM, a reboot). Runners sharing a Docker daemon need different names.
- **gVisor is enforced.** Docker only starts and manages the containers; the runtime is what isolates them. The default `runc` runs user code on the host kernel, so the runner refuses to start with any runtime other than `runsc` unless `RUNNER_ALLOW_INSECURE_RUNTIME=true`. Only the local compose file sets that, because gVisor is Linux only (#62). CI runs the sandbox and worker tests under `runsc` (#35).
- **Project mapping**: a project is one Cargo package: `Cargo.toml` plus `.rs` modules under `src/`, `src/main.rs` required, at most 50 files and 256 KiB.

## Layers

Clean architecture: dependencies point inwards, and each layer is a crate, so the compiler enforces the direction.

```mermaid
flowchart LR
    app["app<br/>presentation + composition root"] --> application
    app --> postgres
    app --> nats
    runner["runner<br/>composition root"] --> nats
    runner --> docker
    postgres["codebox-postgres<br/>crates/infrastructure/postgres"] --> application
    nats["codebox-nats<br/>crates/infrastructure/nats"] --> application
    docker["codebox-docker<br/>crates/infrastructure/docker"] --> application
    application["codebox-application<br/>crates/application"] --> domain["codebox-domain<br/>crates/domain"]
    postgres --> db[(Postgres)]
    nats --> bus[(NATS)]
    docker --> engine[(Docker + gVisor)]
```

- **Domain** (`crates/domain`, codebox-domain) is the rules and values, with no IO and no framework:
  - projects: what a valid one is (`Project::validate`, the limits, the crate allowlist embedded from `sandbox/Cargo.toml`), channels and modes;
  - runs: `RunId`, `RunRequest`, `RunEvent`, `RunFailure`, and each stage's time and output limits;
  - snapshots: the content hash and id format;
  - sharing: the per-address allowance and the daily cap.
- **Application** (`crates/application`, codebox-application) is what Codebox does, one module per use case under `use_cases/`, each with a `handle`: starting, sharing and opening a project; starting, following, cancelling and executing a run. Execute-run is the runner's: it validates the request (the runner doesn't trust the queue), drives the project through the sandbox's steps within the limits, and publishes the run's events in order. The use cases depend on the domain and on **ports** (`ports.rs`), traits for what they need from outside: `UnitOfWorkFactory` → `UnitOfWork` → `ProjectRepository`; `RunQueue`, `RunEvents`, `RunCancellation`; `RateLimits`, `Addresses`; `Sandbox` → `Container` → `StepProcess`. Ports speak domain types and return `PortError`, never a framework's error. The crate has no Laravel, NATS or Docker dependency, so a use case can't reach them.
- **Infrastructure** (`crates/infrastructure/`) implements the ports, and holds no rules. One crate per technology, so each binary builds only the adapters it uses: the runner doesn't build Laravel or Postgres, and the app doesn't build Docker.
  - `postgres` (codebox-postgres, the app's): the database, below, and `rate_limits` and `addresses`: counters in the cache store, and keyed hashes of addresses;
  - `nats` (codebox-nats, both): the NATS layout (subjects, streams and their limits, setup), `Runs` (the run queue, event log and cancel requests) and, for runners, the job consumer (`Worker`), which hands each request to execute-run and keeps its delivery alive;
  - `docker` (codebox-docker, the runner's): the sandbox, Docker containers under gVisor.
- **The app** (`app/`) is presentation and the composition root. `src/services.rs` is the one place that picks an adapter for each port, each alias named after the port it backs (`UnitOfWorkFactory`, `RateLimits`, `Addresses`, `Runs`), and registers it in the container; the repositories come with the unit of work, so they need no registration of their own. A handler takes the adapters as `Inject<..>`, turns a request into a use case's command or query, and turns the outcome into a page, redirect or error. Clippy refuses an adapter type named anywhere else (`disallowed-types` in `app/clippy.toml`). Serving rust-analyzer's files is static asset serving, not a use case, and stays in its handler.
- **The runner** (`runner/`) is a composition root only: it reads its configuration, checks the runtime isolates user code, and runs the `Worker` on the Docker sandbox.
- **Persistence** (`crates/infrastructure/postgres/`):
  - **The unit of work** owns one transaction. A use case that writes runs its work through `ports::transact`, which commits when the work returns `Ok` and rolls back when it returns `Err`, refusals included, so a share refused half-way leaves nothing behind. A unit dropped unfinished is rolled back too.
  - **Repositories** are reached only through the unit of work, and run every query inside its transaction. They take and return domain types, and the port traits they implement are the whole contract between the application and the database.
  - **The records** (`src/records/`: `ProjectRecord`, `UserRecord`) are the tables' rows as Laravel models, not the domain's entities: the repositories map them to and from the domain. **The migrations** live beside them (`database/migrations/`), and nowhere else; the app registers them (`codebox_postgres::migrations()`). `app/database/migrations` and `app/database/schema` are symlinks to them, so `laravel make:migration` and `schema:dump` write there.
  - **Enforcement:** Clippy refuses model queries, the query builder, raw SQL and transactions anywhere in the app (`app/clippy.toml`). Only seeders and tests that check what reached a table are exempt.

## Data model

```mermaid
erDiagram
    projects ||--o{ projects : "changed into"
    projects {
        string id PK "10 letters and digits"
        string parent_id FK "nullable: the snapshot it was changed from"
        jsonb content "channel and files"
        string content_hash UK "SHA-256 of channel and files, sorted by path"
        int bytes "size of the files"
        string creator_ip_hash "SHA-256 of APP_KEY and the address"
        timestamp created_at
    }
```

`users` (the starter's table: name, email, password) is migrated but unused until accounts arrive; how projects belong to users is designed with that feature.

A snapshot is read and written whole, so its files live in one `jsonb` column rather than a `project_files` table, and it has no title or edition: nothing sets a title, and the edition is in `Cargo.toml`. Runs aren't stored in Postgres: their events live in NATS for five minutes.

### Persistence

Snapshots are immutable and kept forever, so a link never changes or expires. Sharing the same channel and files again returns the existing snapshot's link; a share of an opened snapshot that changed records it as `parent_id`. `POST /p` validates the project as a run would (`codebox_domain::Project::validate`) and refuses, as a `share` error on the editor, when:

| Limit | Value | Why |
|---|---|---|
| New snapshots per address | 10 a minute, 200 an hour | Bursts of sharing fit; a script filling the disk doesn't. Re-sharing existing content stores nothing and isn't counted. Counters live in the cache store. |
| New snapshot bytes, everyone | 1 GiB in any 24 hours | The cap on the database's growth: at most ~365 GB a year if it were always reached. Real use is far below it (a project is at most 256 KiB, typically ~1 KiB). |

Each share costs one indexed lookup by hash, and for a new snapshot a sum over the last day's rows and one insert: no per-visitor process or memory. The address is stored only as a keyed hash, for cleaning up abuse.

The app trusts `X-Forwarded-For` from any proxy (`trust_proxies(["*"])`), since only Caddy can reach it; otherwise every visitor would share Caddy's address and its limits.

The run event stream and rust-analyzer's files are routed outside the `web` group (`routes/stateless.rs`): they need no session, and one loading between a redirect and its page would consume the errors the redirect flashed.

## Routes

| Route | Purpose |
|---|---|
| `GET /` | New project with the starter files |
| `GET /p/{id}` | Editor loaded with a snapshot; 404 for unknown ids |
| `POST /p` | Save a snapshot (or find the identical one), then redirect to `/p/{id}`; refusals return to the editor as a `share` error |
| `POST /runs` | Validate and queue a run; `202 {run_id}`, or 422 / 429 |
| `GET /runs/{id}/events` | SSE stream of the run's events, replayable with `Last-Event-ID` |
| `POST /runs/{id}/cancel` | Stop the run |
| `GET /analyzer/{file}` | rust-analyzer's files, precompressed (see *Code intelligence*) |
| `GET /up` | Health check (built in) |

## Repository layout

```
app/              Laravel for Rust app (Inertia + Svelte pages); see app/AGENTS.md
runner/           Job worker: configuration and wiring of the infrastructure's consumer and sandbox
crates/domain/          Domain: projects, runs, snapshots, sharing; rules only, no IO
crates/application/     Use cases and the ports they need
crates/infrastructure/  Adapters, a crate per technology: postgres (unit of work, repositories, records,
                        migrations), nats (run queue, events, worker), docker (sandbox)
crates/analyzer/  rust-analyzer for the browser: wasm language server, and `extract`, which packs sources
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

## Observability

Traces go over OTLP/HTTP to Jaeger. In development, `compose.yaml` runs it as one all-in-one container with in-memory storage: a restart clears it. The UI is at http://localhost:16686. Production gets the same once the deploy lands.

```mermaid
flowchart LR
    web["web: POST /runs span<br/>(+ DB, cache spans)"] -- "traceparent in the<br/>runs.jobs message headers" --> job["runner: job span"]
    job --> stages["stage spans:<br/>extract, build, run…"]
    web -. OTLP/HTTP .-> jaeger[("Jaeger")]
    job -. OTLP/HTTP .-> jaeger
```

- **web** uses Laravel for Rust's `opentelemetry` feature. Every request, query and cache operation is a span, and the exporter is configured by `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_SERVICE_NAME` (`codebox-web`) in `app/.env`.
- **runner** sets up the same exporter itself (`runner/src/telemetry.rs`), named `codebox-runner`. With no endpoint set it only logs.
- **One trace per run.** `Runs::enqueue` writes the W3C trace context (`traceparent`, `tracestate`) into the job message's headers, and the worker makes it the parent of the `job` span (`crates/infrastructure/nats/src/trace_context.rs`). A run's trace therefore runs from the browser's request to each sandbox stage. Each `stage` span records its step and how it ended (`exited` with its code, `timed_out`, `cancelled` or `out_of_memory`).
- **Logs** are still written to stderr. A log line inside a span is also exported as an event of that span, so Jaeger shows a job's "started" and "finished" lines in place. Laravel exports only its own whitelisted fields, and leaves libraries' lines, such as SQLx's statements, out of the export.

## Local development

One command: `devbox shell` then `task dev`.

```mermaid
flowchart TD
    dev["task dev"] --> setup["setup if missing:<br/>Laravel CLI, app/.env + key,<br/>npm deps, sandbox image"]
    setup --> infra["docker compose up --wait:<br/>Postgres, NATS, Jaeger"]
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
