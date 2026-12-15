//! The tables' rows, as Laravel models. Only the repositories use them, mapping rows to and from the domain.

pub mod project;
pub mod user;

pub use project::{Content, Project, ProjectFactory};
pub use user::{User, UserFactory};
