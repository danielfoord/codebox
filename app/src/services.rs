//! The composition root: which infrastructure adapter backs each application port. The only place the app names an
//! adapter; handlers take these as `Inject<..>` and hand them to use cases (docs/architecture.md, *Layers*).

#![allow(clippy::disallowed_types, reason = "the one place that picks adapters")]

use std::time::Duration;

use laravel::container::Registrar;

use crate::config::services::Nats;

// Each alias is named after the port it backs.

/// Units of work, and through them the repositories (`ports::UnitOfWorkFactory`).
pub type UnitOfWorkFactory = codebox_postgres::Database;
/// Per-address counters (`ports::RateLimits`).
pub type RateLimits = codebox_postgres::rate_limits::RateLimits;
/// Address fingerprints (`ports::Addresses`).
pub type Addresses = codebox_postgres::addresses::Addresses;
/// The run queue, event log and cancel requests (`ports::RunQueue`, `RunEvents`, `RunCancellation`).
pub type Runs = codebox_nats::runs::Runs;

/// How long a follower waits for a run to end: set by how long the queue keeps a job.
pub const FOLLOW_DEADLINE: Duration = codebox_nats::runs::FOLLOW_DEADLINE;

pub fn register(app: &mut Registrar) {
    app.instance(UnitOfWorkFactory::default());
    app.instance(RateLimits::default());
    app.instance(Addresses::default());
    // Connected on first use; a failed connection fails that request and the next one retries.
    app.singleton(async |app| {
        let url = app.config().section::<Nats>().url.clone();
        Ok(Runs::connect(&url).await?)
    });
}
