use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use codebox_runner::sandbox::Sandbox;
use codebox_runner::{AppState, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower::ServiceExt;

fn app() -> axum::Router {
    router(AppState {
        token: "secret".into(),
        sandbox: Sandbox {
            image: "unused".into(),
            runtime: "runc".into(),
        },
        slots: Arc::new(Semaphore::new(1)),
    })
}

async fn post_run(token: Option<&str>, body: Value) -> (StatusCode, Value) {
    let mut request = Request::post("/run").header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = app()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn health_is_open() {
    let response = app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn run_requires_the_token() {
    let body =
        json!({ "mode": "run", "files": [{ "path": "src/main.rs", "content": "fn main() {}" }] });
    assert_eq!(
        post_run(None, body.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post_run(Some("wrong"), body).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn invalid_projects_are_rejected_before_reaching_the_sandbox() {
    let body = json!({ "mode": "run", "files": [{ "path": "../escape.rs", "content": "" }] });
    let (status, json) = post_run(Some("secret"), body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(json["error"].as_str().unwrap().contains("../escape.rs"));
}

#[tokio::test]
async fn unknown_modes_are_rejected() {
    let body = json!({ "mode": "deploy", "files": [] });
    assert_eq!(
        post_run(Some("secret"), body).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}
