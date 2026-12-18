//! The runner's job consumer end to end through NATS. Needs Docker, the sandbox image and a JetStream-enabled NATS
//! at NATS_URL (default nats://127.0.0.1:4222; `docker compose up -d nats`), then
//! `cargo test --test worker -- --ignored`. Stop any other runner on the same NATS first
//! (`docker compose stop runner`): it shares the `runners` work queue, and would take the tests' jobs.

mod support;

use std::time::Duration;

use async_nats::jetstream;
use codebox_domain::{Channel, Mode, RunEvent, RunId, RunRequest, Stage};
use codebox_nats::worker::Worker;
use codebox_nats::{JOBS_SUBJECT, cancel_subject, ensure_streams, events_subject};
use futures::StreamExt;
use support::{files, sandbox};
use tokio::sync::oneshot;

fn nats_url() -> String {
    std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into())
}

/// A worker running in the background. Call `stop` at the end of a test: a worker that dies with
/// the test's runtime can strand a job meant for another test until the ack wait runs out.
struct RunningWorker {
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl RunningWorker {
    async fn start() -> Self {
        let worker = Worker::connect(&nats_url(), sandbox(), 2)
            .await
            .expect("NATS is reachable");
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            worker
                .run(async {
                    let _ = stopped.await;
                })
                .await
        });
        Self { stop, task }
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        self.task.await.unwrap();
    }
}

struct Client {
    nats: async_nats::Client,
    js: jetstream::Context,
}

impl Client {
    async fn connect() -> Self {
        let nats = async_nats::connect(nats_url()).await.unwrap();
        let js = jetstream::new(nats.clone());
        ensure_streams(&js).await.unwrap();
        Self { nats, js }
    }

    /// Queues a job and returns a live feed of its events.
    async fn submit(&self, mode: Mode, main: &str) -> (RunId, async_nats::Subscriber) {
        let job = RunRequest {
            run_id: RunId::generate(),
            mode,
            channel: Channel::Stable,
            files: files(&[("src/main.rs", main)]),
        };
        let events = self
            .nats
            .subscribe(events_subject(&job.run_id))
            .await
            .unwrap();
        self.nats.flush().await.unwrap();
        self.js
            .publish(JOBS_SUBJECT, serde_json::to_vec(&job).unwrap().into())
            .await
            .unwrap()
            .await
            .unwrap();
        (job.run_id, events)
    }
}

async fn next_event(events: &mut async_nats::Subscriber) -> RunEvent {
    let message = tokio::time::timeout(Duration::from_secs(90), events.next())
        .await
        .expect("an event within 90s")
        .expect("subscription open");
    serde_json::from_slice(&message.payload).unwrap()
}

#[tokio::test]
#[ignore = "needs Docker, the sandbox image and NATS"]
async fn runs_a_queued_job_and_streams_its_events() {
    let worker = RunningWorker::start().await;
    let client = Client::connect().await;
    let (_, mut events) = client
        .submit(
            Mode::Run,
            "fn main() { println!(\"hello from the queue\") }",
        )
        .await;

    let mut seen = Vec::new();
    loop {
        let event = next_event(&mut events).await;
        let last = event.is_final();
        seen.push(event);
        if last {
            break;
        }
    }
    assert_eq!(
        seen.first(),
        Some(&RunEvent::Stage {
            stage: Stage::Building
        })
    );
    assert!(seen.contains(&RunEvent::Stage {
        stage: Stage::Running
    }));
    assert!(seen.iter().any(|event| matches!(event, RunEvent::Output { data, .. } if data == "hello from the queue\n")), "{seen:?}");
    assert!(
        matches!(seen.last(), Some(RunEvent::Exited { code: Some(0), .. })),
        "{seen:?}"
    );
    worker.stop().await;
}

#[tokio::test]
#[ignore = "needs Docker, the sandbox image and NATS"]
async fn cancels_a_running_job_on_request() {
    let worker = RunningWorker::start().await;
    let client = Client::connect().await;
    let (run, mut events) = client
        .submit(Mode::Run, "fn main() { loop { std::hint::spin_loop(); } }")
        .await;

    while next_event(&mut events).await
        != (RunEvent::Stage {
            stage: Stage::Running,
        })
    {}
    client
        .nats
        .publish(cancel_subject(&run), "".into())
        .await
        .unwrap();

    let last = loop {
        let event = next_event(&mut events).await;
        if event.is_final() {
            break event;
        }
    };
    assert!(
        matches!(
            last,
            RunEvent::Exited {
                cancelled: true,
                timed_out: false,
                ..
            }
        ),
        "{last:?}"
    );
    worker.stop().await;
}
