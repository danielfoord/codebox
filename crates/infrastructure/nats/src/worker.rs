//! The runner's side of the run queue: pulls run requests and hands each to the execute-run use case.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_nats::jetstream::consumer::PullConsumer;
use async_nats::jetstream::{self, AckKind};
use codebox_application::ports::Sandbox;
use codebox_application::use_cases::execute_run;
use codebox_domain::{RunId, RunRequest};
use futures::StreamExt;
use futures::future::BoxFuture;
use tokio::sync::Semaphore;
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use super::runs::Runs;
use super::{JOB_ACK_WAIT, JOBS_STREAM, cancel_subject, runners_consumer, trace_context};

/// Pulls jobs from the shared `runners` consumer, at most `concurrency` at a time, and runs each to completion.
pub struct Worker<S> {
    context: JobContext<S>,
    consumer: PullConsumer,
    slots: Arc<Semaphore>,
    concurrency: u32,
}

/// What a running job needs; cloned into each job's task.
struct JobContext<S> {
    runs: Runs,
    sandbox: Arc<S>,
}

impl<S> Clone for JobContext<S> {
    fn clone(&self) -> Self {
        Self {
            runs: self.runs.clone(),
            sandbox: Arc::clone(&self.sandbox),
        }
    }
}

impl<S: Sandbox + 'static> Worker<S> {
    /// Connects to NATS, retrying until it is reachable, and creates the streams and consumer if needed.
    pub async fn connect(
        url: &str,
        sandbox: S,
        concurrency: u32,
    ) -> Result<Self, async_nats::Error> {
        let options = async_nats::ConnectOptions::new().retry_on_initial_connect();
        let runs = Runs::connect_with(url, options).await?;
        let jobs = runs.jetstream().get_stream(JOBS_STREAM).await?;
        let consumer = runners_consumer(&jobs).await?;
        Ok(Self {
            context: JobContext {
                runs,
                sandbox: Arc::new(sandbox),
            },
            consumer,
            slots: Arc::new(Semaphore::new(concurrency as usize)),
            concurrency,
        })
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

impl<S: Sandbox + 'static> JobContext<S> {
    async fn handle(self, message: jetstream::Message) {
        let (message, acker) = message.split();
        let job: RunRequest = match serde_json::from_slice(&message.payload) {
            Ok(job) => job,
            Err(error) => {
                tracing::warn!(%error, "dropping a malformed job");
                let _ = acker.ack_with(AckKind::Term).await;
                return;
            }
        };
        let span =
            tracing::info_span!("job", run = %job.run_id, mode = ?job.mode, channel = ?job.channel);
        if let Err(error) = span.set_parent(trace_context::extract(message.headers.as_ref())) {
            tracing::warn!(?error, "continuing the run's trace failed");
        }
        async move {
            tracing::info!("started");
            let cancel = self.cancel_signal(&job.run_id).await;
            let mut running = std::pin::pin!(execute_run::handle(
                &*self.sandbox,
                self.runs.clone(),
                job,
                cancel
            ));
            // Tell NATS the job is still being worked on, so a long build isn't redelivered to another runner.
            let mut progress = tokio::time::interval(JOB_ACK_WAIT / 3);
            progress.tick().await;
            let last = loop {
                tokio::select! {
                    last = &mut running => break last,
                    _ = progress.tick() => { let _ = acker.ack_with(AckKind::Progress).await; }
                }
            };
            tracing::info!(event = %serde_json::to_string(&last).unwrap_or_default(), "finished");
            if let Err(error) = acker.ack().await {
                tracing::warn!(%error, "acking the job failed; it may be redelivered");
            }
        }
        .instrument(span)
        .await
    }

    /// Resolves when someone asks to cancel this run. Subscribed before the job starts, so an early
    /// cancel isn't missed.
    async fn cancel_signal(&self, run: &RunId) -> BoxFuture<'static, ()> {
        match self.runs.client.subscribe(cancel_subject(run)).await {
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
