//! Runs over NATS JetStream: the run queue, each run's event log and cancel requests, for web and the runners
//! ([`NatsRuns`]), and where they travel ([`setup`]).

mod runs;
pub mod setup;

pub use runs::{ConnectError, NatsRuns};
