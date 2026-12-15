//! The tables' rows, as Laravel models. Only the stores (such as `projects::store`) query them, mapping rows to and
//! from the domain; clippy refuses a query anywhere else (`clippy.toml`).

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "the models' own definitions and factories"
)]

pub mod project;
pub mod user;

pub use project::{Content, Project, ProjectFactory};
pub use user::{User, UserFactory};
