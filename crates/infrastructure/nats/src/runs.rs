//! Runs over NATS JetStream: the run queue, each run's event log, and cancel requests. Which events to publish
//! when is the use cases' business.

use std::time::Duration;

use async_nats::jetstream::consumer::{DeliverPolicy, pull};
use async_nats::jetstream::context::PublishError;
use async_nats::jetstream::{self, ErrorCode, stream::Stream as JetStream};
use codebox_application::ports::{EnqueueError, PortError, RunCancellation, RunEvents, RunQueue};
use codebox_domain::{RunEvent, RunId, RunRequest};
use futures::{Stream, StreamExt};

use super::{
    JOB_MAX_AGE, JOBS_SUBJECT, cancel_subject, ensure_streams, events_subject, trace_context,
};

/// How long a follower waits for a run to finish: the longest it can sit in the queue, plus the
/// longest a runner can spend on it, plus slack. A run silent for that long is reported as lost.
pub const FOLLOW_DEADLINE: Duration = Duration::from_secs(JOB_MAX_AGE.as_secs() + 90);

#[derive(Clone)]
pub struct Runs {
    pub(super) client: async_nats::Client,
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

impl Runs {
    /// Connects, failing if NATS is unreachable.
    pub async fn connect(url: &str) -> Result<Self, ConnectError> {
        Self::connect_with(url, async_nats::ConnectOptions::new()).await
    }

    pub(super) async fn connect_with(
        url: &str,
        options: async_nats::ConnectOptions,
    ) -> Result<Self, ConnectError> {
        let connected = async {
            let client = options.connect(url).await?;
            let js = jetstream::new(client.clone());
            let (_jobs, events) = ensure_streams(&js).await?;
            Ok::<_, async_nats::Error>(Self { client, js, events })
        };
        connected.await.map_err(|source| ConnectError {
            url: url.to_owned(),
            source,
        })
    }

    pub(super) fn jetstream(&self) -> &jetstream::Context {
        &self.js
    }
}

/// Tells a full queue from a broken one: the jobs stream discards new jobs when full, and JetStream refuses the
/// publish as a failed store.
pub fn enqueue_error(error: PublishError) -> EnqueueError {
    let full = std::error::Error::source(&error)
        .and_then(|source| source.downcast_ref::<jetstream::Error>())
        .is_some_and(|refusal| refusal.error_code() == ErrorCode::STREAM_STORE_FAILED);
    if full {
        EnqueueError::Full
    } else {
        EnqueueError::Unavailable(PortError::new(error))
    }
}

impl RunQueue for Runs {
    /// A retried publish of the same run is queued once.
    async fn enqueue(&self, request: &RunRequest) -> Result<(), EnqueueError> {
        let mut headers = async_nats::HeaderMap::new();
        // Deduplicates a retried publish within the stream's duplicate window.
        headers.insert(async_nats::header::NATS_MESSAGE_ID, request.run_id.as_str());
        // The runner's job span continues this request's trace.
        trace_context::inject(&mut headers);
        let payload = serde_json::to_vec(request).expect("run requests always serialize");
        let queued = async {
            self.js
                .publish_with_headers(JOBS_SUBJECT, headers, payload.into())
                .await?
                .await
        };
        queued.await.map(drop).map_err(enqueue_error)
    }
}

impl RunEvents for Runs {
    async fn publish(&self, run: &RunId, event: &RunEvent) -> Result<(), PortError> {
        let payload = serde_json::to_vec(event).expect("events always serialize");
        let published = async {
            self.js
                .publish(events_subject(run), payload.into())
                .await?
                .await
        };
        published.await.map(drop).map_err(PortError::new)
    }

    async fn exists(&self, run: &RunId) -> bool {
        self.events
            .get_last_raw_message_by_subject(&events_subject(run))
            .await
            .is_ok()
    }

    async fn follow(
        &self,
        run: &RunId,
        after: Option<u64>,
    ) -> Result<impl Stream<Item = Result<(u64, RunEvent), PortError>> + Send + 'static, PortError>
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
        let messages = subscribed.await.map_err(PortError::new)?;

        Ok(messages.map(|message| {
            let message = message.map_err(PortError::new)?;
            let sequence = message.info().map_err(PortError::new)?.stream_sequence;
            let event: RunEvent =
                serde_json::from_slice(&message.payload).map_err(PortError::new)?;
            Ok((sequence, event))
        }))
    }
}

impl RunCancellation for Runs {
    /// Core NATS: only the runner holding the run listens, and a run that already ended is no error.
    async fn request(&self, run: &RunId) -> Result<(), PortError> {
        let sent = async {
            self.client.publish(cancel_subject(run), "".into()).await?;
            self.client.flush().await?;
            Ok::<_, async_nats::Error>(())
        };
        sent.await.map_err(PortError::new)
    }
}
