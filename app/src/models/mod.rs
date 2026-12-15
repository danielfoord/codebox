#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "#[model] generates the finders here, and factories create test rows"
)]

mod project;
mod user;

pub use project::{ID_LENGTH, Project, ProjectFactory, Snapshot, is_project_id};
pub use user::{User, UserFactory};
