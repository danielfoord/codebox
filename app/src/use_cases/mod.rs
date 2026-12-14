//! What the application does, one module per use case: each takes a command or query and returns its outcome.
//! HTTP handlers translate requests into them; they reach the database only through [`crate::persistence`].

pub mod open_project;
pub mod share_project;
