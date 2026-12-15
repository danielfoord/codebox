//! The composition root: which adapter backs each port the handlers use. Handlers take these as `Inject<..>` and hand
//! them to the use cases.

use codebox_nats::NatsRuns;
use codebox_postgres::{PgSharers, PgSnapshots};
use laravel::container::Registrar;

use crate::config::services::Nats;

pub fn register(app: &mut Registrar) {
    // `projects::ports::Snapshots` and `Sharers`.
    app.instance(PgSnapshots);
    app.instance(PgSharers);
    // `runs::ports::RunQueue` and `RunLog`. Connected on first use; a failed connection fails that request and the
    // next one retries.
    app.singleton(async |app| {
        let url = app.config().section::<Nats>().url.clone();
        Ok(NatsRuns::connect(&url).await?)
    });
}
