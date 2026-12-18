//! Runs (the execute-run use case) on the Docker sandbox, against the real sandbox image. Needs Docker and the image
//! (`task sandbox:build`), then `cargo test --test sandbox -- --ignored`.

mod support;

use std::collections::BTreeSet;
use std::time::Duration;

use codebox_application::ports::Sandbox as _;
use codebox_application::use_cases::execute_run::run_job;
use codebox_domain::run::limits::{
    FILE_BYTES, MEMORY_BYTES, OUTPUT_BYTES as OUTPUT_LIMIT, RUN as RUN_LIMIT,
};
use codebox_domain::{Channel, Mode, Project, RunEvent, Stage};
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
    let project = Project::validate(files(sources)).unwrap();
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
    let last = run_job(&sandbox(), &project, mode, channel, sender.clone(), cancel).await;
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
        running >= RUN_LIMIT && running < RUN_LIMIT + Duration::from_secs(3),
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

/// A process killed by a signal exits, as seen through `docker exec`, with 128 plus the signal's number.
const KILLED_BY: i32 = 128;
const SIGXFSZ: i32 = 25;
const MIB: u64 = 1024 * 1024;

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn ends_programs_that_use_too_much_memory_as_out_of_memory() {
    let main = format!(
        "fn main() {{\n    let mut held = Vec::new();\n    for _ in 0..{} {{\n        held.push(vec![1u8; {MIB}]);\n    }}\n    println!(\"survived\");\n}}\n",
        2 * MEMORY_BYTES / MIB
    );
    let run = run_main(&main).await;
    assert!(!run.stdout().contains("survived"), "{}", run.stdout());
    let exit = run.exit();
    assert!(exit.out_of_memory, "code {:?}: {}", exit.code, run.stderr());
    assert_eq!((exit.stage, exit.code), (Stage::Running, None));
    // The runner, and the next job, are unharmed.
    assert_eq!(
        run_main("fn main() { print!(\"after\") }").await.stdout(),
        "after"
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn limits_the_size_of_files_it_writes() {
    let main = format!(
        "use std::io::Write;\nfn main() {{\n    let mut file = std::fs::File::create(\"big\").unwrap();\n    let chunk = vec![0u8; {MIB}];\n    for _ in 0..{} {{\n        file.write_all(&chunk).unwrap();\n    }}\n    println!(\"wrote it all\");\n}}\n",
        2 * FILE_BYTES / MIB
    );
    let run = run_main(&main).await;
    assert!(!run.stdout().contains("wrote it all"), "{}", run.stdout());
    assert_eq!(
        run.exit().code,
        Some(KILLED_BY + SIGXFSZ),
        "{}",
        run.stderr()
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn sees_only_the_images_environment() {
    let run =
        run_main("fn main() { for (name, _) in std::env::vars() { println!(\"{name}\"); } }").await;
    let stdout = run.stdout();
    let names: BTreeSet<&str> = stdout.lines().collect();
    // The image's own variables and Docker's, and the channel the runner passes: nothing of the host's or the
    // runner's. A new one must be added here on purpose.
    let allowed = BTreeSet::from([
        "CARGO_HOME",
        "CARGO_INCREMENTAL",
        "CARGO_TERM_COLOR",
        "HOME",
        "HOSTNAME",
        "NIGHTLY_TOOLCHAIN",
        "PATH",
        "PWD",
        "RUSTUP_HOME",
        "RUST_VERSION",
        "SANDBOX_CHANNEL",
    ]);
    let unexpected: Vec<_> = names.difference(&allowed).collect();
    assert!(
        unexpected.is_empty(),
        "unexpected variables: {unexpected:?}"
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn sees_only_its_own_processes() {
    let main = "fn main() {\n    for entry in std::fs::read_dir(\"/proc\").unwrap().flatten() {\n        let pid = entry.file_name().into_string().unwrap();\n        if pid.parse::<u32>().is_ok() {\n            let cmdline = std::fs::read(format!(\"/proc/{pid}/cmdline\")).unwrap_or_default();\n            println!(\"{pid} {}\", String::from_utf8_lossy(&cmdline).replace('\\0', \" \").trim());\n        }\n    }\n}\n";
    let run = run_main(main).await;
    let stdout = run.stdout();
    let processes: Vec<&str> = stdout.lines().collect();
    // The container's idle process, and the program itself.
    assert!(processes.contains(&"1 sleep 120"), "{processes:?}");
    assert_eq!(processes.len(), 2, "{processes:?}");
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn runs_unprivileged() {
    let run = run_main(
        "fn main() { print!(\"{}\", std::fs::read_to_string(\"/proc/self/status\").unwrap()) }",
    )
    .await;
    let status = run.stdout();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}:")))
            .map(str::trim)
            .unwrap_or_else(|| panic!("no {name} in {status}"))
            .to_owned()
    };
    // Real, effective, saved and filesystem ids: the image's `sandbox` user, never root.
    assert!(
        field("Uid").split_whitespace().all(|id| id != "0"),
        "{status}"
    );
    assert_eq!(u64::from_str_radix(&field("CapEff"), 16), Ok(0), "{status}");
    assert_eq!(u64::from_str_radix(&field("CapPrm"), 16), Ok(0), "{status}");
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn caps_output() {
    let run =
        run_main("fn main() { for _ in 0..100_000 { println!(\"{}\", \"x\".repeat(80)); } }").await;
    let exit = run.exit();
    assert!(exit.truncated);
    assert_eq!(run.stdout().len(), OUTPUT_LIMIT);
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
