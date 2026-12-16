//! Following a run: its events, until it ends or goes silent.

use std::time::Duration;

use codebox_domain::{RunEvent, RunFailure, RunId};
use futures::stream::BoxStream;
use futures::{StreamExt, stream};

use crate::ports::{PortError, RunEvents};

pub struct FollowRun {
    pub run: RunId,
    /// The sequence of the last event the follower already has, to resume after it.
    pub after: Option<u64>,
    /// How long to wait for the run to end before reporting it lost: the longest it can be queued and run.
    pub deadline: Duration,
}

/// One of the run's events, with its sequence in the run's log (none for one this use case made up).
pub struct RunUpdate {
    pub sequence: Option<u64>,
    pub event: RunEvent,
}

/// The run's events after `after`, ending with its final event. A run silent past the deadline ends with a
/// `NoReport` failure instead. `None` when there's no such run.
pub async fn handle<E: RunEvents>(
    events: &E,
    query: FollowRun,
) -> Result<Option<BoxStream<'static, Result<RunUpdate, PortError>>>, PortError> {
    if !events.exists(&query.run).await {
        return Ok(None);
    }
    let log = Box::pin(events.follow(&query.run, query.after).await?);
    let deadline = Box::pin(tokio::time::sleep(query.deadline));
    let updates = stream::unfold(
        (log, deadline, false),
        |(mut log, mut deadline, ended)| async move {
            if ended {
                return None;
            }
            tokio::select! {
                next = log.next() => match next? {
                    Ok((sequence, event)) => {
                        let last = event.is_final();
                        Some((Ok(RunUpdate { sequence: Some(sequence), event }), (log, deadline, last)))
                    }
                    Err(error) => Some((Err(error), (log, deadline, true))),
                },
                () = deadline.as_mut() => {
                    let lost = RunUpdate { sequence: None, event: RunEvent::Failed { reason: RunFailure::NoReport } };
                    Some((Ok(lost), (log, deadline, true)))
                }
            }
        },
    );
    Ok(Some(updates.boxed()))
}
