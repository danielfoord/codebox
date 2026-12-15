//! The run endpoints against a real NATS (NATS_URL, default nats://127.0.0.1:4222; `task infra:up`).
//! Each test plays the runner itself: it takes the job off the queue and publishes the run's events.

use std::time::Duration;

use async_nats::jetstream;
use codebox_domain::{Channel, Mode, OutputStream, RunEvent, RunFailure, RunId, RunRequest, Stage};
use codebox_nats::{PublishFailed, cancel_subject, ensure_streams, events_subject};
use futures::StreamExt;
use laravel::testing::prelude::*;
use serde_json::json;

fn nats_url() -> String {
    std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into())
}

fn starter() -> serde_json::Value {
    json!([
        { "path": "src/main.rs", "content": "mod greeting;\nfn main() { println!(\"{}\", greeting::hello()); }\n" },
        { "path": "src/greeting.rs", "content": "pub fn hello() -> &'static str { \"hi\" }\n" },
        { "path": "Cargo.toml", "content": "[package]\nname = \"playground\"\n\n[dependencies]\nrand = \"0.10\"\n" },
    ])
}

/// Stands in for a runner.
struct FakeRunner {
    nats: async_nats::Client,
    js: jetstream::Context,
}

impl FakeRunner {
    async fn connect() -> Self {
        let nats = async_nats::connect(nats_url()).await.unwrap();
        let js = jetstream::new(nats.clone());
        ensure_streams(&js).await.unwrap();
        Self { nats, js }
    }

    /// Takes the job for `run` off the queue. It reads the stream directly rather than through the
    /// shared `runners` consumer: parallel tests nak-ing each other's jobs would use up their deliveries.
    async fn take_job(&self, run: &RunId) -> RunRequest {
        let (mut jobs, _) = ensure_streams(&self.js).await.unwrap();
        for _ in 0..50 {
            let state = &jobs.info().await.unwrap().state;
            let (first, last) = (state.first_sequence, state.last_sequence);
            for sequence in first..=last {
                let Ok(message) = jobs.get_raw_message(sequence).await else {
                    continue;
                };
                let Ok(job) = serde_json::from_slice::<RunRequest>(&message.payload) else {
                    continue;
                };
                if &job.run_id == run {
                    jobs.delete_message(sequence).await.unwrap();
                    return job;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("job {run} never reached the queue");
    }

    async fn publish(&self, run: &RunId, events: &[RunEvent]) {
        for event in events {
            let payload = serde_json::to_vec(event).unwrap();
            self.js
                .publish(events_subject(run), payload.into())
                .await
                .unwrap()
                .await
                .unwrap();
        }
    }
}

fn finished_run() -> Vec<RunEvent> {
    vec![
        RunEvent::Stage { stage: Stage::Building },
        RunEvent::Stage { stage: Stage::Running },
        RunEvent::Output {
            stream: OutputStream::Stdout,
            data: "hi\n".into(),
        },
        RunEvent::Exited {
            stage: Stage::Running,
            code: Some(0),
            duration_ms: 300,
            timed_out: false,
            cancelled: false,
            truncated: false,
        },
    ]
}

async fn submit(app: &Application) -> RunId {
    let response = app
        .post("/runs")
        .json(json!({ "mode": "run", "files": starter() }))
        .await;
    response.assert_status(StatusCode::ACCEPTED);
    response.json()["run_id"]
        .as_str()
        .expect("run_id")
        .parse()
        .expect("a valid run id")
}

#[laravel::test]
async fn queues_a_valid_project_as_a_job(app: Application) {
    let runner = FakeRunner::connect().await;
    let run = submit(&app).await;

    let job = runner.take_job(&run).await;
    assert_eq!(job.mode, Mode::Run);
    assert_eq!(job.channel, Channel::Stable);
    assert_eq!(job.files.len(), 3);
    assert_eq!(job.files[0].path, "src/main.rs");
}

#[laravel::test]
async fn queues_nightly_runs_on_nightly(app: Application) {
    let runner = FakeRunner::connect().await;
    let response = app
        .post("/runs")
        .json(json!({ "mode": "build", "channel": "nightly", "files": starter() }))
        .await;
    response.assert_status(StatusCode::ACCEPTED);
    let run: RunId = response.json()["run_id"].as_str().unwrap().parse().unwrap();

    let job = runner.take_job(&run).await;
    assert_eq!(job.channel, Channel::Nightly);
}

#[laravel::test]
async fn streams_the_run_from_queued_to_exited(app: Application) {
    let runner = FakeRunner::connect().await;
    let run = submit(&app).await;
    runner.take_job(&run).await;
    runner.publish(&run, &finished_run()).await;

    app.get(format!("/runs/{run}/events"))
        .await
        .assert_status(StatusCode::OK)
        .assert_header_contains("content-type", "text/event-stream")
        .assert_see_in_order(&[
            "event: run",
            r#"{"type":"queued"}"#,
            r#"{"type":"stage","stage":"building"}"#,
            r#"{"type":"stage","stage":"running"}"#,
            r#"{"type":"output","stream":"stdout","data":"hi\n"}"#,
            r#""type":"exited""#,
        ]);
}

#[laravel::test]
async fn resumes_after_the_last_event_id(app: Application) {
    let runner = FakeRunner::connect().await;
    let run = submit(&app).await;
    runner.take_job(&run).await;
    runner.publish(&run, &finished_run()).await;

    let full = app.get(format!("/runs/{run}/events")).await.text();
    let ids: Vec<&str> = full.lines().filter_map(|line| line.strip_prefix("id: ")).collect();
    assert_eq!(ids.len(), 5, "{full}");

    // A browser that saw `queued` and `building` reconnects.
    app.get(format!("/runs/{run}/events"))
        .header("last-event-id", ids[1])
        .await
        .assert_status(StatusCode::OK)
        .assert_dont_see(r#"{"type":"queued"}"#)
        .assert_dont_see(r#""stage":"building""#)
        .assert_see_in_order(&[r#""stage":"running""#, r#""type":"exited""#]);
}

#[laravel::test]
async fn rejects_invalid_projects_before_queueing(app: Application) {
    app.post("/runs")
        .json(json!({ "mode": "run", "files": [{ "path": "../escape.rs", "content": "" }] }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY)
        .assert_see("../escape.rs");

    app.post("/runs")
        .json(json!({ "mode": "run", "files": [
            { "path": "src/main.rs", "content": "fn main() {}" },
            { "path": "Cargo.toml", "content": "[dependencies]\nopenssl = \"1\"\n" },
        ] }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY)
        .assert_see("unavailable crates: openssl");
}

#[laravel::test]
async fn rejects_malformed_requests(app: Application) {
    app.post("/runs")
        .json(json!({ "mode": "deploy", "files": [] }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    app.post("/runs")
        .json(json!({ "files": [] }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    app.post("/runs")
        .json(json!({ "mode": "run", "channel": "beta", "files": starter() }))
        .await
        .assert_status(StatusCode::UNPROCESSABLE_ENTITY);
}

/// JetStream refuses a publish to a full `DiscardPolicy::New` stream with an error code; the queue
/// reads that code, not the error's wording, to tell a full queue from a broken one.
#[tokio::test]
async fn a_full_stream_is_reported_as_queue_full() {
    use async_nats::jetstream::stream::{Config, DiscardPolicy};

    let js = jetstream::new(async_nats::connect(nats_url()).await.unwrap());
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
    let publish = async || js.publish(subject.clone(), "job".into()).await.unwrap().await;

    publish().await.unwrap();
    let refused = publish().await.unwrap_err();
    let _ = js.delete_stream(stream.cached_info().config.name.clone()).await;
    assert!(matches!(PublishFailed::from(refused), PublishFailed::QueueFull));
}

#[laravel::test]
async fn unknown_runs_are_not_found(app: Application) {
    app.get(format!("/runs/{}/events", RunId::generate()))
        .await
        .assert_status(StatusCode::NOT_FOUND);
    app.get("/runs/not-a-run/events")
        .await
        .assert_status(StatusCode::NOT_FOUND);
    app.post("/runs/runs.%3E/cancel")
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

#[laravel::test]
async fn cancel_asks_the_runner_to_stop(app: Application) {
    let runner = FakeRunner::connect().await;
    let run = RunId::generate();
    let mut requests = runner.nats.subscribe(cancel_subject(&run)).await.unwrap();
    runner.nats.flush().await.unwrap();

    app.post(format!("/runs/{run}/cancel"))
        .await
        .assert_status(StatusCode::ACCEPTED);

    tokio::time::timeout(Duration::from_secs(5), requests.next())
        .await
        .expect("the cancel request reached NATS")
        .expect("subscription open");
}

/// A run whose runner never reports: its follower gets a `NoReport` failure once the deadline passes, rather than
/// waiting forever. Paused time makes the deadline pass at once.
#[tokio::test(start_paused = true)]
async fn a_run_silent_past_the_deadline_is_reported_lost() {
    let log = futures::stream::iter([Ok::<_, ()>((1, RunEvent::Queued))]).chain(futures::stream::pending());

    let updates: Vec<_> = app::runs::follow(log, Duration::from_secs(210)).collect().await;

    let lost = RunEvent::Failed {
        reason: RunFailure::NoReport,
    };
    assert_eq!(
        updates,
        [
            Ok(app::runs::Update {
                sequence: Some(1),
                event: RunEvent::Queued
            }),
            Ok(app::runs::Update {
                sequence: None,
                event: lost
            }),
        ]
    );
}

#[tokio::test]
async fn following_ends_after_the_final_event() {
    let exited = finished_run().pop().unwrap();
    let log = futures::stream::iter([Ok::<_, ()>((1, RunEvent::Queued)), Ok((2, exited.clone()))])
        .chain(futures::stream::pending());

    let updates: Vec<_> = app::runs::follow(log, Duration::from_secs(210)).collect().await;

    assert_eq!(
        updates.last(),
        Some(&Ok(app::runs::Update {
            sequence: Some(2),
            event: exited
        }))
    );
    assert_eq!(updates.len(), 2);
}
