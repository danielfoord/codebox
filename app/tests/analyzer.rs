//! The analyzer relay against a real NATS (NATS_URL, default nats://127.0.0.1:4222; `task infra:up`).
//! Each test plays the runner on a start subject of its own, and the browser over an in-memory
//! WebSocket.

use std::time::Duration;

use app::services::analyzers::{Analyzers, socket_config};
use codebox_protocol::analyzer::{SESSION_ENDED_CLOSE_CODE, SessionEnded, StartAnalyzer, StartReply};
use codebox_protocol::nats::{
    ANALYZER_MAX_MESSAGE_BYTES, lsp_alive_subject, lsp_close_subject, lsp_ended_subject, lsp_in_subject,
    lsp_out_subject,
};
use codebox_protocol::{AnalyzerFailure, Channel, SessionId};
use futures::{SinkExt, StreamExt};
use laravel::testing::prelude::*;
use tokio::io::DuplexStream;
use tokio::sync::oneshot;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const SOCKET_BUFFER: usize = 4 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(10);

fn nats_url() -> String {
    std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into())
}

/// How the fake runner answers a start request.
#[derive(Clone, Copy)]
enum Runner {
    /// Starts the session and echoes every message back, with a heartbeat for each.
    Echo,
    /// Starts the session and then says nothing at all.
    Silent,
    /// Starts the session and ends it at once.
    Ends(AnalyzerFailure),
    Refuses(AnalyzerFailure),
}

/// A relay serving one browser socket, with `runner` answering its start request. Returns the
/// browser's end of the socket, and the session's id once the runner has it.
async fn connect(
    runner: Runner,
    analyzers: impl FnOnce(Analyzers) -> Analyzers,
) -> (WebSocketStream<DuplexStream>, oneshot::Receiver<SessionId>) {
    let nats = async_nats::connect(nats_url()).await.unwrap();
    let start_subject = format!("test.lsp.start.{}", SessionId::generate());
    let mut requests = nats.subscribe(start_subject.clone()).await.unwrap();
    nats.flush().await.unwrap();
    let runner_nats = nats.clone();
    let (started, session) = oneshot::channel();
    tokio::spawn(async move {
        let mut started = Some(started);
        while let Some(request) = requests.next().await {
            let start: StartAnalyzer = serde_json::from_slice(&request.payload).unwrap();
            if let Some(started) = started.take() {
                let _ = started.send(start.session.clone());
            }
            let reply = match runner {
                Runner::Refuses(reason) => StartReply::Refused { reason },
                _ => StartReply::Started,
            };
            let mut incoming = runner_nats.subscribe(lsp_in_subject(&start.session)).await.unwrap();
            runner_nats
                .publish(request.reply.unwrap(), serde_json::to_vec(&reply).unwrap().into())
                .await
                .unwrap();
            let nats = runner_nats.clone();
            tokio::spawn(async move {
                match runner {
                    Runner::Echo => {
                        while let Some(message) = incoming.next().await {
                            nats.publish(lsp_alive_subject(&start.session), "".into())
                                .await
                                .unwrap();
                            nats.publish(lsp_out_subject(&start.session), message.payload)
                                .await
                                .unwrap();
                        }
                    }
                    Runner::Ends(reason) => {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let ended = serde_json::to_vec(&SessionEnded { reason }).unwrap();
                        nats.publish(lsp_ended_subject(&start.session), ended.into())
                            .await
                            .unwrap();
                    }
                    Runner::Silent | Runner::Refuses(_) => {}
                }
            });
        }
    });

    let analyzers = analyzers(Analyzers::new(nats).with_start_subject(start_subject));
    let (browser, server) = tokio::io::duplex(SOCKET_BUFFER);
    tokio::spawn(async move {
        let socket = WebSocketStream::from_raw_socket(server, Role::Server, Some(socket_config())).await;
        let admission = analyzers.admit("203.0.113.7".parse().unwrap());
        analyzers.relay(socket, Channel::Stable, admission).await;
    });
    let socket = WebSocketStream::from_raw_socket(browser, Role::Client, None).await;
    (socket, session)
}

/// The next text message, or the close frame's (code, reason).
async fn next(socket: &mut WebSocketStream<DuplexStream>) -> Result<String, (u16, String)> {
    loop {
        let message = tokio::time::timeout(WAIT, socket.next())
            .await
            .expect("the relay answered in time")
            .expect("the socket is open")
            .unwrap();
        match message {
            Message::Text(text) => return Ok(text.to_string()),
            Message::Close(Some(frame)) => return Err((frame.code.into(), frame.reason.to_string())),
            _ => {}
        }
    }
}

fn ended(reason: AnalyzerFailure) -> Result<String, (u16, String)> {
    Err((SESSION_ENDED_CLOSE_CODE, reason.code().to_owned()))
}

#[tokio::test]
async fn relays_both_ways_in_order() {
    let (mut socket, _) = connect(Runner::Echo, |analyzers| analyzers).await;
    let messages: Vec<String> = (0..20)
        .map(|id| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"x"}}"#))
        .collect();
    for message in &messages {
        socket.send(Message::text(message.clone())).await.unwrap();
    }
    for message in &messages {
        assert_eq!(next(&mut socket).await.as_ref(), Ok(message));
    }
}

#[tokio::test]
async fn ends_with_the_runners_reason() {
    let (mut socket, _) = connect(Runner::Ends(AnalyzerFailure::Crashed), |analyzers| analyzers).await;
    assert_eq!(next(&mut socket).await, ended(AnalyzerFailure::Crashed));
}

#[tokio::test]
async fn a_full_runner_is_retried_then_reported() {
    let (mut socket, _) = connect(Runner::Refuses(AnalyzerFailure::Capacity), |analyzers| analyzers).await;
    assert_eq!(next(&mut socket).await, ended(AnalyzerFailure::Capacity));
}

#[tokio::test]
async fn no_runner_means_unavailable() {
    let nats = async_nats::connect(nats_url()).await.unwrap();
    let analyzers = Analyzers::new(nats).with_start_subject(format!("test.lsp.nobody.{}", SessionId::generate()));
    let (browser, server) = tokio::io::duplex(SOCKET_BUFFER);
    tokio::spawn(async move {
        let socket = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let admission = analyzers.admit("203.0.113.7".parse().unwrap());
        analyzers.relay(socket, Channel::Stable, admission).await;
    });
    let mut socket = WebSocketStream::from_raw_socket(browser, Role::Client, None).await;
    assert_eq!(next(&mut socket).await, ended(AnalyzerFailure::Unavailable));
}

#[tokio::test]
async fn a_silent_runner_is_lost() {
    let (mut socket, _) = connect(Runner::Silent, |analyzers| {
        analyzers.with_lost_after(Duration::from_millis(300))
    })
    .await;
    assert_eq!(next(&mut socket).await, ended(AnalyzerFailure::Lost));
}

#[tokio::test]
async fn oversized_messages_end_the_session_and_stop_the_runner() {
    let nats = async_nats::connect(nats_url()).await.unwrap();
    let (mut socket, session) = connect(Runner::Echo, |analyzers| analyzers).await;
    // A message the runner echoes proves the session started, so its close subject is the one to watch.
    socket.send(Message::text("{}")).await.unwrap();
    assert_eq!(next(&mut socket).await.as_deref(), Ok("{}"));
    let mut closes = nats
        .subscribe(lsp_close_subject(&session.await.unwrap()))
        .await
        .unwrap();
    nats.flush().await.unwrap();

    socket
        .send(Message::text("x".repeat(ANALYZER_MAX_MESSAGE_BYTES + 1)))
        .await
        .unwrap();
    assert_eq!(next(&mut socket).await, ended(AnalyzerFailure::OverLimit));
    tokio::time::timeout(WAIT, closes.next()).await.unwrap().unwrap();
}

#[laravel::test]
async fn refuses_requests_that_arent_websocket_upgrades(app: Application) {
    app.get("/analyzer/stable").await.assert_status(StatusCode::BAD_REQUEST);
    app.get("/analyzer/stable")
        .header("upgrade", "websocket")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .header("sec-websocket-version", "13")
        .header("origin", "https://elsewhere.example")
        .await
        .assert_status(StatusCode::FORBIDDEN);
}

#[test]
fn close_codes_are_in_the_application_range() {
    assert!(matches!(
        CloseCode::from(SESSION_ENDED_CLOSE_CODE),
        CloseCode::Library(_)
    ));
}
