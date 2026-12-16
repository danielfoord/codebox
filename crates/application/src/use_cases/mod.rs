//! What Codebox does, one module per use case: each `handle`s a command or query with the ports it needs and
//! returns its outcome.

pub mod cancel_run;
pub mod execute_run;
pub mod follow_run;
pub mod open_project;
pub mod share_project;
pub mod start_project;
pub mod start_run;
