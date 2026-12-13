//! Analyzer sessions end to end through NATS. Needs Docker, the sandbox image and NATS at NATS_URL
//! (default nats://127.0.0.1:4222; `docker compose up -d nats`), then
//! `cargo test --test analyzer -- --ignored --test-threads=1` (one at a time: each analyzer takes up
//! to 1.5 GB).

mod support;

use std::time::Duration;

use codebox_protocol::analyzer::{SessionEnded, StartAnalyzer, StartReply};
use codebox_protocol::nats::{
    lsp_close_subject, lsp_ended_subject, lsp_in_subject, lsp_out_subject,
};
use codebox_protocol::{AnalyzerFailure, Channel, SessionId};
use codebox_runner::analyzer::session::WORKSPACE_URI;
use codebox_runner::analyzer::{Analyzers, Capacity};
use codebox_runner::sandbox::OWNER_LABEL;
use futures::StreamExt;
use serde_json::{Value, json};
use support::sandbox;
use tokio::sync::oneshot;

/// Long enough for a cold analyzer to index the allowlisted crates on a busy CI machine.
const READY_TIMEOUT: Duration = Duration::from_secs(180);
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);

fn nats_url() -> String {
    std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into())
}

/// Analyzers answering in the background on a start subject of their own, so no other runner on
/// the same NATS takes the test's requests. `stop` ends it.
struct Runner {
    start_subject: String,
    /// Its sandbox's owner, which labels its containers.
    owner: String,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl Runner {
    async fn start(capacity: Capacity) -> Self {
        let client = async_nats::connect(nats_url()).await.unwrap();
        let start_subject = format!("test.lsp.start.{}", SessionId::generate());
        let sandbox = sandbox();
        let owner = sandbox.owner.clone();
        let analyzers =
            Analyzers::new(client, sandbox, capacity).with_start_subject(start_subject.clone());
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            analyzers
                .serve(async {
                    let _ = stopped.await;
                })
                .await;
        });
        // Let the queue subscription reach the server before anyone asks.
        tokio::time::sleep(Duration::from_millis(200)).await;
        Self {
            start_subject,
            owner,
            stop,
            task,
        }
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

/// The browser's side of a session, over NATS as web relays it.
struct Client {
    nats: async_nats::Client,
    session: SessionId,
    out: async_nats::Subscriber,
    next_id: u64,
}

impl Client {
    async fn start(runner: &Runner, channel: Channel) -> (StartReply, Self) {
        let nats = async_nats::connect(nats_url()).await.unwrap();
        let session = SessionId::generate();
        let out = nats.subscribe(lsp_out_subject(&session)).await.unwrap();
        let request = StartAnalyzer {
            session: session.clone(),
            channel,
        };
        let reply = nats
            .request(
                runner.start_subject.clone(),
                serde_json::to_vec(&request).unwrap().into(),
            )
            .await
            .unwrap();
        let reply: StartReply = serde_json::from_slice(&reply.payload).unwrap();
        let client = Self {
            nats,
            session,
            out,
            next_id: 0,
        };
        (reply, client)
    }

    async fn send(&self, message: Value) {
        self.nats
            .publish(
                lsp_in_subject(&self.session),
                serde_json::to_vec(&message).unwrap().into(),
            )
            .await
            .unwrap();
    }

    async fn notify(&self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .await;
    }

    /// Sends a request and waits for its response.
    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        self.until(REPLY_TIMEOUT, |message| {
            (message["id"] == json!(id) && message.get("method").is_none())
                .then(|| message["result"].clone())
        })
        .await
    }

    /// Reads messages until `found` returns something.
    async fn until<T>(
        &mut self,
        timeout: Duration,
        mut found: impl FnMut(&Value) -> Option<T>,
    ) -> T {
        tokio::time::timeout(timeout, async {
            loop {
                let message = self
                    .out
                    .next()
                    .await
                    .expect("the session's subject is open");
                let message: Value = serde_json::from_slice(&message.payload).unwrap();
                if let Some(value) = found(&message) {
                    return value;
                }
            }
        })
        .await
        .expect("the analyzer answered in time")
    }

    async fn until_ready(&mut self) {
        self.until(READY_TIMEOUT, |message| {
            (message["method"] == "experimental/serverStatus"
                && message["params"]["quiescent"] == json!(true))
            .then_some(())
        })
        .await;
    }

    async fn open(&self, path: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": uri(path), "languageId": "rust", "version": 1, "text": text } }),
        )
        .await;
    }

    async fn close(&self) {
        self.nats
            .publish(lsp_close_subject(&self.session), "".into())
            .await
            .unwrap();
        self.nats.flush().await.unwrap();
    }
}

fn uri(path: &str) -> String {
    format!("{WORKSPACE_URI}/{path}")
}

fn at(path: &str, line: u32, character: u32) -> Value {
    json!({ "textDocument": { "uri": uri(path) }, "position": { "line": line, "character": character } })
}

const MAIN: &str = "mod util;\n\nfn main() {\n    let doubled = util::double(2);\n    let text: String = doubled;\n    std::coll\n}\n";
const UTIL: &str = "pub fn double(x: i32) -> i32 {\n    x * 2\n}\n";

#[tokio::test]
#[ignore = "needs Docker, the sandbox image and NATS"]
async fn completes_hovers_navigates_and_checks() {
    let runner = Runner::start(Capacity {
        sessions: 1,
        warm: 0,
    })
    .await;
    let (reply, mut client) = Client::start(&runner, Channel::Stable).await;
    assert_eq!(reply, StartReply::Started);

    let initialized = client
        .request("initialize", json!({ "capabilities": {} }))
        .await;
    assert!(
        initialized["capabilities"]["completionProvider"].is_object(),
        "{initialized}"
    );
    client.notify("initialized", json!({})).await;
    // src/util.rs exists only in the browser: rust-analyzer must still find `mod util`.
    client.open("src/main.rs", MAIN).await;
    client.open("src/util.rs", UTIL).await;
    client.until_ready().await;

    let completion = client
        .request("textDocument/completion", at("src/main.rs", 5, 13))
        .await;
    let items = completion["items"]
        .as_array()
        .or(completion.as_array())
        .unwrap();
    assert!(
        // Modules are labelled `collections::`; editors filter on `filterText`.
        items.iter().any(|item| item["filterText"] == "collections"),
        "no `collections` in {completion}"
    );

    let hover = client
        .request("textDocument/hover", at("src/main.rs", 3, 25))
        .await;
    assert!(
        hover["contents"]
            .to_string()
            .contains("pub fn double(x: i32) -> i32"),
        "{hover}"
    );

    let definition = client
        .request("textDocument/definition", at("src/main.rs", 3, 25))
        .await;
    assert_eq!(definition[0]["uri"], uri("src/util.rs"), "{definition}");

    // `cargo check` reads the disk, so the runner writes the documents there before passing the save on.
    client
        .notify(
            "textDocument/didSave",
            json!({ "textDocument": { "uri": uri("src/main.rs") } }),
        )
        .await;
    let main = uri("src/main.rs");
    client
        .until(READY_TIMEOUT, |message| {
            let diagnostics = &message["params"]["diagnostics"];
            (message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == main
                && diagnostics.to_string().contains("mismatched types"))
            .then_some(())
        })
        .await;

    client.close().await;
    runner.stop().await;
}

#[tokio::test]
#[ignore = "needs Docker, the sandbox image and NATS"]
async fn refuses_sessions_beyond_capacity() {
    let runner = Runner::start(Capacity {
        sessions: 0,
        warm: 0,
    })
    .await;
    let (reply, _client) = Client::start(&runner, Channel::Stable).await;
    assert_eq!(
        reply,
        StartReply::Refused {
            reason: AnalyzerFailure::Capacity
        }
    );
    runner.stop().await;
}

#[tokio::test]
#[ignore = "needs Docker, the sandbox image and NATS"]
async fn a_session_whose_analyzer_dies_ends_as_crashed() {
    let runner = Runner::start(Capacity {
        sessions: 1,
        warm: 0,
    })
    .await;
    let (reply, client) = Client::start(&runner, Channel::Stable).await;
    assert_eq!(reply, StartReply::Started);
    let mut ended = client
        .nats
        .subscribe(lsp_ended_subject(&client.session))
        .await
        .unwrap();
    // `exit` without `shutdown` makes rust-analyzer quit, but the runner drops `exit` from browsers. Ask
    // it to stop through the only door left: kill its container, and only this runner's.
    let killed = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "sleep 15; docker ps -q --filter label={OWNER_LABEL}={} | xargs -r docker kill >/dev/null",
            runner.owner
        ))
        .status();
    assert!(killed.unwrap().success());
    let ended = tokio::time::timeout(READY_TIMEOUT, ended.next())
        .await
        .unwrap()
        .unwrap();
    let ended: SessionEnded = serde_json::from_slice(&ended.payload).unwrap();
    assert_eq!(ended.reason, AnalyzerFailure::Crashed);
    runner.stop().await;
}
