//! `GET /analyzer/{channel}`: the editor's WebSocket to a rust-analyzer. See docs/architecture.md,
//! *Code intelligence*.

use codebox_protocol::Channel;
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use laravel::axum::body::Body;
use laravel::axum::http::{self, header};
use laravel::prelude::*;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::services::analyzers::{Analyzers, socket_config};

const WEBSOCKET: &str = "websocket";
const WEBSOCKET_VERSION: &str = "13";
const SEC_WEBSOCKET_KEY: &str = "sec-websocket-key";
const SEC_WEBSOCKET_VERSION: &str = "sec-websocket-version";
const SEC_WEBSOCKET_ACCEPT: &str = "sec-websocket-accept";

/// Upgrades the request to a WebSocket and relays it to a new analyzer session.
///
/// Laravel's own WebSockets (Reverb) broadcast from server to browser; LSP needs a raw two-way socket,
/// so this takes the connection from hyper. Browsers don't protect WebSockets with CORS or CSRF, so only
/// pages from this site may open one.
pub async fn show(
    analyzers: Inject<Analyzers>,
    Params(channel): Params<Channel>,
    mut request: Request,
) -> laravel::Result<http::Response<Body>> {
    let is_upgrade = request
        .header(header::UPGRADE)
        .is_some_and(|upgrade| upgrade.eq_ignore_ascii_case(WEBSOCKET));
    let key = request.header(SEC_WEBSOCKET_KEY).map(str::to_owned);
    let (true, Some(key)) = (is_upgrade, key) else {
        return Err(laravel::abort_with(
            StatusCode::BAD_REQUEST,
            "Expected a WebSocket upgrade.",
        ));
    };
    if request.header(SEC_WEBSOCKET_VERSION) != Some(WEBSOCKET_VERSION) {
        return Err(laravel::abort(StatusCode::UPGRADE_REQUIRED));
    }
    if request.header(header::ORIGIN) != Some(request.origin().as_str()) {
        return Err(laravel::abort(StatusCode::FORBIDDEN));
    }
    let Some(upgrade) = request.extensions_mut().remove::<OnUpgrade>() else {
        return Err(laravel::abort_with(
            StatusCode::BAD_REQUEST,
            "This connection can't be upgraded.",
        ));
    };

    let admission = analyzers.admit(request.ip());
    let analyzers = analyzers.clone();
    tokio::spawn(async move {
        match upgrade.await {
            Ok(upgraded) => {
                let socket =
                    WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(socket_config())).await;
                analyzers.relay(socket, channel, admission).await;
            }
            Err(error) => tracing::debug!(%error, "the WebSocket upgrade didn't complete"),
        }
    });

    Ok(http::Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::CONNECTION, "upgrade")
        .header(header::UPGRADE, WEBSOCKET)
        .header(SEC_WEBSOCKET_ACCEPT, derive_accept_key(key.as_bytes()))
        .body(Body::empty())
        .expect("a valid response"))
}
