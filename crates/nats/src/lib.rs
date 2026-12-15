//! Runs over NATS JetStream, shared by the web app and the runner: where they travel (docs/architecture.md, *NATS
//! layout*) and the client both use ([`Runs`]).

mod runs;

pub use runs::{CancelError, ConnectError, FOLLOW_DEADLINE, FollowError, PublishFailed, Runs};

use std::time::Duration;

use codebox_domain::RunId;

/// Work queue of pending jobs.
pub const JOBS_STREAM: &str = "RUN_JOBS";
pub const JOBS_SUBJECT: &str = "runs.jobs";
/// Durable pull consumer shared by every runner: each job goes to exactly one.
pub const RUNNERS_CONSUMER: &str = "runners";
/// Short-lived, replayable log of every run's events.
pub const EVENTS_STREAM: &str = "RUN_EVENTS";

/// Jobs nobody picked up in time are dropped: their user has given up waiting.
pub const JOB_MAX_AGE: Duration = Duration::from_secs(120);
/// Queue capacity. Publishing beyond it is rejected, and web answers 429.
pub const JOB_QUEUE_CAPACITY: i64 = 100;
/// How long a runner may hold a job without acking or sending progress before it's redelivered.
pub const JOB_ACK_WAIT: Duration = Duration::from_secs(90);
/// A job whose runner dies mid-run is retried once.
pub const JOB_MAX_DELIVER: i64 = 2;
/// How long run events stay replayable.
pub const EVENTS_MAX_AGE: Duration = Duration::from_secs(300);
pub const EVENTS_MAX_BYTES: i64 = 256 * 1024 * 1024;

pub fn events_subject(run: &RunId) -> String {
    format!("runs.{run}.events")
}

/// Core NATS (not stored): only a runner holding the job is listening.
pub fn cancel_subject(run: &RunId) -> String {
    format!("runs.{run}.cancel")
}

pub use self::setup::*;

mod setup {
    use async_nats::jetstream::consumer::{AckPolicy, PullConsumer, pull};
    use async_nats::jetstream::stream::{
        self, DiscardPolicy, RetentionPolicy, StorageType, Stream,
    };
    use async_nats::jetstream::{self, context};

    use super::*;

    /// Creates the job queue and the event log if they don't exist. Every service calls this at startup.
    pub async fn ensure_streams(
        js: &jetstream::Context,
    ) -> Result<(Stream, Stream), context::CreateStreamError> {
        let jobs = js
            .get_or_create_stream(stream::Config {
                name: JOBS_STREAM.into(),
                subjects: vec![JOBS_SUBJECT.into()],
                retention: RetentionPolicy::WorkQueue,
                discard: DiscardPolicy::New,
                max_messages: JOB_QUEUE_CAPACITY,
                max_age: JOB_MAX_AGE,
                duplicate_window: JOB_MAX_AGE,
                ..Default::default()
            })
            .await?;
        let events = js
            .get_or_create_stream(stream::Config {
                name: EVENTS_STREAM.into(),
                subjects: vec!["runs.*.events".into()],
                retention: RetentionPolicy::Limits,
                storage: StorageType::Memory,
                max_age: EVENTS_MAX_AGE,
                max_bytes: EVENTS_MAX_BYTES,
                ..Default::default()
            })
            .await?;
        Ok((jobs, events))
    }

    pub async fn runners_consumer(jobs: &Stream) -> Result<PullConsumer, stream::ConsumerError> {
        jobs.get_or_create_consumer(
            RUNNERS_CONSUMER,
            pull::Config {
                durable_name: Some(RUNNERS_CONSUMER.into()),
                ack_policy: AckPolicy::Explicit,
                ack_wait: JOB_ACK_WAIT,
                max_deliver: JOB_MAX_DELIVER,
                ..Default::default()
            },
        )
        .await
    }
}
