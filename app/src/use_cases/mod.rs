//! What the application does, one module per use case: each `handle`s a command or query and returns its
//! outcome. HTTP handlers translate requests into them. They reach the database only through
//! [`crate::persistence`], and everything else (NATS, rate limits) through [`crate::services`].

pub mod cancel_run;
pub mod follow_run;
pub mod open_project;
pub mod share_project;
pub mod start_project;
pub mod start_run;
