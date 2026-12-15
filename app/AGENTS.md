# Laravel for Rust Application

This is a full-stack Laravel for Rust application with an Inertia + Svelte 5 + TypeScript + Tailwind frontend (swapped from the React starter; pages are `.svelte`).

## Project Layout

The app is the presentation layer of a clean architecture (docs/architecture.md, *Layers*): it holds no business logic and no queries.

- `src/app.rs` — Application configuration (`Application::configure()`), migrations, auth, routing, and middleware.
- `src/services.rs` — The composition root: registers the adapter behind each port the handlers use.
- `src/routes/` — Route definitions (`web.rs`, `stateless.rs`).
- `src/http/handlers/` — One file per feature (`projects.rs`, `runs.rs`), plus `analyzer_files.rs`. Each handler parses the request, calls a use case with injected adapters, and maps the result.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`).
- `src/config/` — Application configuration structs.
- `database/seeders/` — Seeders.
- `database/migrations`, `database/schema` — Symlinks to `../crates/infrastructure/postgres/database/`, where the migrations live, so Laravel's commands (`laravel make:migration`, `schema:dump`) write there.
- `tests/` — HTTP feature tests, one file per handler file (`#[laravel::test]`).
- `../crates/domain/` — Entities, values and rules, shared with the runner. No IO, no framework types.
- `../crates/application/` — The use cases (`projects::share`, `runs::start`, …) and the ports they need.
- `../crates/infrastructure/postgres/` — Postgres adapters (`PgSnapshots`, `PgSharers`), the models (private to it), and the one `database/migrations` and `database/schema`.
- `../crates/infrastructure/nats/` — NATS adapters (`NatsRuns`) and the stream layout.
- `resources/js/pages/` — Inertia Svelte page components.

## Commands

- Run tests: `cargo test` (filter by name, e.g. `cargo test posts`)
- Run app commands: `laravel <command>` (e.g. `laravel route:list`, `laravel list`, `laravel migrate`), or `cargo run -- <command>` if the `laravel` CLI is not installed
- Lint Rust: `cargo clippy --all-targets`
- Format Rust: `cargo fmt`
- Typecheck frontend: `npm run types:check` (svelte-check)
- Lint/format frontend: `npm run check` / `npm run check:fix`
- Build frontend assets: `npm run build` (or `npm run build:ssr` for SSR)

## Conventions

- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—use the `writing-laravel-rust-apps` skill to locate and read the exact Markdown docs for the installed `laravel-rust` version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Put code in its layer, under its feature (docs/architecture.md, *Layers*): a rule in `../crates/domain/src/<feature>.rs`; a use case in `../crates/application/src/<feature>/<use_case>.rs`, with any port it needs in `ports.rs` and a fake in `tests/support`; a query or other IO in the adapter crate for that technology; a route in `src/http/handlers/<feature>.rs`, calling use cases only. A new table is a migration and a model in `../crates/infrastructure/postgres`, behind a port. Clippy refuses the query builder, raw SQL and transactions in the app (`clippy.toml`).
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative abstractions). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.

## Skills

Load the relevant skill under `.agents/skills/` when working on these areas:

- `writing-laravel-rust-apps` — Locating version-matched framework docs, application structure, resource handlers, action functions, and Rust style.
- `database-and-models` — Models, typed queries, relationships, forward-only migrations, schema builder, and factories.
- `validation-and-input` — Typed request bodies (`Valid<T>`), query structs (`Query<T>`), authorization hooks, and custom rules.
- `auth-and-authorization` — Session/request authentication, auth pages, `#[policy]` structs, and permission checks.
- `queues-and-workflows` — Queued jobs, durable workflows, events, listeners, and scheduled tasks.
- `testing-laravel-rust-apps` — Writing feature tests, database/factory/seeder setup, faking subsystems, and testing jobs and scheduled code directly.
- `inertia-frontend` — Building Inertia v3 pages, forms, shared props, and Vite Plus assets. The skill shows React; translate to `@inertiajs/svelte` + Svelte 5 runes.
- `upgrading-laravel-rust` — Upgrading `laravel-rust` to the latest release and applying applicable changes from the bundled `docs/upgrade.md`.
