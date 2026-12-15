use codebox_domain::runs::limits::FOLLOW;
use codebox_domain::{RunEvent, RunFailure, RunId};
use futures::{Stream, StreamExt, stream};

use super::ports::RunLog;
use crate::Unavailable;

/// One of a run's events, with its sequence in the run's log: none for the `NoReport` failure [`follow`] makes up.
#[derive(Debug, PartialEq)]
pub struct Update {
    pub sequence: Option<u64>,
    pub event: RunEvent,
}

/// The run's events from the start or from just after `after`, as a follower sees them: ending after the final event,
/// or, if the run goes silent for longer than [`FOLLOW`], with a `NoReport` failure. `None` for a run with no events:
/// unknown, or expired.
pub async fn follow(
    log: &impl RunLog,
    run: &RunId,
    after: Option<u64>,
) -> Result<Option<impl Stream<Item = Result<Update, Unavailable>> + Send + 'static>, Unavailable> {
    if !log.exists(run).await {
        return Ok(None);
    }
    let events = log.follow(run, after).await?;

    let state = (
        Box::pin(events),
        Box::pin(tokio::time::sleep(FOLLOW)),
        false,
    );
    Ok(Some(stream::unfold(
        state,
        |(mut events, mut deadline, ended)| async move {
            if ended {
                return None;
            }
            let update = tokio::select! {
                next = events.next() => match next? {
                    Ok((sequence, event)) => {
                        let last = event.is_final();
                        return Some((Ok(Update { sequence: Some(sequence), event }), (events, deadline, last)));
                    }
                    Err(error) => Err(error),
                },
                () = deadline.as_mut() => Ok(Update {
                    sequence: None,
                    event: RunEvent::Failed { reason: RunFailure::NoReport },
                }),
            };
            Some((update, (events, deadline, true)))
        },
    )))
}
