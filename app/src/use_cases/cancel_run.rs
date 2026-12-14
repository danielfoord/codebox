//! Cancelling a run.

use codebox_protocol::RunId;

use crate::services::runs::{CancelError, Runs};

pub struct CancelRun {
    pub run: RunId,
}

/// Asks the runner to stop the run. A run that already ended is no error.
pub async fn handle(runs: &Runs, command: CancelRun) -> Result<(), CancelError> {
    runs.cancel(&command.run).await
}
