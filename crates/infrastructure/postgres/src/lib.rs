//! Postgres, through Laravel for Rust: the projects ports ([`PgSnapshots`], [`PgSharers`]), and the tables, their
//! models and migrations ([`setup`]). The only code that queries the database: the models are private to this crate.

mod models;
mod projects;
pub mod setup;

pub use projects::{PgSharers, PgSnapshots};
