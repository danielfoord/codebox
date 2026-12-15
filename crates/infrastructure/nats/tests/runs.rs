//! [`NatsRuns`] against a real NATS (NATS_URL, default nats://127.0.0.1:4222; `task infra:up`).

use std::time::Duration;

use codebox_application::runs::ports::{RunLog, RunQueue};
use codebox_domain::{RunEvent, RunId, Stage};
use codebox_nats::NatsRuns;
use futures::StreamExt;

/// Long enough for a local NATS to deliver; a test that waits this long has failed.
const DELIVERY: Duration = Duration::from_secs(5);

async fn runs() -> NatsRuns {
    let url = std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into());
    NatsRuns::connect(&url).await.unwrap()
}

fn building() -> RunEvent {
    RunEvent::Stage {
        stage: Stage::Building,
    }
}

#[tokio::test]
async fn a_run_s_events_are_followed_in_order_from_any_point() {
    let runs = runs().await;
    let run = RunId::generate();
    for event in [RunEvent::Queued, building()] {
        runs.publish(&run, &event).await.unwrap();
    }

    let all: Vec<_> = runs
        .follow(&run, None)
        .await
        .unwrap()
        .take(2)
        .collect()
        .await;
    let all: Vec<(u64, RunEvent)> = all.into_iter().map(Result::unwrap).collect();
    assert_eq!(all[0].1, RunEvent::Queued);
    assert_eq!(all[1].1, building());

    let mut rest = runs.follow(&run, Some(all[0].0)).await.unwrap();
    let next = tokio::time::timeout(DELIVERY, rest.next()).await.unwrap();
    assert_eq!(next.unwrap().unwrap(), all[1]);
}

#[tokio::test]
async fn only_runs_with_events_exist() {
    let runs = runs().await;
    let run = RunId::generate();
    assert!(!runs.exists(&run).await);

    runs.publish(&run, &RunEvent::Queued).await.unwrap();

    assert!(runs.exists(&run).await);
}

#[tokio::test]
async fn a_cancel_reaches_the_runner_holding_the_run() {
    let runs = runs().await;
    let run = RunId::generate();
    let mut requests = runs.cancel_requests(&run).await.unwrap();

    runs.cancel(&run).await.unwrap();

    let request = tokio::time::timeout(DELIVERY, requests.next())
        .await
        .unwrap();
    assert!(request.is_some());
}
