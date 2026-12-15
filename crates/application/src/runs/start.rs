use codebox_domain::{
    Channel, File, InvalidProject, Mode, Project, RunEvent, RunFailure, RunId, RunRequest,
};

use super::ports::{EnqueueError, RunLog, RunQueue};
use crate::Unavailable;

/// Why a run wasn't started. The messages are shown to the person who asked for the run.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Invalid(#[from] InvalidProject),
    #[error("Too many runs are waiting. Try again in a moment.")]
    QueueFull,
    #[error("Runs are unavailable right now. Try again shortly.")]
    Unavailable(#[source] Unavailable),
}

/// Queues the run, returning its id for following its events. Its event log starts with `queued`, so a follower has
/// something to show before a runner picks the run up; a run that can't be queued ends it with `failed`.
pub async fn start(
    queue: &impl RunQueue,
    log: &impl RunLog,
    mode: Mode,
    channel: Channel,
    files: Vec<File>,
) -> Result<RunId, StartError> {
    Project::validate(files.clone())?;
    let run_id = RunId::generate();
    log.publish(&run_id, &RunEvent::Queued)
        .await
        .map_err(StartError::Unavailable)?;

    let request = RunRequest {
        run_id: run_id.clone(),
        mode,
        channel,
        files,
    };
    if let Err(error) = queue.enqueue(&request).await {
        let (reason, refusal) = match error {
            EnqueueError::Full => (RunFailure::QueueFull, StartError::QueueFull),
            EnqueueError::Unavailable(error) => {
                (RunFailure::QueueUnavailable, StartError::Unavailable(error))
            }
        };
        // Anyone already following the run learns it won't start.
        let _ = log.publish(&run_id, &RunEvent::Failed { reason }).await;
        return Err(refusal);
    }
    Ok(run_id)
}
