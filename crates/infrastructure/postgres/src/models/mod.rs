//! The tables' rows, as Laravel models. Private to this crate: only its adapters query them, mapping rows to and from
//! the domain.

mod project;
mod user;

pub use project::{Content, Project};
pub use user::User;
