//! `POST /runs`, `GET /runs/{run}/events` and `POST /runs/{run}/cancel`.

use codebox_protocol::{Channel, File, Mode, RunEvent, RunId};
use laravel::http::sse::{Event, EventStream};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::services::runs::{FOLLOW_DEADLINE, Runs, SubmitError};

#[derive(serde::Deserialize)]
pub struct NewRun {
    pub mode: Mode,
    #[serde(default)]
    pub channel: Channel,
    pub files: Vec<File>,
}

/// Queues a run and answers `202 {run_id}`; the browser then follows its events.
pub async fn store(runs: Inject<Runs>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    // Decoded with serde rather than Laravel's input parsing: the shapes come from codebox-protocol.
    let body = request.content().map(|bytes| bytes.as_ref()).unwrap_or_default();
    let input: NewRun = serde_json::from_slice(body).map_err(|error| {
        laravel::abort_with(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("Invalid run request: {error}"),
        )
    })?;
    match runs.submit(input.mode, input.channel, input.files).await {
        Ok(run_id) => Ok((StatusCode::ACCEPTED, Json(json!({ "run_id": run_id })))),
        Err(error @ SubmitError::Invalid(_)) => {
            Err(laravel::abort_with(StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))
        }
        Err(error @ SubmitError::QueueFull) => {
            Err(laravel::abort_with(StatusCode::TOO_MANY_REQUESTS, error.to_string()))
        }
        Err(error @ SubmitError::Unavailable(_)) => {
            tracing::error!(%error, "queueing a run failed");
            Err(laravel::abort_with(
                StatusCode::SERVICE_UNAVAILABLE,
                "Runs are unavailable right now. Try again shortly.",
            ))
        }
    }
}

/// The run's events as server-sent `run` events, each with its stream sequence as the event id, so a
/// reconnecting browser (`Last-Event-ID`) resumes where it left off. Ends after the final event.
pub async fn events(runs: Inject<Runs>, Params(run): Params<RunId>, request: Request) -> laravel::Result<EventStream> {
    if !runs.exists(&run).await {
        return Err(laravel::abort(StatusCode::NOT_FOUND));
    }
    let after = request.header("last-event-id").and_then(|id| id.parse::<u64>().ok());
    let events = runs
        .follow(&run, after)
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(EventStream::channel(async move |sse| {
        let mut events = std::pin::pin!(events);
        let mut deadline = std::pin::pin!(tokio::time::sleep(FOLLOW_DEADLINE));
        loop {
            tokio::select! {
                next = futures::StreamExt::next(&mut events) => match next {
                    Some(Ok((sequence, event))) => {
                        let last = event.is_final();
                        sse.send(Event::new("run", Json(event)).id(sequence.to_string())).await?;
                        if last {
                            break;
                        }
                    }
                    Some(Err(error)) => return Err(laravel::Error::msg(error)),
                    None => break,
                },
                () = &mut deadline => {
                    let lost = RunEvent::Failed { message: "The run didn't report back in time.".into() };
                    sse.send(Event::new("run", Json(lost))).await?;
                    break;
                }
            }
        }
        Ok(())
    }))
}

/// Asks the runner to stop the run. Accepted even if it already ended.
pub async fn cancel(runs: Inject<Runs>, Params(run): Params<RunId>) -> laravel::Result<StatusCode> {
    runs.cancel(&run)
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    Ok(StatusCode::ACCEPTED)
}
