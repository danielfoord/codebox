pub mod project;
pub mod sandbox;

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::project::{File, Mode, Project};
use crate::sandbox::Sandbox;

/// How long a request waits for a free sandbox slot before getting a 429.
const QUEUE_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct AppState {
    pub token: Arc<str>,
    pub sandbox: Sandbox,
    pub slots: Arc<Semaphore>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/run", post(run))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .with_state(state)
}

#[derive(Deserialize)]
struct RunRequest {
    files: Vec<File>,
    mode: Mode,
}

async fn run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<RunRequest>,
) -> Response {
    if !authorized(&headers, &state.token) {
        return error(StatusCode::UNAUTHORIZED, "missing or invalid token");
    }
    let project = match Project::validate(request.files) {
        Ok(project) => project,
        Err(invalid) => return error(StatusCode::UNPROCESSABLE_ENTITY, &invalid.to_string()),
    };
    let Ok(Ok(_slot)) = tokio::time::timeout(QUEUE_WAIT, state.slots.clone().acquire_owned()).await
    else {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "the sandbox is busy, try again shortly",
        );
    };

    match state.sandbox.run(&project, request.mode).await {
        Ok(outcome) => Json(outcome).into_response(),
        Err(failure) => {
            tracing::error!(%failure, "sandbox failed to start");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the sandbox failed to start",
            )
        }
    }
}

/// gVisor (`runsc`) is the isolation boundary. Any other runtime runs user code on the host kernel,
/// so it needs an explicit opt-in, meant for local development where gVisor isn't available.
pub fn ensure_isolated_runtime(runtime: &str, allow_insecure: bool) -> Result<(), String> {
    if runtime == "runsc" || allow_insecure {
        Ok(())
    } else {
        Err(format!(
            "refusing to run user code with runtime `{runtime}`: only `runsc` (gVisor) isolates it from the host kernel. \
             Set RUNNER_ALLOW_INSECURE_RUNTIME=true to allow it in local development."
        ))
    }
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|given| given == token)
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::ensure_isolated_runtime;

    #[test]
    fn only_gvisor_is_allowed_without_opting_in() {
        assert!(ensure_isolated_runtime("runsc", false).is_ok());
        assert!(
            ensure_isolated_runtime("runc", false)
                .unwrap_err()
                .contains("RUNNER_ALLOW_INSECURE_RUNTIME")
        );
        assert!(ensure_isolated_runtime("runc", true).is_ok());
    }
}
