//! Starting a run: queueing the project for a runner (docs/architecture.md, *Run pipeline*).

use codebox_protocol::{Channel, File, Mode, RunId};

use crate::services::runs::{Runs, SubmitError};

pub struct StartRun {
    pub mode: Mode,
    pub channel: Channel,
    pub files: Vec<File>,
}

/// Queues the run, returning its id for following its events.
pub async fn handle(runs: &Runs, command: StartRun) -> Result<RunId, SubmitError> {
    runs.submit(command.mode, command.channel, command.files).await
}
