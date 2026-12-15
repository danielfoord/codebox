use async_nats::jetstream::consumer::{DeliverPolicy, pull};
use async_nats::jetstream::context::PublishError;
use async_nats::jetstream::{self, ErrorCode, stream::Stream as JetStream};
use codebox_application::Unavailable;
use codebox_application::runs::ports::{EnqueueError, RunLog, RunQueue};
use codebox_domain::{RunEvent, RunId, RunRequest};
use futures::{Stream, StreamExt};

use crate::setup::{JOBS_SUBJECT, cancel_subject, ensure_streams, events_subject};

/// The run queue, each run's event log, and cancel requests ([`RunQueue`], [`RunLog`]). Cheap to clone: clones share
/// the connection.
#[derive(Clone)]
pub struct NatsRuns {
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

impl NatsRuns {
    /// Connects and creates the streams if they don't exist.
    pub async fn connect(url: &str) -> Result<Self, ConnectError> {
        Self::connect_with(url, async_nats::ConnectOptions::new()).await
    }

    /// Like [`NatsRuns::connect`], with options such as retrying until NATS is reachable.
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

    /// The run queue, for a runner's consumer ([`crate::setup::runners_consumer`]).
    pub fn jobs(&self) -> &JetStream {
        &self.jobs
    }

    /// Cancel requests for `run`, for the runner holding it. Subscribe before starting the run, so an early cancel
    /// isn't missed.
    pub async fn cancel_requests(
        &self,
        run: &RunId,
    ) -> Result<async_nats::Subscriber, async_nats::SubscribeError> {
        self.client.subscribe(cancel_subject(run)).await
    }
}

impl RunQueue for NatsRuns {
    async fn enqueue(&self, request: &RunRequest) -> Result<(), EnqueueError> {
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
        queued.await.map(drop).map_err(enqueue_error)
    }

    /// Core NATS: only the runner holding the run listens, and a run that already ended is no error.
    async fn cancel(&self, run: &RunId) -> Result<(), Unavailable> {
        self.client
            .publish(cancel_subject(run), "".into())
            .await
            .map_err(Unavailable::new)?;
        self.client.flush().await.map_err(Unavailable::new)
    }
}

/// The jobs stream discards new jobs when full, and JetStream refuses the publish as a failed store.
fn enqueue_error(error: PublishError) -> EnqueueError {
    let full = std::error::Error::source(&error)
        .and_then(|source| source.downcast_ref::<jetstream::Error>())
        .is_some_and(|refusal| refusal.error_code() == ErrorCode::STREAM_STORE_FAILED);
    if full {
        EnqueueError::Full
    } else {
        EnqueueError::Unavailable(Unavailable::new(error))
    }
}

impl RunLog for NatsRuns {
    async fn publish(&self, run: &RunId, event: &RunEvent) -> Result<(), Unavailable> {
        let payload = serde_json::to_vec(event).expect("events always serialize");
        let published = async {
            self.js
                .publish(events_subject(run), payload.into())
                .await?
                .await
        };
        published.await.map(drop).map_err(Unavailable::new)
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
    ) -> Result<
        impl Stream<Item = Result<(u64, RunEvent), Unavailable>> + Send + 'static,
        Unavailable,
    > {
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
        let messages = subscribed.await.map_err(Unavailable::new)?;

        Ok(messages.map(|message| {
            let message = message.map_err(Unavailable::new)?;
            let sequence = message.info().map_err(Unavailable::new)?.stream_sequence;
            let event: RunEvent =
                serde_json::from_slice(&message.payload).map_err(Unavailable::new)?;
            Ok((sequence, event))
        }))
    }
}

#[cfg(test)]
mod tests {
    use async_nats::jetstream::stream::{Config, DiscardPolicy};

    use super::*;

    /// JetStream refuses a publish to a full `DiscardPolicy::New` stream with an error code; the queue reads that code,
    /// not the error's wording, to tell a full queue from a broken one. Needs NATS (NATS_URL; `task infra:up`).
    #[tokio::test]
    async fn a_full_stream_is_reported_as_queue_full() {
        let url = std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into());
        let js = jetstream::new(async_nats::connect(url).await.unwrap());
        let name = format!("TEST_FULL_{}", RunId::generate().as_str().replace('-', ""));
        let subject = format!("test.full.{name}");
        let stream = js
            .create_stream(Config {
                name: name.clone(),
                subjects: vec![subject.clone()],
                max_messages: 1,
                discard: DiscardPolicy::New,
                ..Default::default()
            })
            .await
            .unwrap();
        let publish = async || {
            js.publish(subject.clone(), "job".into())
                .await
                .unwrap()
                .await
        };

        publish().await.unwrap();
        let refused = publish().await.unwrap_err();
        let _ = js
            .delete_stream(stream.cached_info().config.name.clone())
            .await;
        assert!(matches!(enqueue_error(refused), EnqueueError::Full));
    }
}
