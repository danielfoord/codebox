//! Cancelling a run.

use codebox_domain::RunId;

use crate::ports::{PortError, RunCancellation};

pub struct CancelRun {
    pub run: RunId,
}

/// Asks the runner holding the run to stop it. A run that already ended is no error.
pub async fn handle(
    cancellation: &impl RunCancellation,
    command: CancelRun,
) -> Result<(), PortError> {
    cancellation.request(&command.run).await
}
