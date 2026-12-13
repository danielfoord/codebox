use codebox_runner::analyzer::{Analyzers, Capacity};
use codebox_runner::sandbox::{GVISOR_RUNTIME, Sandbox};
use codebox_runner::worker::Worker;
use codebox_runner::{ALLOW_INSECURE_RUNTIME, ensure_isolated_runtime};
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

    let sandbox = Sandbox {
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
    let capacity = Capacity {
        sessions: env("RUNNER_ANALYZERS", "6")
            .parse()
            .expect("RUNNER_ANALYZERS is a number"),
        warm: env("RUNNER_ANALYZER_POOL", "1")
            .parse()
            .expect("RUNNER_ANALYZER_POOL is a number"),
    };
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
        analyzers = capacity.sessions,
        warm_analyzers = capacity.warm,
        "runner ready"
    );

    let analyzers = Analyzers::new(worker.client(), sandbox.clone(), capacity);
    let shutdown = shutdown().shared();
    tokio::join!(worker.run(shutdown.clone()), analyzers.serve(shutdown));
    // Jobs have drained; analyzer sessions and the warm pool end here, before the process does.
    remove_containers(&sandbox, "still running at shutdown").await;
    tracing::info!("stopped");
}

async fn remove_containers(sandbox: &Sandbox, which: &str) {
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
