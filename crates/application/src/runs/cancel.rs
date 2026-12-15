use codebox_domain::RunId;

use super::ports::RunQueue;
use crate::Unavailable;

/// Asks the runner holding the run to stop it. A run that already ended, or never existed, is no error.
pub async fn cancel(queue: &impl RunQueue, run: &RunId) -> Result<(), Unavailable> {
    queue.cancel(run).await
}
