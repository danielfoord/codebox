//! Starting a run: queueing the project for a runner (docs/architecture.md, *Run pipeline*).

use codebox_domain::{
    Channel, File, InvalidProject, Mode, Project, RunEvent, RunFailure, RunId, RunRequest,
};

use crate::ports::{EnqueueError, PortError, RunEvents, RunQueue};

pub struct StartRun {
    pub mode: Mode,
    pub channel: Channel,
    pub files: Vec<File>,
}

/// Why a run wasn't started. The messages are shown to the person who asked for the run.
#[derive(Debug, thiserror::Error)]
pub enum StartRunError {
    #[error(transparent)]
    Invalid(#[from] InvalidProject),
    #[error("Too many runs are waiting. Try again in a moment.")]
    QueueFull,
    #[error("Runs are unavailable right now. Try again shortly.")]
    Unavailable(#[source] PortError),
}

/// Queues the run, returning its id for following its events. Its event log starts with `queued`, so a follower
/// has something to show before a runner picks the run up; a run that can't be queued ends it with `failed`.
pub async fn handle(
    queue: &impl RunQueue,
    events: &impl RunEvents,
    command: StartRun,
) -> Result<RunId, StartRunError> {
    Project::validate(command.files.clone())?;
    let run_id = RunId::generate();
    events
        .publish(&run_id, &RunEvent::Queued)
        .await
        .map_err(StartRunError::Unavailable)?;

    let request = RunRequest {
        run_id: run_id.clone(),
        mode: command.mode,
        channel: command.channel,
        files: command.files,
    };
    if let Err(error) = queue.enqueue(&request).await {
        let (reason, refusal) = match error {
            EnqueueError::Full => (RunFailure::QueueFull, StartRunError::QueueFull),
            EnqueueError::Unavailable(error) => (
                RunFailure::QueueUnavailable,
                StartRunError::Unavailable(error),
            ),
        };
        // Anyone already following the run learns it won't start.
        let _ = events.publish(&run_id, &RunEvent::Failed { reason }).await;
        return Err(refusal);
    }
    Ok(run_id)
}
