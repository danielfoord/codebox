//! Starting, following, cancelling and executing runs, against an in-memory queue and log and a scripted sandbox.

mod support;

use std::sync::atomic::Ordering;

use codebox_application::runs::ports::Step;
use codebox_application::runs::{self, StartError, Update};
use codebox_domain::runs::limits::FOLLOW;
use codebox_domain::{
    Channel, File, Mode, OutputStream, RunEvent, RunFailure, RunId, RunRequest, Stage,
};
use futures::StreamExt;
use support::{FakeSandbox, MemoryRuns, Outcome, Queue, files};
use tokio::sync::mpsc;

fn exited(stage: Stage, code: i32) -> RunEvent {
    RunEvent::Exited {
        stage,
        code: Some(code),
        duration_ms: 0,
        timed_out: false,
        cancelled: false,
        truncated: false,
    }
}

// --- start ---------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn a_started_run_is_queued_and_its_log_opens_with_queued() {
    let queue = MemoryRuns::default();

    let run = runs::start(
        &queue,
        &queue,
        Mode::Run,
        Channel::Nightly,
        files("fn main() {}"),
    )
    .await
    .unwrap();

    let queued = queue.queued.lock().unwrap().clone();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].run_id, run);
    assert_eq!(queued[0].channel, Channel::Nightly);
    assert_eq!(queue.events(&run), [RunEvent::Queued]);
}

#[tokio::test]
async fn invalid_projects_are_not_queued() {
    let queue = MemoryRuns::default();
    let escaping = vec![File {
        path: "../escape.rs".into(),
        content: String::new(),
    }];

    let refused = runs::start(&queue, &queue, Mode::Run, Channel::Stable, escaping).await;

    assert!(matches!(refused, Err(StartError::Invalid(_))));
    assert!(queue.queued.lock().unwrap().is_empty());
    assert!(queue.log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_run_the_queue_refuses_ends_its_log_with_why() {
    for (state, reason) in [
        (Queue::Full, RunFailure::QueueFull),
        (Queue::Down, RunFailure::QueueUnavailable),
    ] {
        let queue = MemoryRuns {
            queue: state,
            ..MemoryRuns::default()
        };

        let refused = runs::start(
            &queue,
            &queue,
            Mode::Run,
            Channel::Stable,
            files("fn main() {}"),
        )
        .await;

        match (state, refused) {
            (Queue::Full, Err(StartError::QueueFull))
            | (Queue::Down, Err(StartError::Unavailable(_))) => {}
            (_, other) => panic!("unexpected {other:?}"),
        }
        let log = queue.log.lock().unwrap().clone();
        assert_eq!(
            log.last().map(|(_, event)| event),
            Some(&RunEvent::Failed { reason })
        );
    }
}

// --- follow --------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn unknown_runs_have_nothing_to_follow() {
    let log = MemoryRuns::default();
    assert!(
        runs::follow(&log, &RunId::generate(), None)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn following_ends_after_the_final_event() {
    let log = MemoryRuns::default();
    let run = RunId::generate();
    for event in [
        RunEvent::Queued,
        exited(Stage::Running, 0),
        RunEvent::Queued,
    ] {
        log.log.lock().unwrap().push((run.clone(), event));
    }

    let updates: Vec<_> = runs::follow(&log, &run, None)
        .await
        .unwrap()
        .unwrap()
        .collect()
        .await;

    let updates: Vec<Update> = updates.into_iter().map(Result::unwrap).collect();
    assert_eq!(
        updates,
        [
            Update {
                sequence: Some(1),
                event: RunEvent::Queued
            },
            Update {
                sequence: Some(2),
                event: exited(Stage::Running, 0)
            },
        ]
    );
}

#[tokio::test]
async fn following_resumes_after_the_last_event_seen() {
    let log = MemoryRuns::default();
    let run = RunId::generate();
    for event in [
        RunEvent::Queued,
        RunEvent::Stage {
            stage: Stage::Building,
        },
        exited(Stage::Building, 0),
    ] {
        log.log.lock().unwrap().push((run.clone(), event));
    }

    let updates: Vec<_> = runs::follow(&log, &run, Some(1))
        .await
        .unwrap()
        .unwrap()
        .collect()
        .await;

    let sequences: Vec<_> = updates
        .into_iter()
        .map(|update| update.unwrap().sequence)
        .collect();
    assert_eq!(sequences, [Some(2), Some(3)]);
}

/// A run whose runner never reports: its follower gets a `NoReport` failure once the deadline passes, rather than
/// waiting forever. Paused time makes the deadline pass at once.
#[tokio::test(start_paused = true)]
async fn a_run_silent_past_the_deadline_is_reported_lost() {
    let log = MemoryRuns::default();
    let run = RunId::generate();
    log.log
        .lock()
        .unwrap()
        .push((run.clone(), RunEvent::Queued));
    let started = tokio::time::Instant::now();

    let updates: Vec<_> = runs::follow(&log, &run, None)
        .await
        .unwrap()
        .unwrap()
        .collect()
        .await;

    assert!(started.elapsed() >= FOLLOW);
    let last = updates.into_iter().last().unwrap().unwrap();
    assert_eq!(
        last,
        Update {
            sequence: None,
            event: RunEvent::Failed {
                reason: RunFailure::NoReport
            }
        }
    );
}

// --- cancel --------------------------------------------------------------------------------------------------------

#[tokio::test]
async fn cancelling_asks_the_queue() {
    let queue = MemoryRuns::default();
    let run = RunId::generate();

    runs::cancel(&queue, &run).await.unwrap();

    assert_eq!(*queue.cancelled.lock().unwrap(), [run]);
}

// --- execute -------------------------------------------------------------------------------------------------------

fn request(mode: Mode, main: &str) -> RunRequest {
    RunRequest {
        run_id: RunId::generate(),
        mode,
        channel: Channel::Stable,
        files: files(main),
    }
}

/// Executes `request` in `sandbox`, returning every event: those sent along the way, then the final one.
async fn execute(sandbox: &FakeSandbox, request: RunRequest, cancel: bool) -> Vec<RunEvent> {
    let (sender, mut receiver) = mpsc::channel(64);
    let cancel = async move {
        if !cancel {
            std::future::pending::<()>().await;
        }
    };
    let last = runs::execute(&sandbox, request, sender, cancel).await;
    let mut events = Vec::new();
    while let Ok(event) = receiver.try_recv() {
        events.push(event);
    }
    events.push(last);
    events
}

fn without_durations(mut events: Vec<RunEvent>) -> Vec<RunEvent> {
    if let Some(RunEvent::Exited { duration_ms, .. }) = events.last_mut() {
        *duration_ms = 0;
    }
    events
}

#[tokio::test]
async fn a_run_builds_then_runs_and_streams_its_output() {
    let sandbox = FakeSandbox {
        steps: [(
            Step::Run,
            Outcome::Exits {
                code: 0,
                stdout: "hi\n",
            },
        )]
        .into(),
        ..FakeSandbox::default()
    };

    let events =
        without_durations(execute(&sandbox, request(Mode::Run, "fn main() {}"), false).await);

    assert_eq!(
        events,
        [
            RunEvent::Stage {
                stage: Stage::Building
            },
            RunEvent::Stage {
                stage: Stage::Running
            },
            RunEvent::Output {
                stream: OutputStream::Stdout,
                data: "hi\n".into()
            },
            exited(Stage::Running, 0),
        ]
    );
    assert_eq!(*sandbox.ran.lock().unwrap(), [Step::Build, Step::Run]);
}

#[tokio::test]
async fn a_failed_build_skips_running() {
    let sandbox = FakeSandbox {
        steps: [(
            Step::Build,
            Outcome::Exits {
                code: 101,
                stdout: "",
            },
        )]
        .into(),
        ..FakeSandbox::default()
    };

    let events =
        without_durations(execute(&sandbox, request(Mode::Run, "fn main() {}"), false).await);

    assert_eq!(events.last(), Some(&exited(Stage::Building, 101)));
    assert_eq!(*sandbox.ran.lock().unwrap(), [Step::Build]);
}

#[tokio::test]
async fn tests_build_and_run_as_tests() {
    let sandbox = FakeSandbox::default();
    execute(&sandbox, request(Mode::Test, "fn main() {}"), false).await;
    assert_eq!(*sandbox.ran.lock().unwrap(), [Step::TestBuild, Step::Test]);
}

#[tokio::test(start_paused = true)]
async fn a_step_past_its_limit_is_killed_and_reported_timed_out() {
    let sandbox = FakeSandbox {
        steps: [(Step::Run, Outcome::Hangs)].into(),
        ..FakeSandbox::default()
    };

    let events = execute(&sandbox, request(Mode::Run, "fn main() {}"), false).await;

    assert!(matches!(
        events.last(),
        Some(RunEvent::Exited {
            stage: Stage::Running,
            code: None,
            timed_out: true,
            ..
        })
    ));
    assert!(sandbox.killed.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_run_is_reported_cancelled() {
    let sandbox = FakeSandbox {
        steps: [(Step::Build, Outcome::Hangs)].into(),
        ..FakeSandbox::default()
    };

    let events = execute(&sandbox, request(Mode::Run, "fn main() {}"), true).await;

    assert!(matches!(
        events.last(),
        Some(RunEvent::Exited {
            cancelled: true,
            timed_out: false,
            ..
        })
    ));
}

#[tokio::test]
async fn format_sends_only_the_files_rustfmt_changed() {
    let mut request = request(Mode::Format, "fn main(){}");
    request.files.push(File {
        path: "src/util.rs".into(),
        content: "pub fn a() {}\n".into(),
    });
    let sandbox = FakeSandbox {
        formatted: [
            ("src/main.rs".to_owned(), "fn main() {}\n".to_owned()),
            ("src/util.rs".to_owned(), "pub fn a() {}\n".to_owned()),
            ("src/extra.rs".to_owned(), String::new()),
        ]
        .into(),
        ..FakeSandbox::default()
    };

    let events = without_durations(execute(&sandbox, request, false).await);

    assert_eq!(
        events[1],
        RunEvent::Formatted {
            files: vec![File {
                path: "src/main.rs".into(),
                content: "fn main() {}\n".into()
            }]
        }
    );
    assert_eq!(events[2], exited(Stage::Building, 0));
}

#[tokio::test]
async fn the_platform_s_failures_are_reported_as_failed() {
    let refusing = FakeSandbox {
        refuses: true,
        ..FakeSandbox::default()
    };
    let unpacking = FakeSandbox {
        extract: Some(Outcome::Exits {
            code: 1,
            stdout: "",
        }),
        ..FakeSandbox::default()
    };
    let mut invalid = request(Mode::Run, "fn main() {}");
    invalid.files[0].path = "../escape.rs".into();

    for (sandbox, request, reason) in [
        (
            &refusing,
            request(Mode::Run, "fn main() {}"),
            RunFailure::SandboxStart,
        ),
        (
            &unpacking,
            request(Mode::Run, "fn main() {}"),
            RunFailure::Unpack,
        ),
        (&FakeSandbox::default(), invalid, RunFailure::InvalidJob),
    ] {
        let events = execute(sandbox, request, false).await;
        assert_eq!(events.last(), Some(&RunEvent::Failed { reason }));
    }
}

/// A runner spawns each run on its own task, with a cancel signal that is `Send` but not `Sync`.
#[test]
fn executing_is_send_with_a_send_only_cancel_signal() {
    fn assert_send(_: impl Send) {}
    let sandbox = FakeSandbox::default();
    let (sender, _receiver) = mpsc::channel(1);
    let cancel: futures::future::BoxFuture<'static, ()> = Box::pin(std::future::pending());
    assert_send(runs::execute(
        &&sandbox,
        request(Mode::Run, "fn main() {}"),
        sender,
        cancel,
    ));
}
