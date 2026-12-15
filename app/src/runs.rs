//! Runs: queueing one for a runner, and following its events (docs/architecture.md, *Run pipeline*).

use std::time::Duration;

use codebox_domain::{Channel, File, InvalidProject, Mode, Project, RunEvent, RunFailure, RunId, RunRequest};
use codebox_nats::{PublishFailed, Runs};
use futures::{Stream, StreamExt, stream};

/// Why a run wasn't started. The messages are shown to the person who asked for the run.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Invalid(#[from] InvalidProject),
    #[error("Too many runs are waiting. Try again in a moment.")]
    QueueFull,
    #[error("Runs are unavailable right now. Try again shortly.")]
    Unavailable(#[source] PublishFailed),
}

/// Queues the run, returning its id for following its events. Its event log starts with `queued`, so a follower has
/// something to show before a runner picks the run up; a run that can't be queued ends it with `failed`.
pub async fn start(runs: &Runs, mode: Mode, channel: Channel, files: Vec<File>) -> Result<RunId, StartError> {
    Project::validate(files.clone())?;
    let run_id = RunId::generate();
    runs.publish(&run_id, &RunEvent::Queued)
        .await
        .map_err(StartError::Unavailable)?;

    let request = RunRequest {
        run_id: run_id.clone(),
        mode,
        channel,
        files,
    };
    if let Err(error) = runs.enqueue(&request).await {
        let (reason, refusal) = match error {
            PublishFailed::QueueFull => (RunFailure::QueueFull, StartError::QueueFull),
            unavailable => (RunFailure::QueueUnavailable, StartError::Unavailable(unavailable)),
        };
        // Anyone already following the run learns it won't start.
        let _ = runs.publish(&run_id, &RunEvent::Failed { reason }).await;
        return Err(refusal);
    }
    Ok(run_id)
}

/// One of a run's events, with its sequence in the run's log: none for the `NoReport` failure [`follow`] makes up.
#[derive(Debug, PartialEq)]
pub struct Update {
    pub sequence: Option<u64>,
    pub event: RunEvent,
}

/// A run's event log as a follower sees it: ends after the final event, or, if the run goes silent for longer than
/// `deadline`, with a `NoReport` failure.
pub fn follow<E>(
    log: impl Stream<Item = Result<(u64, RunEvent), E>> + Send + 'static,
    deadline: Duration,
) -> impl Stream<Item = Result<Update, E>> + Send + 'static
where
    E: Send + 'static,
{
    let state = (Box::pin(log), Box::pin(tokio::time::sleep(deadline)), false);
    stream::unfold(state, |(mut log, mut deadline, ended)| async move {
        if ended {
            return None;
        }
        let update = tokio::select! {
            next = log.next() => match next? {
                Ok((sequence, event)) => {
                    let last = event.is_final();
                    return Some((Ok(Update { sequence: Some(sequence), event }), (log, deadline, last)));
                }
                Err(error) => Err(error),
            },
            () = deadline.as_mut() => Ok(Update {
                sequence: None,
                event: RunEvent::Failed { reason: RunFailure::NoReport },
            }),
        };
        Some((update, (log, deadline, true)))
    })
}
