//! Jobs against the real sandbox image. Needs Docker and the image (`task sandbox:build`), then
//! `cargo test --test sandbox -- --ignored`.

mod support;

use std::time::Duration;

use codebox_protocol::{Mode, Project, Stage};
use codebox_runner::job::run_job;
use codebox_runner::output::OUTPUT_LIMIT;
use support::{Run, files, sandbox};
use tokio::sync::mpsc;
use tokio::time::Instant;

async fn run_until(mode: Mode, sources: &[(&str, &str)], cancel_after: Option<Duration>) -> Run {
    let project = Project::validate(files(sources)).unwrap();
    let (sender, mut receiver) = mpsc::channel(1024);
    let started = Instant::now();
    let collecting = tokio::spawn(async move {
        let mut timeline = Vec::new();
        while let Some(event) = receiver.recv().await {
            timeline.push((started.elapsed(), event));
        }
        timeline
    });
    let cancel = async move {
        match cancel_after {
            Some(delay) => tokio::time::sleep(delay).await,
            None => std::future::pending().await,
        }
    };
    let last = run_job(&sandbox(), &project, mode, sender.clone(), cancel).await;
    let finished_at = started.elapsed();
    sender.send(last).await.unwrap();
    drop(sender);
    Run {
        timeline: collecting.await.unwrap(),
        finished_at,
    }
}

async fn run(mode: Mode, sources: &[(&str, &str)]) -> Run {
    run_until(mode, sources, None).await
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
        .find(|(_, event)| matches!(event, codebox_protocol::RunEvent::Output { data, .. } if data.contains("first")))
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
        &[(
            "src/main.rs",
            "fn main() { loop { std::hint::spin_loop(); } }",
        )],
        Some(Duration::from_secs(3)),
    )
    .await;
    let exit = run.exit();
    assert!(exit.cancelled && !exit.timed_out);
    assert_eq!(exit.code, None);
    assert!(
        run.finished_at < Duration::from_secs(8),
        "took {:?}; events: {:?}",
        run.finished_at,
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
    assert!(exit.duration_ms < 20_000, "took {}ms", exit.duration_ms);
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
    assert_eq!(run.stdout().len(), OUTPUT_LIMIT);
    assert_eq!(exit.code, Some(0));
}
