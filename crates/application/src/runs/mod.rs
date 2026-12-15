//! Runs: queueing one, following its events, cancelling it, and, on a runner, executing it in a sandbox
//! (docs/architecture.md, *Run pipeline*).

mod cancel;
mod execute;
mod follow;
pub mod ports;
mod start;

pub use cancel::cancel;
pub use execute::execute;
pub use follow::{Update, follow};
pub use start::{StartError, start};
