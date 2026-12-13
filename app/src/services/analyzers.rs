//! Analyzer sessions for the editor: the browser's WebSocket relayed through NATS core to a runner's
//! rust-analyzer. Web reads none of the LSP traffic; it only starts sessions, enforces the limits and
//! ends sessions with a catalogued reason. See docs/architecture.md, *Code intelligence*.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use codebox_protocol::analyzer::{SESSION_ENDED_CLOSE_CODE, SessionEnded, StartAnalyzer, StartReply};
use codebox_protocol::nats::{
    ANALYZER_LOST_AFTER, ANALYZER_MAX_MESSAGE_BYTES, ANALYZER_START_SUBJECT, lsp_alive_subject, lsp_close_subject,
    lsp_ended_subject, lsp_in_subject, lsp_out_subject,
};
use codebox_protocol::{AnalyzerFailure, Channel, SessionId};
use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};

/// Sessions one address may have open at once.
pub const SESSIONS_PER_ADDRESS: usize = 2;
/// Messages a browser may send per second. Typing sends a change and a completion request per
/// keystroke, and cancellations besides.
pub const MESSAGES_PER_SECOND: u32 = 100;
/// Runners asked for a session before giving up: each request reaches one runner, which may be full.
const START_ATTEMPTS: usize = 3;
const START_TIMEOUT: Duration = Duration::from_secs(5);
const RATE_WINDOW: Duration = Duration::from_secs(1);

#[derive(Debug, thiserror::Error)]
#[error("couldn't connect to NATS at {url}")]
pub struct ConnectError {
    url: String,
    #[source]
    source: async_nats::ConnectError,
}

pub struct Analyzers {
    client: async_nats::Client,
    start_subject: String,
    lost_after: Duration,
    open: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

/// One address's claim on a session; dropping it gives the session back.
pub struct Admission {
    address: IpAddr,
    open: Arc<Mutex<HashMap<IpAddr, usize>>>,
}

impl Drop for Admission {
    fn drop(&mut self) {
        let mut open = self.open.lock().expect("never poisoned");
        if let Some(count) = open.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.address);
            }
        }
    }
}

/// The WebSocket's limits: a little over the relay's own, so an oversized message reaches the relay and
/// ends the session with `over_limit` instead of a protocol error.
pub fn socket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(ANALYZER_MAX_MESSAGE_BYTES * 2))
        .max_frame_size(Some(ANALYZER_MAX_MESSAGE_BYTES * 2))
}

impl Analyzers {
    pub async fn connect(url: &str) -> Result<Self, ConnectError> {
        let client = async_nats::connect(url).await.map_err(|source| ConnectError {
            url: url.to_owned(),
            source,
        })?;
        Ok(Self::new(client))
    }

    pub fn new(client: async_nats::Client) -> Self {
        Self {
            client,
            start_subject: ANALYZER_START_SUBJECT.into(),
            lost_after: ANALYZER_LOST_AFTER,
            open: Arc::default(),
        }
    }

    /// Asks for sessions on `subject` instead of the runners': tests answer there themselves.
    pub fn with_start_subject(mut self, subject: impl Into<String>) -> Self {
        self.start_subject = subject.into();
        self
    }

    /// Gives up on a silent runner after `after` instead of [`ANALYZER_LOST_AFTER`]: tests don't wait 30 s.
    pub fn with_lost_after(mut self, after: Duration) -> Self {
        self.lost_after = after;
        self
    }

    /// Claims one of `address`'s sessions, or `None` when it has them all open.
    pub fn admit(&self, address: IpAddr) -> Option<Admission> {
        let mut open = self.open.lock().expect("never poisoned");
        let count = open.entry(address).or_default();
        if *count >= SESSIONS_PER_ADDRESS {
            return None;
        }
        *count += 1;
        Some(Admission {
            address,
            open: self.open.clone(),
        })
    }

    /// Starts a session and relays it until either side ends. The browser learns why a session ended
    /// from the close frame: [`SESSION_ENDED_CLOSE_CODE`] with an [`AnalyzerFailure`] code as the reason.
    pub async fn relay<S>(&self, mut socket: WebSocketStream<S>, channel: Channel, admission: Option<Admission>)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let Some(_admission) = admission else {
            end(&mut socket, AnalyzerFailure::TooManySessions).await;
            return;
        };
        let session = SessionId::generate();
        let subscribed = async {
            Ok::<_, async_nats::SubscribeError>((
                self.client.subscribe(lsp_out_subject(&session)).await?,
                self.client.subscribe(lsp_alive_subject(&session)).await?,
                self.client.subscribe(lsp_ended_subject(&session)).await?,
            ))
        };
        let Ok((mut out, mut alive, mut ended)) = subscribed.await else {
            end(&mut socket, AnalyzerFailure::Unavailable).await;
            return;
        };
        if let Err(reason) = self.start(&session, channel).await {
            end(&mut socket, reason).await;
            return;
        }

        let mut budget = Budget::new();
        let lost = tokio::time::sleep(self.lost_after);
        let mut lost = std::pin::pin!(lost);
        let reason = loop {
            tokio::select! {
                frame = socket.next() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        if text.len() > ANALYZER_MAX_MESSAGE_BYTES || !budget.spend() {
                            break Some(AnalyzerFailure::OverLimit);
                        }
                        let published = self
                            .client
                            .publish(lsp_in_subject(&session), text.as_bytes().to_vec().into())
                            .await;
                        if published.is_err() {
                            break Some(AnalyzerFailure::Unavailable);
                        }
                    }
                    // Pings are answered by the socket itself; LSP is text only.
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_) | Message::Frame(_))) => {}
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break None,
                },
                Some(message) = out.next() => {
                    // rust-analyzer speaks UTF-8 JSON; anything else isn't LSP.
                    let Ok(text) = String::from_utf8(message.payload.to_vec()) else {
                        continue;
                    };
                    if socket.send(Message::text(text)).await.is_err() {
                        break None;
                    }
                }
                Some(_) = alive.next() => lost.as_mut().reset(Instant::now() + self.lost_after),
                Some(message) = ended.next() => {
                    let ended = serde_json::from_slice::<SessionEnded>(&message.payload);
                    break Some(ended.map_or(AnalyzerFailure::Crashed, |ended| ended.reason));
                }
                () = &mut lost => break Some(AnalyzerFailure::Lost),
            }
        };
        // Harmless if the runner already ended the session; otherwise it stops it now.
        let _ = self.client.publish(lsp_close_subject(&session), "".into()).await;
        if let Some(reason) = reason {
            tracing::info!(%session, %reason, "analyzer session ended");
            end(&mut socket, reason).await;
        }
    }

    async fn start(&self, session: &SessionId, channel: Channel) -> Result<(), AnalyzerFailure> {
        let request = StartAnalyzer {
            session: session.clone(),
            channel,
        };
        let payload = serde_json::to_vec(&request).expect("requests always serialize");
        for _ in 0..START_ATTEMPTS {
            let asked = self.client.request(self.start_subject.clone(), payload.clone().into());
            let reply = match tokio::time::timeout(START_TIMEOUT, asked).await {
                Ok(Ok(reply)) => reply,
                // No runner listening, or none answered in time.
                Ok(Err(_)) | Err(_) => return Err(AnalyzerFailure::Unavailable),
            };
            match serde_json::from_slice::<StartReply>(&reply.payload) {
                Ok(StartReply::Started) => return Ok(()),
                Ok(StartReply::Refused {
                    reason: AnalyzerFailure::Capacity,
                }) => continue,
                Ok(StartReply::Refused { reason }) => return Err(reason),
                Err(_) => return Err(AnalyzerFailure::Unavailable),
            }
        }
        Err(AnalyzerFailure::Capacity)
    }
}

/// Closes the socket, saying why.
async fn end<S: AsyncRead + AsyncWrite + Unpin>(socket: &mut WebSocketStream<S>, reason: AnalyzerFailure) {
    let frame = CloseFrame {
        code: CloseCode::Library(SESSION_ENDED_CLOSE_CODE),
        reason: reason.code().into(),
    };
    let _ = socket.close(Some(frame)).await;
}

/// [`MESSAGES_PER_SECOND`], counted in fixed one-second windows.
struct Budget {
    window: Instant,
    spent: u32,
}

impl Budget {
    fn new() -> Self {
        Self {
            window: Instant::now(),
            spent: 0,
        }
    }

    fn spend(&mut self) -> bool {
        if self.window.elapsed() >= RATE_WINDOW {
            self.window = Instant::now();
            self.spent = 0;
        }
        self.spent += 1;
        self.spent <= MESSAGES_PER_SECOND
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn admits_a_few_sessions_per_address_and_takes_them_back() {
        let analyzers = Analyzers::new(
            async_nats::ConnectOptions::new()
                .retry_on_initial_connect()
                .connect("nats://127.0.0.1:1")
                .await
                .unwrap(),
        );
        let address: IpAddr = "203.0.113.7".parse().unwrap();
        let first = analyzers.admit(address).unwrap();
        let _second = analyzers.admit(address).unwrap();
        assert!(analyzers.admit(address).is_none());
        assert!(analyzers.admit("203.0.113.8".parse().unwrap()).is_some());
        drop(first);
        assert!(analyzers.admit(address).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn the_budget_refills_every_second() {
        let mut budget = Budget::new();
        for _ in 0..MESSAGES_PER_SECOND {
            assert!(budget.spend());
        }
        assert!(!budget.spend());
        tokio::time::advance(RATE_WINDOW).await;
        assert!(budget.spend());
    }
}
