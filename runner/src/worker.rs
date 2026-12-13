use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_nats::jetstream::consumer::PullConsumer;
use async_nats::jetstream::{self, AckKind};
use codebox_protocol::nats::{
    JOB_ACK_WAIT, cancel_subject, ensure_streams, events_subject, runners_consumer,
};
use codebox_protocol::{Project, RunEvent, RunFailure, RunId, RunJob};
use futures::StreamExt;
use futures::future::BoxFuture;
use tokio::sync::{Semaphore, mpsc};
use tracing::Instrument;

use crate::job::run_job;
use crate::sandbox::Sandbox;

/// Pulls jobs from the shared `runners` consumer, at most `concurrency` at a time, and runs each to completion.
pub struct Worker {
    context: JobContext,
    consumer: PullConsumer,
    slots: Arc<Semaphore>,
    concurrency: u32,
}

/// What a running job needs; cloned into each job's task.
#[derive(Clone)]
struct JobContext {
    client: async_nats::Client,
    js: jetstream::Context,
    sandbox: Sandbox,
}

impl Worker {
    /// Connects to NATS, retrying until it is reachable, and creates the streams and consumer if needed.
    pub async fn connect(
        url: &str,
        sandbox: Sandbox,
        concurrency: u32,
    ) -> Result<Self, async_nats::Error> {
        let client = async_nats::ConnectOptions::new()
            .retry_on_initial_connect()
            .connect(url)
            .await?;
        let js = jetstream::new(client.clone());
        let (jobs, _events) = ensure_streams(&js).await?;
        let consumer = runners_consumer(&jobs).await?;
        Ok(Self {
            context: JobContext {
                client,
                js,
                sandbox,
            },
            consumer,
            slots: Arc::new(Semaphore::new(concurrency as usize)),
            concurrency,
        })
    }

    /// The worker's NATS connection, for the runner's other services to share.
    pub fn client(&self) -> async_nats::Client {
        self.context.client.clone()
    }

    /// Runs until `shutdown` resolves, then stops pulling and waits for the jobs in progress to finish.
    pub async fn run(&self, shutdown: impl Future<Output = ()>) {
        let mut shutdown = std::pin::pin!(shutdown);
        loop {
            // Only ask for a job once there's a free slot, so extra work waits in the queue (where any
            // runner can take it) rather than in this process.
            let slot = tokio::select! {
                slot = self.slots.clone().acquire_owned() => slot.expect("the semaphore is never closed"),
                () = &mut shutdown => {
                    tracing::info!("shutting down");
                    break;
                }
            };
            // A pull in flight still gets a job delivered after we stop listening, which would then sit unacked
            // until JOB_ACK_WAIT. So on shutdown, let the pull finish and hand back anything it brings.
            let mut pull = std::pin::pin!(self.next_job());
            let next = tokio::select! {
                next = &mut pull => next,
                () = &mut shutdown => {
                    tracing::info!("shutting down: finishing the open pull");
                    if let Ok(Some(message)) = pull.await {
                        let _ = message.ack_with(AckKind::Nak(None)).await;
                    }
                    break;
                }
            };
            match next {
                Ok(Some(message)) => {
                    let context = self.context.clone();
                    tokio::spawn(async move {
                        context.handle(message).await;
                        drop(slot);
                    });
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, "pulling jobs failed; retrying");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
        tracing::info!("waiting for jobs in progress");
        let _ = self.slots.acquire_many(self.concurrency).await;
    }

    /// Waits up to 2 s for one job. Short, so shutdown never waits long for an open pull.
    async fn next_job(&self) -> Result<Option<jetstream::Message>, async_nats::Error> {
        let mut batch = self
            .consumer
            .batch()
            .max_messages(1)
            .expires(Duration::from_secs(2))
            .messages()
            .await?;
        batch.next().await.transpose()
    }
}

impl JobContext {
    async fn handle(self, message: jetstream::Message) {
        let (message, acker) = message.split();
        let job: RunJob = match serde_json::from_slice(&message.payload) {
            Ok(job) => job,
            Err(error) => {
                tracing::warn!(%error, "dropping a malformed job");
                let _ = acker.ack_with(AckKind::Term).await;
                return;
            }
        };
        let span =
            tracing::info_span!("job", run = %job.run_id, mode = ?job.mode, channel = ?job.channel);
        async move {
            tracing::info!("started");
            let (events, publishing) = self.publisher(&job.run_id);
            let cancel = self.cancel_signal(&job.run_id).await;

            let last = match Project::validate(job.files) {
                Err(invalid) => {
                    tracing::warn!(%invalid, "rejecting a job whose project is invalid");
                    RunEvent::Failed { reason: RunFailure::InvalidJob }
                }
                Ok(project) => {
                    let mut running = std::pin::pin!(run_job(&self.sandbox, &project, job.mode, job.channel, events.clone(), cancel));
                    // Tell NATS the job is still being worked on, so a long build isn't redelivered to another runner.
                    let mut progress = tokio::time::interval(JOB_ACK_WAIT / 3);
                    progress.tick().await;
                    loop {
                        tokio::select! {
                            last = &mut running => break last,
                            _ = progress.tick() => { let _ = acker.ack_with(AckKind::Progress).await; }
                        }
                    }
                }
            };
            tracing::info!(event = %serde_json::to_string(&last).unwrap_or_default(), "finished");

            let _ = events.send(last).await;
            drop(events);
            let _ = publishing.await;
            if let Err(error) = acker.ack().await {
                tracing::warn!(%error, "acking the job failed; it may be redelivered");
            }
        }
        .instrument(span)
        .await
    }

    /// Publishes events to the run's subject in the order they are sent, each confirmed by JetStream.
    fn publisher(&self, run: &RunId) -> (mpsc::Sender<RunEvent>, tokio::task::JoinHandle<()>) {
        let (sender, mut receiver) = mpsc::channel::<RunEvent>(64);
        let js = self.js.clone();
        let subject = events_subject(run);
        let task = tokio::spawn(async move {
            while let Some(event) = receiver.recv().await {
                let payload = serde_json::to_vec(&event).expect("events always serialize");
                let published = async { js.publish(subject.clone(), payload.into()).await?.await };
                if let Err(error) = published.await {
                    tracing::warn!(%error, "publishing a run event failed");
                }
            }
        });
        (sender, task)
    }

    /// Resolves when someone asks to cancel this run. Subscribed before the job starts, so an early
    /// cancel isn't missed.
    async fn cancel_signal(&self, run: &RunId) -> BoxFuture<'static, ()> {
        match self.client.subscribe(cancel_subject(run)).await {
            Ok(mut requests) => Box::pin(async move {
                if requests.next().await.is_none() {
                    std::future::pending::<()>().await;
                }
                tracing::info!("cancel requested");
            }),
            Err(error) => {
                tracing::warn!(%error, "subscribing to cancel requests failed; this run can't be cancelled");
                Box::pin(std::future::pending())
            }
        }
    }
}
