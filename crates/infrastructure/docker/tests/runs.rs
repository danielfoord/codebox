//! Runs executed in the real sandbox image: the application's `execute` over [`DockerSandbox`]. Needs Docker and the
//! image (`task sandbox:build`), then `cargo test --test runs -- --ignored`.

mod support;

use std::time::Duration;

use codebox_application::runs;
use codebox_application::runs::ports::Sandbox;
use codebox_docker::DockerSandbox;
use codebox_domain::runs::limits::{OUTPUT_BYTES, RUN};
use codebox_domain::{Channel, Mode, RunEvent, RunId, RunRequest, Stage};
use support::{Run, containers, files, sandbox};
use tokio::sync::mpsc;
use tokio::time::Instant;

/// Runs a job, collecting its events. With `cancel_after_running`, cancels it that long after it
/// reaches the running stage: timing from the start would include container startup, which takes
/// seconds on a busy CI machine.
async fn run_until(
    mode: Mode,
    channel: Channel,
    sources: &[(&str, &str)],
    cancel_after_running: Option<Duration>,
) -> Run {
    let request = RunRequest {
        run_id: RunId::generate(),
        mode,
        channel,
        files: files(sources),
    };
    let (sender, mut receiver) = mpsc::channel(1024);
    let (running, reached_running) = tokio::sync::oneshot::channel::<()>();
    let started = Instant::now();
    let collecting = tokio::spawn(async move {
        let mut running = Some(running);
        let mut timeline = Vec::new();
        while let Some(event) = receiver.recv().await {
            if event
                == (RunEvent::Stage {
                    stage: Stage::Running,
                })
            {
                running.take().map(|running| running.send(()));
            }
            timeline.push((started.elapsed(), event));
        }
        timeline
    });
    let cancelled_at = std::sync::Arc::new(std::sync::Mutex::new(None));
    let cancel = {
        let cancelled_at = cancelled_at.clone();
        async move {
            match cancel_after_running {
                Some(delay) if reached_running.await.is_ok() => {
                    tokio::time::sleep(delay).await;
                    *cancelled_at.lock().unwrap() = Some(started.elapsed());
                }
                _ => std::future::pending().await,
            }
        }
    };
    let sandbox: DockerSandbox = sandbox();
    let last = runs::execute(&sandbox, request, sender.clone(), cancel).await;
    let finished_at = started.elapsed();
    sender.send(last).await.unwrap();
    drop(sender);
    Run {
        timeline: collecting.await.unwrap(),
        finished_at,
        cancelled_at: *cancelled_at.lock().unwrap(),
    }
}

async fn run(mode: Mode, sources: &[(&str, &str)]) -> Run {
    run_until(mode, Channel::Stable, sources, None).await
}

async fn run_main(main: &str) -> Run {
    run(Mode::Run, &[("src/main.rs", main)]).await
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn runs_a_multi_file_project_with_an_allowlisted_crate() {
    let run = run(
        Mode::Run,
        &[
            ("src/main.rs", "mod shapes;\nfn main() { println!(\"{}\", shapes::area(3.0)); }\n"),
            ("src/shapes.rs", "pub fn area(r: f64) -> String { serde_json::json!({ \"area\": r * r }).to_string() }\n"),
        ],
    )
    .await;
    let exit = run.exit();
    assert_eq!(exit.code, Some(0), "{}", run.stderr());
    assert_eq!(run.stdout(), "{\"area\":9.0}\n");
    assert_eq!(run.stages(), [Stage::Building, Stage::Running]);
    assert!(!exit.timed_out && !exit.cancelled);
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn each_job_builds_its_own_code() {
    assert_eq!(
        run_main("fn main() { print!(\"one\") }").await.stdout(),
        "one"
    );
    assert_eq!(
        run_main("fn main() { print!(\"two\") }").await.stdout(),
        "two"
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn build_mode_stops_after_building() {
    let run = run(
        Mode::Build,
        &[("src/main.rs", "fn main() { println!(\"not run\") }")],
    )
    .await;
    assert_eq!(run.stages(), [Stage::Building]);
    assert_eq!(run.exit().code, Some(0));
    assert_eq!(run.exit().stage, Stage::Building);
    assert!(run.stdout().is_empty());
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn reports_compile_errors_and_skips_running() {
    let run = run(
        Mode::Run,
        &[("src/main.rs", "fn main() { let x: u32 = \"no\"; }")],
    )
    .await;
    let exit = run.exit();
    assert_eq!(exit.stage, Stage::Building);
    assert_ne!(exit.code, Some(0));
    assert_eq!(run.stages(), [Stage::Building]);
    assert!(run.stderr().contains("error[E0308]"), "{}", run.stderr());
}

// `test` (the built-in bench harness crate) is a long-standing unstable feature.
const FEATURE_GATED: &str = "#![feature(test)]\nextern crate test;\nfn main() { println!(\"{}\", serde_json::json!(test::black_box(true))); }\n";

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn nightly_allows_feature_gates_with_allowlisted_crates() {
    let run = run_until(
        Mode::Run,
        Channel::Nightly,
        &[("src/main.rs", FEATURE_GATED)],
        None,
    )
    .await;
    assert_eq!(run.exit().code, Some(0), "{}", run.stderr());
    assert_eq!(run.stdout(), "true\n");
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn stable_rejects_feature_gates() {
    let run = run(Mode::Build, &[("src/main.rs", FEATURE_GATED)]).await;
    assert_ne!(run.exit().code, Some(0));
    assert!(run.stderr().contains("error[E0554]"), "{}", run.stderr());
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn runs_tests() {
    let main = "fn main() {}\n#[test]\nfn adds() { assert_eq!(1 + 1, 2); }\n#[test]\nfn fails() { assert_eq!(1, 2); }\n";
    let run = run(Mode::Test, &[("src/main.rs", main)]).await;
    assert_eq!(run.stages(), [Stage::Building, Stage::Running]);
    assert_ne!(run.exit().code, Some(0));
    assert!(
        run.stdout().contains("1 passed; 1 failed"),
        "{}",
        run.stdout()
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn streams_output_while_the_program_runs() {
    let main = "use std::io::Write;\nfn main() {\n    println!(\"first\");\n    std::io::stdout().flush().unwrap();\n    std::thread::sleep(std::time::Duration::from_secs(2));\n    println!(\"second\");\n}\n";
    let run = run_main(main).await;
    let first_at = run
        .timeline
        .iter()
        .find(|(_, event)| matches!(event, codebox_domain::RunEvent::Output { data, .. } if data.contains("first")))
        .map(|(at, _)| *at)
        .expect("first line was sent");
    assert!(
        run.finished_at - first_at >= Duration::from_millis(1500),
        "first line arrived at {first_at:?}, run ended at {:?}",
        run.finished_at
    );
    assert_eq!(run.stdout(), "first\nsecond\n");
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn cancels_on_request() {
    let run = run_until(
        Mode::Run,
        Channel::Stable,
        &[(
            "src/main.rs",
            "fn main() { loop { std::hint::spin_loop(); } }",
        )],
        Some(Duration::from_secs(1)),
    )
    .await;
    let exit = run.exit();
    assert!(exit.cancelled && !exit.timed_out, "{:?}", run.timeline);
    assert_eq!(exit.code, None);
    let cancelled_at = run.cancelled_at.expect("the test cancelled the run");
    assert!(
        run.finished_at - cancelled_at < Duration::from_secs(3),
        "cancel took {:?}; events: {:?}",
        run.finished_at - cancelled_at,
        run.timeline
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn stops_programs_that_run_too_long() {
    let run = run_main("fn main() { loop { std::hint::spin_loop(); } }").await;
    let exit = run.exit();
    assert!(exit.timed_out && !exit.cancelled);
    assert_eq!(exit.stage, Stage::Running);
    // Measured from the running stage: container startup varies a lot on busy CI machines.
    let running = run.finished_at - run.stage_at(Stage::Running).expect("reached running");
    assert!(
        running >= RUN && running < RUN + Duration::from_secs(3),
        "ran for {running:?}"
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn has_no_network() {
    let run =
        run_main("fn main() { std::net::TcpStream::connect((\"1.1.1.1\", 80)).unwrap(); }").await;
    assert_ne!(run.exit().code, Some(0));
    assert!(
        run.stderr().contains("unreachable") || run.stderr().contains("Network"),
        "{}",
        run.stderr()
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn limits_process_count() {
    let main = "fn main() {\n    let spawned = (0..2000).map(|_| std::thread::Builder::new().spawn(|| std::thread::park())).take_while(Result::is_ok).count();\n    println!(\"{spawned}\");\n}\n";
    let run = run_main(main).await;
    let spawned: usize = run
        .stdout()
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("{}", run.stderr()));
    assert!(spawned < 256, "spawned {spawned} threads");
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn cannot_write_outside_its_workspace() {
    let run = run_main("fn main() { std::fs::write(\"/etc/codebox\", \"x\").unwrap(); }").await;
    assert_ne!(run.exit().code, Some(0));
    assert!(
        run.stderr().contains("Permission denied"),
        "{}",
        run.stderr()
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn caps_output() {
    let run =
        run_main("fn main() { for _ in 0..100_000 { println!(\"{}\", \"x\".repeat(80)); } }").await;
    let exit = run.exit();
    assert!(exit.truncated);
    assert_eq!(run.stdout().len(), OUTPUT_BYTES);
    assert_eq!(exit.code, Some(0));
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn clippy_reports_lints_without_running() {
    let run = run(
        Mode::Clippy,
        &[(
            "src/main.rs",
            "fn main() {\n    let ready = true;\n    if ready == true {\n        println!(\"never printed\");\n    }\n}\n",
        )],
    )
    .await;
    let exit = run.exit();
    assert_eq!((exit.stage, exit.code), (Stage::Building, Some(0)));
    assert_eq!(run.stages(), [Stage::Building]);
    assert!(
        run.stderr().contains("clippy::bool_comparison"),
        "{}",
        run.stderr()
    );
    assert!(!run.stdout().contains("never printed"));
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn formats_sources_and_sends_back_only_changed_files() {
    let tidy = "pub fn tidy() {}\n";
    let run = run(
        Mode::Format,
        &[
            (
                "src/main.rs",
                "mod tidy;\nfn main(){let x=1;println!(\"{x}\");}",
            ),
            ("src/tidy.rs", tidy),
        ],
    )
    .await;
    let exit = run.exit();
    assert_eq!(
        (exit.stage, exit.code),
        (Stage::Building, Some(0)),
        "{}",
        run.stderr()
    );
    let formatted = run.formatted().expect("a formatted event");
    assert_eq!(formatted.len(), 1, "only main.rs changed");
    assert_eq!(formatted[0].path, "src/main.rs");
    assert_eq!(
        formatted[0].content,
        "mod tidy;\nfn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n"
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn format_reports_syntax_errors_and_changes_nothing() {
    let run = run(Mode::Format, &[("src/main.rs", "fn main( {")]).await;
    let exit = run.exit();
    assert_eq!(exit.stage, Stage::Building);
    assert_ne!(exit.code, Some(0));
    assert!(run.formatted().is_none());
    assert!(run.stderr().contains("error"), "{}", run.stderr());
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn remove_all_removes_every_container_of_its_runner_and_no_others() {
    let (mine, theirs) = (sandbox(), sandbox());
    // Forgotten, as a runner that stops forgets them: nothing removes them on drop.
    std::mem::forget(mine.start(Channel::Stable).await.unwrap());
    std::mem::forget(mine.start(Channel::Nightly).await.unwrap());
    std::mem::forget(theirs.start(Channel::Stable).await.unwrap());
    assert_eq!(containers(&mine.owner), 2);

    assert_eq!(mine.remove_all().await.unwrap(), 2);
    assert_eq!(containers(&mine.owner), 0);
    assert_eq!(
        containers(&theirs.owner),
        1,
        "another runner's container stays"
    );
    assert_eq!(mine.remove_all().await.unwrap(), 0);
    assert_eq!(theirs.remove_all().await.unwrap(), 1);
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn remove_all_waits_out_removals_already_under_way() {
    let sandbox = sandbox();
    for _ in 0..3 {
        // Dropped: each starts its own `docker rm`, racing the one below, as at shutdown.
        drop(sandbox.start(Channel::Stable).await.unwrap());
    }
    sandbox.remove_all().await.unwrap();
    assert_eq!(containers(&sandbox.owner), 0);
}
