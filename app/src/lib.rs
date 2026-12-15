//! The web app: the presentation layer (HTTP, Inertia pages) and its composition root (`services`). Handlers call the
//! application's use cases with the adapters `services` registers (docs/architecture.md, *Layers*).

mod app;
pub mod config;
pub mod http;
pub mod routes;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
mod services;
pub mod testing;

pub use app::{configure, create};
