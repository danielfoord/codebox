//! Starting and following runs, against in-memory ports.

use std::sync::Mutex;
use std::time::Duration;

use codebox_application::ports::{EnqueueError, PortError, RunEvents, RunQueue};
use codebox_application::use_cases::follow_run::{self, FollowRun};
use codebox_application::use_cases::start_run::{self, StartRun, StartRunError};
use codebox_domain::{Channel, File, Mode, RunEvent, RunFailure, RunId, RunRequest, Stage};
use futures::{Stream, StreamExt, stream};

/// What the queue does with the next request.
#[derive(Clone, Copy)]
enum Queue {
    Takes,
    Full,
    Down,
}

impl RunQueue for Queue {
    async fn enqueue(&self, _request: &RunRequest) -> Result<(), EnqueueError> {
        match self {
            Queue::Takes => Ok(()),
            Queue::Full => Err(EnqueueError::Full),
            Queue::Down => Err(EnqueueError::Unavailable(PortError::new("down"))),
        }
    }
}

/// A run's event log: what was published, and what a follower is sent.
#[derive(Default)]
struct Log {
    published: Mutex<Vec<RunEvent>>,
    /// The events a follower gets before the log goes quiet. `None`: there's no such run.
    replay: Option<Vec<RunEvent>>,
}

impl RunEvents for Log {
    async fn publish(&self, _run: &RunId, event: &RunEvent) -> Result<(), PortError> {
        self.published.lock().unwrap().push(event.clone());
        Ok(())
    }

    async fn exists(&self, _run: &RunId) -> bool {
        self.replay.is_some()
    }

    async fn follow(
        &self,
        _run: &RunId,
        after: Option<u64>,
    ) -> Result<impl Stream<Item = Result<(u64, RunEvent), PortError>> + Send + 'static, PortError>
    {
        let first = after.map_or(1, |after| after + 1);
        let events: Vec<_> = (1..)
            .zip(self.replay.clone().unwrap_or_default())
            .filter(|(sequence, _)| *sequence >= first)
            .map(Ok)
            .collect();
        // A log that goes quiet: no more events, but the stream stays open.
        Ok(stream::iter(events).chain(stream::pending()))
    }
}

fn start(mode: Mode) -> StartRun {
    StartRun {
        mode,
        channel: Channel::Stable,
        files: vec![File {
            path: "src/main.rs".into(),
            content: "fn main() {}".into(),
        }],
    }
}

fn exited() -> RunEvent {
    RunEvent::Exited {
        stage: Stage::Running,
        code: Some(0),
        duration_ms: 1,
        timed_out: false,
        cancelled: false,
        out_of_memory: false,
        truncated: false,
    }
}

#[tokio::test]
async fn a_started_run_is_queued_with_a_queued_event() {
    let log = Log::default();

    start_run::handle(&Queue::Takes, &log, start(Mode::Run))
        .await
        .unwrap();

    assert_eq!(*log.published.lock().unwrap(), [RunEvent::Queued]);
}

#[tokio::test]
async fn a_run_the_queue_refuses_ends_with_the_reason() {
    for (queue, reason) in [
        (Queue::Full, RunFailure::QueueFull),
        (Queue::Down, RunFailure::QueueUnavailable),
    ] {
        let log = Log::default();

        let refused = start_run::handle(&queue, &log, start(Mode::Run))
            .await
            .unwrap_err();

        assert!(matches!(
            (queue, refused),
            (Queue::Full, StartRunError::QueueFull) | (Queue::Down, StartRunError::Unavailable(_))
        ));
        assert_eq!(
            *log.published.lock().unwrap(),
            [RunEvent::Queued, RunEvent::Failed { reason }]
        );
    }
}

#[tokio::test]
async fn an_invalid_project_is_not_queued() {
    let log = Log::default();
    let mut invalid = start(Mode::Run);
    invalid.files[0].path = "../escape.rs".into();

    let refused = start_run::handle(&Queue::Takes, &log, invalid)
        .await
        .unwrap_err();

    assert!(matches!(refused, StartRunError::Invalid(_)));
    assert!(log.published.lock().unwrap().is_empty());
}

async fn follow(log: &Log, after: Option<u64>) -> Option<Vec<(Option<u64>, RunEvent)>> {
    let query = FollowRun {
        run: RunId::generate(),
        after,
        deadline: Duration::from_secs(210),
    };
    let updates = follow_run::handle(log, query).await.unwrap()?;
    let updates: Vec<_> = updates.map(Result::unwrap).collect().await;
    Some(
        updates
            .into_iter()
            .map(|update| (update.sequence, update.event))
            .collect(),
    )
}

#[tokio::test]
async fn following_ends_after_the_final_event() {
    let log = Log {
        replay: Some(vec![RunEvent::Queued, exited()]),
        ..Log::default()
    };

    let updates = follow(&log, None).await.unwrap();

    assert_eq!(updates, [(Some(1), RunEvent::Queued), (Some(2), exited())]);
}

#[tokio::test]
async fn following_resumes_after_the_last_event_seen() {
    let log = Log {
        replay: Some(vec![
            RunEvent::Queued,
            RunEvent::Stage {
                stage: Stage::Building,
            },
            exited(),
        ]),
        ..Log::default()
    };

    let updates = follow(&log, Some(1)).await.unwrap();

    assert_eq!(
        updates.first(),
        Some(&(
            Some(2),
            RunEvent::Stage {
                stage: Stage::Building
            }
        ))
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_silent_past_the_deadline_is_reported_lost() {
    let log = Log {
        replay: Some(vec![RunEvent::Queued]),
        ..Log::default()
    };

    let updates = follow(&log, None).await.unwrap();

    let lost = RunEvent::Failed {
        reason: RunFailure::NoReport,
    };
    assert_eq!(updates, [(Some(1), RunEvent::Queued), (None, lost)]);
}

#[tokio::test]
async fn following_an_unknown_run_finds_nothing() {
    assert!(follow(&Log::default(), None).await.is_none());
}
