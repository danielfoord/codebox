# Laravel for Rust Application

This is a full-stack Laravel for Rust application with an Inertia + Svelte 5 + TypeScript + Tailwind frontend (swapped from the React starter; pages are `.svelte`).

## Project Layout

- `src/app.rs` — Application configuration (`Application::configure()`), migrations, auth, routing, and middleware.
- `src/routes/` — Route definitions (`web.rs`).
- `src/http/handlers/` — Request handlers organized by resource.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`).
- `src/services.rs` — The composition root: which infrastructure adapter backs each application port, registered in the container.
- `src/config/` — Application configuration structs.
- `database/seeders/` — Seeders.
- `../crates/domain/` — Rules and values: projects, runs, snapshots, sharing. No IO, no framework types.
- `../crates/application/` — Use cases (`use_cases/`, one `handle` per command or query) and the ports (`ports.rs`) they need.
- `../crates/infrastructure/` — Adapters implementing the ports, one crate per technology: `postgres/` (unit of work, repositories, rate limits, addresses, and `records/`, the tables' rows as Laravel models; the only code that queries the database), `nats/` and `docker/`.
- `database/migrations`, `database/schema` — symlinks into `../crates/infrastructure/postgres/database/`, the one home of the migrations.
- `resources/js/pages/` — Inertia Svelte page components.
- `tests/` — Feature and direct component tests (`#[laravel::test]`).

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
- This app is presentation and the composition root: handlers take adapters as `Inject<..>` of the aliases in `src/services.rs` (never an infrastructure type; clippy refuses it) and pass them to use cases in `../crates/application`. Rules go in `../crates/domain`, orchestration in a use case, IO in an adapter in the technology's crate under `../crates/infrastructure` behind a port. A use case begins a unit of work, calls its repositories and commits; the repository ports are the whole application↔database contract. Never call models' finders, the query builder or raw SQL here; clippy enforces this (`clippy.toml`). Add migrations with `laravel make:migration`: it writes through the symlink into `../crates/infrastructure/postgres/database/migrations/`. See docs/architecture.md, *Layers*.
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
