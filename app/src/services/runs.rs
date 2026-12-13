//! Queues runs for the runners and replays their events, through NATS JetStream.
//! See docs/architecture.md, *Run pipeline*.

use std::time::Duration;

use async_nats::jetstream::consumer::{DeliverPolicy, pull};
use async_nats::jetstream::context::PublishError;
use async_nats::jetstream::{self, ErrorCode, stream::Stream as JetStream};
use codebox_protocol::nats::{JOB_MAX_AGE, JOBS_SUBJECT, cancel_subject, ensure_streams, events_subject};
use codebox_protocol::{Channel, File, InvalidProject, Mode, Project, RunEvent, RunFailure, RunId, RunJob};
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
#[error("couldn't connect to NATS at {url}")]
pub struct ConnectError {
    url: String,
    #[source]
    source: async_nats::Error,
}

/// Why a run wasn't queued. The messages are shown to the person who asked for the run.
#[derive(Debug, thiserror::Error)]
pub enum SubmitError {
    #[error(transparent)]
    Invalid(#[from] InvalidProject),
    #[error("Too many runs are waiting. Try again in a moment.")]
    QueueFull,
    #[error("Runs are unavailable right now. Try again shortly.")]
    Unavailable(#[source] PublishError),
}

impl From<PublishError> for SubmitError {
    fn from(error: PublishError) -> Self {
        // The jobs stream discards new jobs when full, and JetStream refuses the publish as a failed store.
        let full = std::error::Error::source(&error)
            .and_then(|source| source.downcast_ref::<jetstream::Error>())
            .is_some_and(|refusal| refusal.error_code() == ErrorCode::STREAM_STORE_FAILED);
        if full {
            SubmitError::QueueFull
        } else {
            SubmitError::Unavailable(error)
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("asking the runner to stop the run failed")]
pub struct CancelError(#[source] async_nats::Error);

/// Why a run's events couldn't be followed.
#[derive(Debug, thiserror::Error)]
pub enum FollowError {
    #[error("subscribing to the run's events failed")]
    Subscribe(#[source] async_nats::Error),
    #[error("receiving a run event failed")]
    Receive(#[source] async_nats::Error),
    #[error("a run event could not be decoded")]
    Decode(#[from] serde_json::Error),
}

impl Runs {
    pub async fn connect(url: &str) -> Result<Self, ConnectError> {
        let connected = async {
            let client = async_nats::connect(url).await?;
            let js = jetstream::new(client.clone());
            let (_jobs, events) = ensure_streams(&js).await?;
            Ok::<_, async_nats::Error>(Self { client, js, events })
        };
        connected.await.map_err(|source| ConnectError {
            url: url.to_owned(),
            source,
        })
    }

    /// Validates the project and queues it. Its event log starts with `queued`, so a follower has
    /// something to show before a runner picks the job up.
    pub async fn submit(&self, mode: Mode, channel: Channel, files: Vec<File>) -> Result<RunId, SubmitError> {
        Project::validate(files.clone())?;
        let run_id = RunId::generate();
        self.publish_event(&run_id, &RunEvent::Queued).await?;

        let job = RunJob {
            run_id: run_id.clone(),
            mode,
            channel,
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
            let error = SubmitError::from(error);
            let reason = if matches!(error, SubmitError::QueueFull) {
                RunFailure::QueueFull
            } else {
                RunFailure::QueueUnavailable
            };
            // Anyone already following the run learns it won't start.
            let _ = self.publish_event(&run_id, &RunEvent::Failed { reason }).await;
            return Err(error);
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
    /// `after`, so a follower that connects late misses nothing. The stream doesn't end on its own:
    /// stop reading after the final event (`RunEvent::is_final`).
    pub async fn follow(
        &self,
        run: &RunId,
        after: Option<u64>,
    ) -> Result<impl Stream<Item = Result<(u64, RunEvent), FollowError>> + Send + use<>, FollowError> {
        let deliver_policy = match after {
            Some(sequence) => DeliverPolicy::ByStartSequence {
                start_sequence: sequence + 1,
            },
            None => DeliverPolicy::All,
        };
        let subscribed = async {
            let consumer = self
                .events
                .create_consumer(pull::OrderedConfig {
                    filter_subject: events_subject(run),
                    deliver_policy,
                    ..Default::default()
                })
                .await?;
            Ok::<_, async_nats::Error>(consumer.messages().await?)
        };
        let messages = subscribed.await.map_err(FollowError::Subscribe)?;

        Ok(messages.map(|message| {
            let message = message.map_err(|error| FollowError::Receive(error.into()))?;
            let sequence = message.info().map_err(FollowError::Receive)?.stream_sequence;
            let event: RunEvent = serde_json::from_slice(&message.payload)?;
            Ok((sequence, event))
        }))
    }

    /// Asks the runner holding the job to stop it. Harmless if the run already ended.
    pub async fn cancel(&self, run: &RunId) -> Result<(), CancelError> {
        let sent = async {
            self.client.publish(cancel_subject(run), "".into()).await?;
            self.client.flush().await?;
            Ok::<_, async_nats::Error>(())
        };
        sent.await.map_err(CancelError)
    }

    async fn publish_event(&self, run: &RunId, event: &RunEvent) -> Result<(), SubmitError> {
        let payload = serde_json::to_vec(event).expect("events always serialize");
        let published = async { self.js.publish(events_subject(run), payload.into()).await?.await };
        published.await.map(drop).map_err(SubmitError::Unavailable)
    }
}
