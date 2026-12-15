//! Following a run: its events from the queue, until it ends or goes silent.

use codebox_protocol::{RunEvent, RunFailure, RunId};
use futures::{Stream, StreamExt, stream};

use crate::services::runs::{FOLLOW_DEADLINE, FollowError, Runs};

pub struct FollowRun {
    pub run: RunId,
    /// The sequence of the last event the follower already has, to resume after it.
    pub after: Option<u64>,
}

/// One of the run's events, with its sequence in the run's stream (none for one this use case made up).
pub struct RunUpdate {
    pub sequence: Option<u64>,
    pub event: RunEvent,
}

/// The run's events after `after`, ending with its final event. A run silent past [`FOLLOW_DEADLINE`] ends with a
/// `NoReport` failure instead. `None` when there's no such run.
pub async fn handle(
    runs: &Runs,
    query: FollowRun,
) -> Result<Option<impl Stream<Item = Result<RunUpdate, FollowError>> + Send + use<>>, FollowError> {
    if !runs.exists(&query.run).await {
        return Ok(None);
    }
    let events = Box::pin(runs.follow(&query.run, query.after).await?);
    let deadline = Box::pin(tokio::time::sleep(FOLLOW_DEADLINE));
    let updates = stream::unfold(
        (events, deadline, false),
        |(mut events, mut deadline, ended)| async move {
            if ended {
                return None;
            }
            tokio::select! {
                next = events.next() => match next? {
                    Ok((sequence, event)) => {
                        let last = event.is_final();
                        Some((Ok(RunUpdate { sequence: Some(sequence), event }), (events, deadline, last)))
                    }
                    Err(error) => Some((Err(error), (events, deadline, true))),
                },
                () = deadline.as_mut() => {
                    let lost = RunUpdate { sequence: None, event: RunEvent::Failed { reason: RunFailure::NoReport } };
                    Some((Ok(lost), (events, deadline, true)))
                }
            }
        },
    );
    Ok(Some(updates))
}
