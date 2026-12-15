//! Runs Codebox jobs: pulls them from NATS JetStream, executes them in gVisor sandbox containers, and
//! streams their events back (docs/architecture.md, *Run pipeline*). Configuration and wiring only: the
//! work is the execute-run use case's, on the infrastructure's NATS and Docker adapters.

use codebox_infrastructure::nats::worker::Worker;
use codebox_infrastructure::sandbox::{
    ALLOW_INSECURE_RUNTIME, DockerSandbox, GVISOR_RUNTIME, ensure_isolated_runtime,
};
use futures::FutureExt;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

/// Written once the runner is connected and consuming; the container healthcheck looks for it.
const READY_FILE: &str = "/tmp/runner-ready";

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let sandbox = DockerSandbox {
        image: env("SANDBOX_IMAGE", "codebox-sandbox:dev"),
        runtime: env("RUNNER_RUNTIME", GVISOR_RUNTIME),
        owner: env("RUNNER_NAME", "runner"),
    };
    let allow_insecure = env(ALLOW_INSECURE_RUNTIME, "false") == "true";
    if let Err(refusal) = ensure_isolated_runtime(&sandbox.runtime, allow_insecure) {
        tracing::error!("{refusal}");
        std::process::exit(1);
    }
    if sandbox.runtime != GVISOR_RUNTIME {
        tracing::warn!(
            runtime = sandbox.runtime,
            "user code is NOT isolated from the host kernel; local development only"
        );
    }
    let concurrency: u32 = env("RUNNER_CONCURRENCY", "2")
        .parse()
        .expect("RUNNER_CONCURRENCY is a number");
    let nats_url = env("NATS_URL", "nats://127.0.0.1:4222");
    remove_containers(&sandbox, "left behind by an earlier run").await;

    let worker = match Worker::connect(&nats_url, sandbox.clone(), concurrency).await {
        Ok(worker) => worker,
        Err(error) => {
            tracing::error!(%error, nats_url, "connecting to NATS failed");
            std::process::exit(1);
        }
    };
    let _ = std::fs::write(READY_FILE, "");
    tracing::info!(
        nats_url,
        image = sandbox.image,
        runtime = sandbox.runtime,
        concurrency,
        "runner ready"
    );

    worker.run(shutdown().shared()).await;
    // Jobs have drained; anything left goes before the process does.
    remove_containers(&sandbox, "still running at shutdown").await;
    tracing::info!("stopped");
}

async fn remove_containers(sandbox: &DockerSandbox, which: &str) {
    match sandbox.remove_all().await {
        Ok(0) => {}
        Ok(removed) => tracing::info!(removed, "removed containers {which}"),
        Err(error) => tracing::error!(%error, "removing containers {which} failed"),
    }
}

fn env(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_owned())
}

async fn shutdown() {
    let mut terminate = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
}
