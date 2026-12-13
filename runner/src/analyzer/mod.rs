//! Analyzer sessions: rust-analyzer in a sandbox container per editor session, relayed to the browser
//! through NATS core by web. See docs/architecture.md, *Code intelligence*.

pub mod lsp;
pub mod session;

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;

use async_nats::Subscriber;
use codebox_protocol::analyzer::{SessionEnded, StartAnalyzer, StartReply};
use codebox_protocol::nats::{
    ANALYZER_HEARTBEAT, ANALYZER_LIFETIME, ANALYZER_MAX_MESSAGE_BYTES, ANALYZER_START_SUBJECT,
    ANALYZERS_QUEUE_GROUP, lsp_alive_subject, lsp_close_subject, lsp_ended_subject, lsp_in_subject,
    lsp_out_subject,
};
use codebox_protocol::{AnalyzerFailure, Channel, SessionId};
use futures::StreamExt;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore, mpsc};
use tracing::Instrument;

use self::session::{Analyzer, BACKLOG};
use crate::sandbox::Sandbox;

/// How many analyzers a runner holds: sessions in use, plus warm ones waiting for a session.
#[derive(Debug, Clone, Copy)]
pub struct Capacity {
    pub sessions: usize,
    pub warm: usize,
}

/// Answers start requests from web and runs each session.
pub struct Analyzers {
    client: async_nats::Client,
    start_subject: String,
    sandbox: Sandbox,
    sessions: Arc<Semaphore>,
    pool: Arc<Pool>,
}

impl Analyzers {
    pub fn new(client: async_nats::Client, sandbox: Sandbox, capacity: Capacity) -> Self {
        Self {
            client,
            start_subject: ANALYZER_START_SUBJECT.into(),
            pool: Arc::new(Pool {
                sandbox: sandbox.clone(),
                size: capacity.warm,
                warm: Mutex::new(VecDeque::new()),
                refilling: Mutex::new(()),
            }),
            sandbox,
            sessions: Arc::new(Semaphore::new(capacity.sessions)),
        }
    }

    /// Listens for start requests on `subject` instead of web's: tests use their own, so other
    /// runners on the same NATS can't take their requests.
    pub fn with_start_subject(mut self, subject: impl Into<String>) -> Self {
        self.start_subject = subject.into();
        self
    }

    /// Answers start requests until `shutdown` resolves. Sessions in progress end with the process,
    /// and their containers with them.
    pub async fn serve(&self, shutdown: impl Future<Output = ()>) {
        let mut requests = match self
            .client
            .queue_subscribe(self.start_subject.clone(), ANALYZERS_QUEUE_GROUP.into())
            .await
        {
            Ok(requests) => requests,
            Err(error) => {
                tracing::error!(%error, "subscribing to analyzer requests failed; no analyzers on this runner");
                return;
            }
        };
        Pool::refill(&self.pool);
        let mut shutdown = std::pin::pin!(shutdown);
        loop {
            tokio::select! {
                request = requests.next() => match request {
                    Some(request) => self.start(request).await,
                    None => break,
                },
                () = &mut shutdown => break,
            }
        }
    }

    async fn start(&self, request: async_nats::Message) {
        let Some(reply) = request.reply.clone() else {
            return;
        };
        let start: StartAnalyzer = match serde_json::from_slice(&request.payload) {
            Ok(start) => start,
            Err(error) => {
                tracing::warn!(%error, "dropping a malformed analyzer request");
                return;
            }
        };
        let answer = |answer: StartReply| {
            let client = self.client.clone();
            let reply = reply.clone();
            async move {
                let payload = serde_json::to_vec(&answer).expect("replies always serialize");
                if let Err(error) = client.publish(reply, payload.into()).await {
                    tracing::warn!(%error, "answering an analyzer request failed");
                }
            }
        };
        let Ok(slot) = self.sessions.clone().try_acquire_owned() else {
            answer(StartReply::Refused {
                reason: AnalyzerFailure::Capacity,
            })
            .await;
            return;
        };
        // Subscribed before answering, so nothing the browser sends after `started` is missed.
        let subscribed = async {
            let incoming = self
                .client
                .subscribe(lsp_in_subject(&start.session))
                .await?;
            let close = self
                .client
                .subscribe(lsp_close_subject(&start.session))
                .await?;
            Ok::<_, async_nats::SubscribeError>((incoming, close))
        };
        let (incoming, close) = match subscribed.await {
            Ok(subscriptions) => subscriptions,
            Err(error) => {
                tracing::warn!(%error, "subscribing to a session's subjects failed");
                answer(StartReply::Refused {
                    reason: AnalyzerFailure::Unavailable,
                })
                .await;
                return;
            }
        };
        answer(StartReply::Started).await;

        let span =
            tracing::info_span!("analyzer", session = %start.session, channel = ?start.channel);
        let session = Session {
            client: self.client.clone(),
            sandbox: self.sandbox.clone(),
            pool: self.pool.clone(),
            id: start.session,
            channel: start.channel,
        };
        tokio::spawn(session.run(incoming, close, slot).instrument(span));
    }
}

struct Session {
    client: async_nats::Client,
    sandbox: Sandbox,
    pool: Arc<Pool>,
    id: SessionId,
    channel: Channel,
}

impl Session {
    async fn run(self, incoming: Subscriber, mut close: Subscriber, slot: OwnedSemaphorePermit) {
        tracing::info!("started");
        let (outgoing, mut relayed) = mpsc::channel::<Vec<u8>>(BACKLOG);
        let publisher = {
            let client = self.client.clone();
            let subject = lsp_out_subject(&self.id);
            tokio::spawn(async move {
                while let Some(message) = relayed.recv().await {
                    if message.len() > ANALYZER_MAX_MESSAGE_BYTES {
                        tracing::warn!(
                            bytes = message.len(),
                            "dropping a message too large to relay"
                        );
                        continue;
                    }
                    if let Err(error) = client.publish(subject.clone(), message.into()).await {
                        tracing::warn!(%error, "relaying a message failed");
                    }
                }
            })
        };

        let work = async {
            let analyzer = match self.pool.take(self.channel).await {
                Some(warm) => warm,
                None => match Analyzer::launch(&self.sandbox, self.channel).await {
                    Ok(cold) => cold,
                    Err(error) => {
                        tracing::error!(%error, "starting an analyzer failed");
                        return Some(AnalyzerFailure::Crashed);
                    }
                },
            };
            Pool::refill(&self.pool);
            analyzer
                .serve(incoming.map(|message| message.payload.to_vec()), outgoing)
                .await
        };
        // Beats from the start, so web doesn't give up on a session still launching.
        let heartbeat = async {
            let subject = lsp_alive_subject(&self.id);
            let mut beat = tokio::time::interval(ANALYZER_HEARTBEAT);
            loop {
                beat.tick().await;
                let _ = self.client.publish(subject.clone(), "".into()).await;
            }
        };
        let ended = tokio::select! {
            ended = work => ended,
            _ = close.next() => None,
            () = heartbeat => None,
        };
        // Everything rust-analyzer said goes out before the last word.
        let _ = publisher.await;
        match ended {
            Some(reason) => {
                tracing::info!(%reason, "ended");
                let payload = serde_json::to_vec(&SessionEnded { reason }).expect("serializes");
                let _ = self
                    .client
                    .publish(lsp_ended_subject(&self.id), payload.into())
                    .await;
                let _ = self.client.flush().await;
            }
            None => tracing::info!("closed by the browser"),
        }
        drop(slot);
    }
}

/// Analyzers that have already indexed the workspace. Every session's workspace is the image's, so any
/// warm analyzer serves any stable session; each serves one, and its container is removed after.
struct Pool {
    sandbox: Sandbox,
    size: usize,
    warm: Mutex<VecDeque<Analyzer>>,
    refilling: Mutex<()>,
}

impl Pool {
    /// A warm analyzer for `channel`, if one is ready. Only stable is kept warm.
    async fn take(&self, channel: Channel) -> Option<Analyzer> {
        if channel != Channel::Stable {
            return None;
        }
        let mut warm = self.warm.lock().await;
        // One that has waited a whole session lifetime is near its container's end.
        while let Some(analyzer) = warm.pop_front() {
            if analyzer.launched.elapsed() < ANALYZER_LIFETIME {
                return Some(analyzer);
            }
        }
        None
    }

    /// Tops the pool up in the background; a refill already in progress covers it.
    fn refill(pool: &Arc<Self>) {
        let pool = pool.clone();
        tokio::spawn(async move {
            let Ok(_refilling) = pool.refilling.try_lock() else {
                return;
            };
            while pool.warm.lock().await.len() < pool.size {
                let warmed = async {
                    let mut analyzer = Analyzer::launch(&pool.sandbox, Channel::Stable).await?;
                    analyzer.index().await?;
                    Ok::<_, session::LaunchError>(analyzer)
                };
                match warmed.await {
                    Ok(analyzer) => {
                        tracing::info!("warm analyzer ready");
                        pool.warm.lock().await.push_back(analyzer);
                    }
                    Err(error) => {
                        // Tried again when the next session takes from the pool.
                        tracing::error!(%error, "warming an analyzer failed");
                        return;
                    }
                }
            }
        });
    }
}
