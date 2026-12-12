use std::sync::Arc;

use codebox_runner::sandbox::Sandbox;
use codebox_runner::{AppState, ensure_isolated_runtime, router};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::Semaphore;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let addr = env("RUNNER_ADDR", Some("0.0.0.0:8070"));
    let sandbox = Sandbox {
        image: env("SANDBOX_IMAGE", Some("codebox-sandbox:dev")),
        runtime: env("RUNNER_RUNTIME", Some("runsc")),
    };
    let allow_insecure = env("RUNNER_ALLOW_INSECURE_RUNTIME", Some("false")) == "true";
    if let Err(refusal) = ensure_isolated_runtime(&sandbox.runtime, allow_insecure) {
        tracing::error!("{refusal}");
        std::process::exit(1);
    }
    if sandbox.runtime != "runsc" {
        tracing::warn!(
            runtime = sandbox.runtime,
            "user code is NOT isolated from the host kernel; local development only"
        );
    }
    let concurrency: usize = env("RUNNER_CONCURRENCY", Some("2"))
        .parse()
        .expect("RUNNER_CONCURRENCY is a number");
    let state = AppState {
        token: env("RUNNER_TOKEN", None).into(),
        sandbox: sandbox.clone(),
        slots: Arc::new(Semaphore::new(concurrency)),
    };

    let listener = TcpListener::bind(&addr).await.expect("bind RUNNER_ADDR");
    tracing::info!(%addr, image = sandbox.image, runtime = sandbox.runtime, concurrency, "runner listening");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown())
        .await
        .expect("serve");
}

fn env(name: &str, default: Option<&str>) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .or(default.map(str::to_owned))
        .unwrap_or_else(|| panic!("{name} must be set"))
}

async fn shutdown() {
    let mut terminate = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
