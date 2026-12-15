//! `POST /runs`, `GET /runs/{run}/events` and `POST /runs/{run}/cancel`.

use codebox_domain::{Channel, File, Mode, RunId};
use codebox_nats::{FOLLOW_DEADLINE, Runs};
use futures::StreamExt;
use laravel::http::sse::{Event, EventStream};
use laravel::prelude::*;

use crate::runs::StartError;

/// The name of the server-sent events a run streams. resources/js/lib/run.svelte.ts listens for it.
pub const RUN_EVENT: &str = "run";
/// The header a reconnecting `EventSource` sends with the id of the last event it received.
const LAST_EVENT_ID: &str = "last-event-id";

#[derive(serde::Deserialize)]
pub struct NewRun {
    pub mode: Mode,
    #[serde(default)]
    pub channel: Channel,
    pub files: Vec<File>,
}

#[derive(serde::Serialize)]
pub struct Queued {
    pub run_id: RunId,
}

/// Why `POST /runs` refused a run. The messages are shown to the person who asked for it.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("Invalid run request: {0}")]
    Malformed(#[from] serde_json::Error),
    #[error(transparent)]
    Start(#[from] StartError),
}

impl StoreError {
    fn status(&self) -> StatusCode {
        match self {
            StoreError::Malformed(_) | StoreError::Start(StartError::Invalid(_)) => StatusCode::UNPROCESSABLE_ENTITY,
            StoreError::Start(StartError::QueueFull) => StatusCode::TOO_MANY_REQUESTS,
            StoreError::Start(StartError::Unavailable(_)) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    fn refuse(self) -> laravel::Error {
        let status = self.status();
        if status.is_server_error() {
            tracing::error!(error = ?self, "queueing a run failed");
        }
        laravel::abort_with(status, self.to_string())
    }
}

/// Queues a run and answers `202 {run_id}`; the browser then follows its events.
pub async fn store(runs: Inject<Runs>, request: Request) -> laravel::Result<(StatusCode, Json<Queued>)> {
    // Decoded with serde rather than Laravel's input parsing: the shapes are the domain's.
    let body = request.content().map(|bytes| bytes.as_ref()).unwrap_or_default();
    let input: NewRun = serde_json::from_slice(body).map_err(|error| StoreError::from(error).refuse())?;
    let run_id = crate::runs::start(&runs, input.mode, input.channel, input.files)
        .await
        .map_err(|error| StoreError::from(error).refuse())?;
    Ok((StatusCode::ACCEPTED, Json(Queued { run_id })))
}

/// The run's events as server-sent `run` events, each with its stream sequence as the event id, so a
/// reconnecting browser (`Last-Event-ID`) resumes where it left off. Ends after the final event.
pub async fn events(runs: Inject<Runs>, Params(run): Params<RunId>, request: Request) -> laravel::Result<EventStream> {
    let after = request.header(LAST_EVENT_ID).and_then(|id| id.parse::<u64>().ok());
    if !runs.exists(&run).await {
        return Err(laravel::abort(StatusCode::NOT_FOUND));
    }
    let log = runs.follow(&run, after).await?;

    Ok(EventStream::channel(async move |sse| {
        let mut updates = std::pin::pin!(crate::runs::follow(log, FOLLOW_DEADLINE));
        while let Some(update) = updates.next().await {
            let update = update?;
            let event = Event::new(RUN_EVENT, Json(update.event));
            let event = match update.sequence {
                Some(sequence) => event.id(sequence.to_string()),
                None => event,
            };
            sse.send(event).await?;
        }
        Ok(())
    }))
}

/// Asks the runner to stop the run. Accepted even if it already ended.
pub async fn cancel(runs: Inject<Runs>, Params(run): Params<RunId>) -> laravel::Result<StatusCode> {
    runs.cancel(&run).await?;
    Ok(StatusCode::ACCEPTED)
}
