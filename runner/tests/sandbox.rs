//! End-to-end jobs against the real sandbox image. Needs Docker and the image:
//! `docker compose --profile images build sandbox`, then `cargo test -- --ignored`.
//! SANDBOX_IMAGE and RUNNER_RUNTIME select the image and runtime (default: codebox-sandbox:dev, runc).

use codebox_runner::project::{File, Mode, Project};
use codebox_runner::sandbox::{OUTPUT_LIMIT, Outcome, Sandbox};

fn sandbox() -> Sandbox {
    Sandbox {
        image: std::env::var("SANDBOX_IMAGE").unwrap_or_else(|_| "codebox-sandbox:dev".into()),
        runtime: std::env::var("RUNNER_RUNTIME").unwrap_or_else(|_| "runc".into()),
    }
}

async fn run(mode: Mode, files: &[(&str, &str)]) -> Outcome {
    let files = files
        .iter()
        .map(|(path, content)| File {
            path: (*path).into(),
            content: (*content).into(),
        })
        .collect();
    sandbox()
        .run(&Project::validate(files).unwrap(), mode)
        .await
        .unwrap()
}

async fn run_main(main: &str) -> Outcome {
    run(Mode::Run, &[("src/main.rs", main)]).await
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn runs_a_multi_file_project_with_an_allowlisted_crate() {
    let outcome = run(
        Mode::Run,
        &[
            ("src/main.rs", "mod shapes;\nfn main() { println!(\"{}\", shapes::area(3.0)); }\n"),
            ("src/shapes.rs", "pub fn area(r: f64) -> String { serde_json::json!({ \"area\": r * r }).to_string() }\n"),
        ],
    )
    .await;
    assert_eq!(outcome.exit_code, Some(0), "{}", outcome.stderr);
    assert_eq!(outcome.stdout, "{\"area\":9.0}\n");
    assert!(!outcome.timed_out);
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn each_job_builds_its_own_code() {
    assert_eq!(
        run_main("fn main() { print!(\"one\") }").await.stdout,
        "one"
    );
    assert_eq!(
        run_main("fn main() { print!(\"two\") }").await.stdout,
        "two"
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn reports_compile_errors() {
    let outcome = run(
        Mode::Build,
        &[("src/main.rs", "fn main() { let x: u32 = \"no\"; }")],
    )
    .await;
    assert_ne!(outcome.exit_code, Some(0));
    assert!(
        outcome.stderr.contains("error[E0308]"),
        "{}",
        outcome.stderr
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn runs_tests() {
    let main = "fn main() {}\n#[test]\nfn adds() { assert_eq!(1 + 1, 2); }\n#[test]\nfn fails() { assert_eq!(1, 2); }\n";
    let outcome = run(Mode::Test, &[("src/main.rs", main)]).await;
    assert_ne!(outcome.exit_code, Some(0));
    assert!(
        outcome.stdout.contains("1 passed; 1 failed"),
        "{}",
        outcome.stdout
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn stops_programs_that_run_too_long() {
    let outcome = run_main("fn main() { loop { std::hint::spin_loop(); } }").await;
    assert!(outcome.timed_out);
    assert!(
        outcome.duration_ms < 20_000,
        "took {}ms",
        outcome.duration_ms
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn has_no_network() {
    let main = "fn main() { std::net::TcpStream::connect((\"1.1.1.1\", 80)).unwrap(); }";
    let outcome = run_main(main).await;
    assert_ne!(outcome.exit_code, Some(0));
    assert!(
        outcome.stderr.contains("unreachable") || outcome.stderr.contains("Network"),
        "{}",
        outcome.stderr
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn limits_process_count() {
    let main = "fn main() {\n    let spawned = (0..2000).map(|_| std::thread::Builder::new().spawn(|| std::thread::park())).take_while(Result::is_ok).count();\n    println!(\"{spawned}\");\n}\n";
    let outcome = run_main(main).await;
    let spawned: usize = outcome.stdout.trim().parse().expect(&outcome.stderr);
    assert!(spawned < 256, "spawned {spawned} threads");
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn cannot_write_outside_its_workspace() {
    let outcome = run_main("fn main() { std::fs::write(\"/etc/codebox\", \"x\").unwrap(); }").await;
    assert_ne!(outcome.exit_code, Some(0));
    assert!(
        outcome.stderr.contains("Permission denied"),
        "{}",
        outcome.stderr
    );
}

#[tokio::test]
#[ignore = "needs Docker and the sandbox image"]
async fn caps_output() {
    let outcome =
        run_main("fn main() { for _ in 0..100_000 { println!(\"{}\", \"x\".repeat(80)); } }").await;
    assert!(outcome.truncated);
    assert_eq!(outcome.stdout.len(), OUTPUT_LIMIT);
    assert_eq!(outcome.exit_code, Some(0));
}
