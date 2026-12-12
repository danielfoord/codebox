//! Queues runs for the runners and replays their events, through NATS JetStream.
//! See docs/architecture.md, *Run pipeline*.

use std::time::Duration;

use async_nats::jetstream::consumer::{DeliverPolicy, pull};
use async_nats::jetstream::{self, stream::Stream as JetStream};
use codebox_protocol::nats::{JOB_MAX_AGE, JOBS_SUBJECT, cancel_subject, ensure_streams, events_subject};
use codebox_protocol::{File, InvalidProject, Mode, Project, RunEvent, RunId, RunJob};
use futures::{Stream, StreamExt};

/// How long a follower waits for a run to finish: the longest it can sit in the queue, plus the
/// longest a runner can spend on it, plus slack. A run silent for that long is reported as lost.
pub const FOLLOW_DEADLINE: Duration = Duration::from_secs(JOB_MAX_AGE.as_secs() + 90);

pub struct Runs {
    client: async_nats::Client,
    js: jetstream::Context,
    events: JetStream,
}

#[derive(Debug, thiserror::Error)]
pub enum SubmitError {
    #[error(transparent)]
    Invalid(#[from] InvalidProject),
    #[error("Too many runs are waiting. Try again in a moment.")]
    QueueFull,
    #[error("The run queue is unavailable: {0}")]
    Unavailable(String),
}

impl Runs {
    pub async fn connect(url: &str) -> Result<Self, async_nats::Error> {
        let client = async_nats::connect(url).await?;
        let js = jetstream::new(client.clone());
        let (_jobs, events) = ensure_streams(&js).await?;
        Ok(Self { client, js, events })
    }

    /// Validates the project and queues it. Its event log starts with `queued`, so a follower has
    /// something to show before a runner picks the job up.
    pub async fn submit(&self, mode: Mode, files: Vec<File>) -> Result<RunId, SubmitError> {
        Project::validate(files.clone())?;
        let run_id = RunId::generate();
        self.publish_event(&run_id, &RunEvent::Queued).await?;

        let job = RunJob {
            run_id: run_id.clone(),
            mode,
            files,
        };
        let mut headers = async_nats::HeaderMap::new();
        // Deduplicates a retried publish within the stream's duplicate window.
        headers.insert(async_nats::header::NATS_MESSAGE_ID, run_id.as_str());
        let payload = serde_json::to_vec(&job).expect("jobs always serialize");
        let queued = async {
            self.js
                .publish_with_headers(JOBS_SUBJECT, headers, payload.into())
                .await?
                .await
        };
        if let Err(error) = queued.await {
            let failure = if error.to_string().contains("maximum messages exceeded") {
                SubmitError::QueueFull
            } else {
                SubmitError::Unavailable(error.to_string())
            };
            // Anyone already following the run learns it won't start.
            let _ = self
                .publish_event(
                    &run_id,
                    &RunEvent::Failed {
                        message: failure.to_string(),
                    },
                )
                .await;
            return Err(failure);
        }
        Ok(run_id)
    }

    /// Whether the run has any events left: false for unknown runs and runs whose events expired.
    pub async fn exists(&self, run: &RunId) -> bool {
        self.events
            .get_last_raw_message_by_subject(&events_subject(run))
            .await
            .is_ok()
    }

    /// The run's events with their stream sequence numbers, from the start or from just after
    /// `after`, ending with the final event. A follower that connects late misses nothing.
    pub async fn follow(
        &self,
        run: &RunId,
        after: Option<u64>,
    ) -> Result<impl Stream<Item = Result<(u64, RunEvent), String>> + Send + use<>, async_nats::Error> {
        let deliver_policy = match after {
            Some(sequence) => DeliverPolicy::ByStartSequence {
                start_sequence: sequence + 1,
            },
            None => DeliverPolicy::All,
        };
        let messages = self
            .events
            .create_consumer(pull::OrderedConfig {
                filter_subject: events_subject(run),
                deliver_policy,
                ..Default::default()
            })
            .await?
            .messages()
            .await?;

        let events = messages.map(|message| {
            let message = message.map_err(|error| error.to_string())?;
            let sequence = message.info().map_err(|error| error.to_string())?.stream_sequence;
            let event: RunEvent = serde_json::from_slice(&message.payload).map_err(|error| error.to_string())?;
            Ok((sequence, event))
        });
        // Stop after the final event; an error ends the stream too.
        let mut done = false;
        Ok(events.take_while(move |item| {
            let keep = !done;
            done = match item {
                Ok((_, event)) => event.is_final(),
                Err(_) => true,
            };
            std::future::ready(keep)
        }))
    }

    /// Asks the runner holding the job to stop it. Harmless if the run already ended.
    pub async fn cancel(&self, run: &RunId) -> Result<(), async_nats::Error> {
        self.client.publish(cancel_subject(run), "".into()).await?;
        self.client.flush().await?;
        Ok(())
    }

    async fn publish_event(&self, run: &RunId, event: &RunEvent) -> Result<(), SubmitError> {
        let payload = serde_json::to_vec(event).expect("events always serialize");
        let published = async { self.js.publish(events_subject(run), payload.into()).await?.await };
        published
            .await
            .map(drop)
            .map_err(|error| SubmitError::Unavailable(error.to_string()))
    }
}
