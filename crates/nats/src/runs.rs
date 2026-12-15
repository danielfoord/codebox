use std::time::Duration;

use async_nats::jetstream::consumer::{DeliverPolicy, pull};
use async_nats::jetstream::context::PublishError;
use async_nats::jetstream::{self, ErrorCode, stream::Stream as JetStream};
use codebox_domain::{RunEvent, RunId, RunRequest};
use futures::{Stream, StreamExt};

use crate::{JOB_MAX_AGE, JOBS_SUBJECT, cancel_subject, ensure_streams, events_subject};

/// How long a follower waits for a run to finish: the longest it can sit in the queue, plus the
/// longest a runner can spend on it, plus slack. A run silent for that long is reported as lost.
pub const FOLLOW_DEADLINE: Duration = Duration::from_secs(JOB_MAX_AGE.as_secs() + 90);

/// The run queue, each run's event log, and cancel requests. Cheap to clone: clones share the connection.
#[derive(Clone)]
pub struct Runs {
    client: async_nats::Client,
    js: jetstream::Context,
    jobs: JetStream,
    events: JetStream,
}

#[derive(Debug, thiserror::Error)]
#[error("couldn't connect to NATS at {url}")]
pub struct ConnectError {
    url: String,
    #[source]
    source: async_nats::Error,
}

/// Why a run request wasn't queued, or an event wasn't published.
#[derive(Debug, thiserror::Error)]
pub enum PublishFailed {
    #[error("the run queue is full")]
    QueueFull,
    #[error("NATS refused the message")]
    Unavailable(#[source] PublishError),
}

impl From<PublishError> for PublishFailed {
    fn from(error: PublishError) -> Self {
        // The jobs stream discards new jobs when full, and JetStream refuses the publish as a failed store.
        let full = std::error::Error::source(&error)
            .and_then(|source| source.downcast_ref::<jetstream::Error>())
            .is_some_and(|refusal| refusal.error_code() == ErrorCode::STREAM_STORE_FAILED);
        if full {
            PublishFailed::QueueFull
        } else {
            PublishFailed::Unavailable(error)
        }
    }
}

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

#[derive(Debug, thiserror::Error)]
#[error("sending the cancel request failed")]
pub struct CancelError(#[source] async_nats::Error);

impl Runs {
    /// Connects and creates the streams if they don't exist.
    pub async fn connect(url: &str) -> Result<Self, ConnectError> {
        Self::connect_with(url, async_nats::ConnectOptions::new()).await
    }

    /// Like [`Runs::connect`], with options such as retrying until NATS is reachable.
    pub async fn connect_with(
        url: &str,
        options: async_nats::ConnectOptions,
    ) -> Result<Self, ConnectError> {
        let connected = async {
            let client = options.connect(url).await?;
            let js = jetstream::new(client.clone());
            let (jobs, events) = ensure_streams(&js).await?;
            Ok::<_, async_nats::Error>(Self {
                client,
                js,
                jobs,
                events,
            })
        };
        connected.await.map_err(|source| ConnectError {
            url: url.to_owned(),
            source,
        })
    }

    pub fn client(&self) -> &async_nats::Client {
        &self.client
    }

    /// The run queue, for a runner's consumer.
    pub fn jobs(&self) -> &JetStream {
        &self.jobs
    }

    /// Queues the request for a runner. A retried publish of the same run is queued once.
    pub async fn enqueue(&self, request: &RunRequest) -> Result<(), PublishFailed> {
        let mut headers = async_nats::HeaderMap::new();
        // Deduplicates a retried publish within the stream's duplicate window.
        headers.insert(async_nats::header::NATS_MESSAGE_ID, request.run_id.as_str());
        let payload = serde_json::to_vec(request).expect("run requests always serialize");
        let queued = async {
            self.js
                .publish_with_headers(JOBS_SUBJECT, headers, payload.into())
                .await?
                .await
        };
        queued.await.map(drop).map_err(PublishFailed::from)
    }

    /// Appends `event` to the run's event log, where followers read it.
    pub async fn publish(&self, run: &RunId, event: &RunEvent) -> Result<(), PublishFailed> {
        let payload = serde_json::to_vec(event).expect("events always serialize");
        let published = async {
            self.js
                .publish(events_subject(run), payload.into())
                .await?
                .await
        };
        published
            .await
            .map(drop)
            .map_err(PublishFailed::Unavailable)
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
    ) -> Result<impl Stream<Item = Result<(u64, RunEvent), FollowError>> + Send + use<>, FollowError>
    {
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
            let sequence = message
                .info()
                .map_err(FollowError::Receive)?
                .stream_sequence;
            let event: RunEvent = serde_json::from_slice(&message.payload)?;
            Ok((sequence, event))
        }))
    }

    /// Asks the runner holding the run to stop it. Core NATS: only that runner listens, and a run that
    /// already ended is no error.
    pub async fn cancel(&self, run: &RunId) -> Result<(), CancelError> {
        let sent = async {
            self.client.publish(cancel_subject(run), "".into()).await?;
            self.client.flush().await?;
            Ok::<_, async_nats::Error>(())
        };
        sent.await.map_err(CancelError)
    }
}
