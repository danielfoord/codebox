//! One rust-analyzer: launched in a sandbox container and initialized by the runner, then relayed to
//! one browser until either side ends.

use std::collections::BTreeMap;
use std::time::Duration;

use codebox_protocol::nats::{ANALYZER_IDLE_LIMIT, ANALYZER_LIFETIME};
use codebox_protocol::{AnalyzerFailure, Channel, File, InvalidProject, Project};
use futures::{Stream, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::lsp::{self, Envelope, method};
use crate::job::EXTRACT_LIMIT;
use crate::sandbox::{Container, Sandbox, StartError, Step, source_tar};

/// The sandbox image's workspace as an LSP URI. The browser names its files under it:
/// `file:///playground/src/main.rs`.
pub const WORKSPACE_URI: &str = "file:///playground";
/// How long rust-analyzer gets to answer `initialize`.
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long an analyzer gets to load and index the workspace before it's given up on.
pub const INDEX_TIMEOUT: Duration = Duration::from_secs(180);
/// Messages from rust-analyzer waiting to be relayed.
pub const BACKLOG: usize = 256;
/// The id of the runner's own `initialize` request: a string, so it can't clash with the browser's numbers.
const INITIALIZE_ID: &str = "codebox:initialize";
const QUIESCENT: &str = "quiescent";

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("the analyzer container didn't start")]
    Start(#[from] StartError),
    #[error("rust-analyzer couldn't be run in the container")]
    Exec(#[from] std::io::Error),
    #[error("rust-analyzer exited before it was ready")]
    Exited,
    #[error("rust-analyzer wasn't ready within {0:?}")]
    TimedOut(Duration),
}

/// Why the sources couldn't be written to the container for `cargo check`.
#[derive(Debug, thiserror::Error)]
enum WriteError {
    #[error("the open documents aren't a valid project")]
    Invalid(#[from] InvalidProject),
    #[error("writing the sources failed")]
    Io(#[from] std::io::Error),
    #[error("writing the sources took longer than {EXTRACT_LIMIT:?}")]
    TimedOut,
    #[error("the extract step exited with {0}")]
    Exited(std::process::ExitStatus),
}

/// rust-analyzer's settings. The runner owns them, in `initialize` and in answer to
/// `workspace/configuration`: a browser could otherwise point `check.overrideCommand` at any program.
/// Clippy is the check command because the image has already run it, so the first check is warm.
fn settings() -> Value {
    json!({
        "checkOnSave": true,
        "check": { "command": "clippy" },
        "cargo": { "buildScripts": { "enable": true } },
        "procMacro": { "enable": true },
        "files": { "watcher": "client" },
    })
}

/// What the browser's client handles (resources/js/lib/analyzer.ts), declared by the runner on its
/// behalf because the runner sends `initialize`.
fn client_capabilities() -> Value {
    json!({
        "general": { "positionEncodings": ["utf-16"] },
        "textDocument": {
            "synchronization": { "didSave": true },
            "completion": {
                "completionItem": {
                    "snippetSupport": true,
                    "documentationFormat": ["markdown", "plaintext"],
                    // Docs arrive on resolve; the detail comes with each item, for the row itself.
                    "resolveSupport": { "properties": ["documentation"] },
                },
                "contextSupport": true,
            },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "signatureHelp": {
                "signatureInformation": {
                    "documentationFormat": ["markdown", "plaintext"],
                    "parameterInformation": { "labelOffsetSupport": true },
                },
            },
            "definition": { "linkSupport": false },
            "publishDiagnostics": {},
        },
        "workspace": { "configuration": true },
        "experimental": { "serverStatusNotification": true },
    })
}

pub struct Analyzer {
    container: Container,
    _process: Child,
    stdin: ChildStdin,
    messages: mpsc::Receiver<Vec<u8>>,
    initialize_result: Value,
    /// rust-analyzer's last `experimental/serverStatus`, replayed to a browser that connects later.
    status: Option<Value>,
    pub launched: Instant,
    pub channel: Channel,
}

impl Analyzer {
    /// Starts rust-analyzer in a new container and initializes it. It then loads the workspace in the
    /// background; [`Analyzer::index`] waits for that.
    pub async fn launch(sandbox: &Sandbox, channel: Channel) -> Result<Self, LaunchError> {
        // Twice the session lifetime: a warm analyzer may wait in the pool before its session starts.
        let container = sandbox
            .start_analyzer(channel, ANALYZER_LIFETIME * 2)
            .await?;
        let mut process = container.exec(Step::Analyzer, true)?;
        let stdin = process.stdin.take().expect("piped");
        let stdout = process.stdout.take().expect("piped");
        let mut stderr = process.stderr.take().expect("piped");
        // rust-analyzer logs to stderr; drain it so it never blocks on a full pipe.
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
        });
        let (sender, messages) = mpsc::channel(BACKLOG);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            while let Ok(Some(message)) = lsp::read_message(&mut reader).await {
                if sender.send(message).await.is_err() {
                    break;
                }
            }
        });
        let mut analyzer = Self {
            container,
            _process: process,
            stdin,
            messages,
            initialize_result: Value::Null,
            status: None,
            launched: Instant::now(),
            channel,
        };
        analyzer.initialize().await?;
        Ok(analyzer)
    }

    async fn initialize(&mut self) -> Result<(), LaunchError> {
        let id = json!(INITIALIZE_ID);
        let params = json!({
            "processId": null,
            "rootUri": WORKSPACE_URI,
            "capabilities": client_capabilities(),
            "initializationOptions": settings(),
        });
        self.send(&lsp::request(&id, method::INITIALIZE, params))
            .await?;
        let answered = async {
            loop {
                let message = self.messages.recv().await.ok_or(LaunchError::Exited)?;
                let Some(envelope) = Envelope::parse(&message) else {
                    continue;
                };
                if envelope.method.is_none() && envelope.id.as_ref() == Some(&id) {
                    return Ok::<_, LaunchError>(envelope.result);
                }
                self.intercept(&envelope).await?;
            }
        };
        self.initialize_result = tokio::time::timeout(INITIALIZE_TIMEOUT, answered)
            .await
            .map_err(|_| LaunchError::TimedOut(INITIALIZE_TIMEOUT))??;
        self.send(&lsp::notification(method::INITIALIZED, json!({})))
            .await?;
        Ok(())
    }

    /// Waits until rust-analyzer has loaded and indexed the workspace: a warm analyzer answers its first
    /// completion in a fraction of a second instead of after the index.
    pub async fn index(&mut self) -> Result<(), LaunchError> {
        let indexed = async {
            while !self.is_quiescent() {
                let message = self.messages.recv().await.ok_or(LaunchError::Exited)?;
                if let Some(envelope) = Envelope::parse(&message) {
                    self.intercept(&envelope).await?;
                }
            }
            Ok(())
        };
        tokio::time::timeout(INDEX_TIMEOUT, indexed)
            .await
            .map_err(|_| LaunchError::TimedOut(INDEX_TIMEOUT))?
    }

    fn is_quiescent(&self) -> bool {
        self.status
            .as_ref()
            .and_then(|status| status.get(QUIESCENT))
            .and_then(Value::as_bool)
            == Some(true)
    }

    /// Relays between one browser (`incoming`, `outgoing`) and rust-analyzer until one side ends, and
    /// says why: `None` when the browser went away.
    pub async fn serve(
        mut self,
        mut incoming: impl Stream<Item = Vec<u8>> + Unpin,
        outgoing: mpsc::Sender<Vec<u8>>,
    ) -> Option<AnalyzerFailure> {
        let mut documents = Documents::default();
        let lifetime = tokio::time::sleep(ANALYZER_LIFETIME);
        let mut lifetime = std::pin::pin!(lifetime);
        let mut last_heard = Instant::now();
        loop {
            let idle = tokio::time::sleep_until(last_heard + ANALYZER_IDLE_LIMIT);
            tokio::select! {
                message = incoming.next() => {
                    let message = message?;
                    last_heard = Instant::now();
                    if self.handle_browser_message(message, &mut documents, &outgoing).await.is_err() {
                        return Some(AnalyzerFailure::Crashed);
                    }
                }
                message = self.messages.recv() => {
                    let Some(message) = message else {
                        return Some(AnalyzerFailure::Crashed);
                    };
                    let Some(envelope) = Envelope::parse(&message) else {
                        continue;
                    };
                    match self.intercept(&envelope).await {
                        Ok(true) => {
                            if outgoing.send(message).await.is_err() {
                                return None;
                            }
                        }
                        Ok(false) => {}
                        Err(_) => return Some(AnalyzerFailure::Crashed),
                    }
                }
                () = idle => return Some(AnalyzerFailure::Idle),
                () = &mut lifetime => return Some(AnalyzerFailure::Lifetime),
            }
        }
    }

    /// Handles a message from the browser. The handshake and settings are the runner's, so those
    /// messages stop here; the rest go to rust-analyzer.
    async fn handle_browser_message(
        &mut self,
        message: Vec<u8>,
        documents: &mut Documents,
        outgoing: &mpsc::Sender<Vec<u8>>,
    ) -> std::io::Result<()> {
        // Not JSON-RPC: dropped rather than confusing rust-analyzer.
        let Some(envelope) = Envelope::parse(&message) else {
            return Ok(());
        };
        match envelope.method.as_deref() {
            Some(method::INITIALIZE) => {
                if let Some(id) = &envelope.id {
                    let _ = outgoing
                        .send(lsp::response(id, self.initialize_result.clone()))
                        .await;
                }
                if let Some(status) = &self.status {
                    let replay = lsp::notification(method::SERVER_STATUS, status.clone());
                    let _ = outgoing.send(replay).await;
                }
                return Ok(());
            }
            Some(method::SHUTDOWN) => {
                if let Some(id) = &envelope.id {
                    let _ = outgoing.send(lsp::response(id, Value::Null)).await;
                }
                return Ok(());
            }
            Some(method::INITIALIZED | method::DID_CHANGE_CONFIGURATION | method::EXIT) => {
                return Ok(());
            }
            Some(method::DID_OPEN | method::DID_CHANGE | method::DID_CLOSE) => {
                documents.apply(&envelope);
            }
            Some(method::DID_SAVE) => {
                // `cargo check` reads the files on disk, not rust-analyzer's copies: write them first.
                if let Err(error) = write_sources(&self.container, documents).await {
                    tracing::debug!(%error, "not checking: the sources weren't written");
                }
            }
            _ => {}
        }
        self.send(&message).await
    }

    /// Answers rust-analyzer's requests to the client itself, and notes its status. Returns whether
    /// the browser should see the message.
    async fn intercept(&mut self, envelope: &Envelope) -> std::io::Result<bool> {
        if envelope.is(method::SERVER_STATUS) {
            self.status = Some(envelope.params.clone());
            return Ok(true);
        }
        let Some(id) = envelope.id.as_ref().filter(|_| envelope.is_request()) else {
            return Ok(true);
        };
        let result = if envelope.is(method::CONFIGURATION) {
            let items = envelope.params["items"].as_array().map_or(0, Vec::len);
            Value::Array(vec![settings(); items])
        } else {
            // Progress tokens, capability registrations: nothing the browser needs to act on.
            Value::Null
        };
        self.send(&lsp::response(id, result)).await?;
        Ok(false)
    }

    async fn send(&mut self, message: &[u8]) -> std::io::Result<()> {
        lsp::write_message(&mut self.stdin, message).await
    }
}

/// The browser's open documents by project path (`src/main.rs`), kept so they can be written to disk
/// for `cargo check`. The browser always sends whole documents.
#[derive(Debug, Default)]
struct Documents(BTreeMap<String, String>);

impl Documents {
    fn apply(&mut self, envelope: &Envelope) {
        let document = &envelope.params["textDocument"];
        let Some(path) = document["uri"].as_str().and_then(project_path) else {
            return;
        };
        if envelope.is(method::DID_OPEN) {
            if let Some(text) = document["text"].as_str() {
                self.0.insert(path, text.to_owned());
            }
        } else if envelope.is(method::DID_CHANGE) {
            // A change without a range is the whole document; the last one wins.
            let whole = envelope.params["contentChanges"]
                .as_array()
                .and_then(|changes| changes.last())
                .filter(|change| change.get("range").is_none())
                .and_then(|change| change["text"].as_str());
            if let Some(text) = whole {
                self.0.insert(path, text.to_owned());
            }
        } else if envelope.is(method::DID_CLOSE) {
            self.0.remove(&path);
        }
    }

    fn project(&self) -> Result<Project, InvalidProject> {
        Project::validate(
            self.0
                .iter()
                .map(|(path, content)| File {
                    path: path.clone(),
                    content: content.clone(),
                })
                .collect(),
        )
    }
}

/// `file:///playground/src/main.rs` → `src/main.rs`.
fn project_path(uri: &str) -> Option<String> {
    uri.strip_prefix(WORKSPACE_URI)?
        .strip_prefix('/')
        .map(str::to_owned)
}

/// Replaces the container's `src/` with the open documents, as a run's extract step does. Validated
/// like a run's project, so the limits are the same.
async fn write_sources(container: &Container, documents: &Documents) -> Result<(), WriteError> {
    let project = documents.project()?;
    let mut child = container.exec(Step::Extract, true)?;
    let mut stdin = child.stdin.take().expect("piped");
    stdin.write_all(&source_tar(&project)).await?;
    drop(stdin);
    let status = tokio::time::timeout(EXTRACT_LIMIT, child.wait())
        .await
        .map_err(|_| WriteError::TimedOut)??;
    if status.success() {
        Ok(())
    } else {
        Err(WriteError::Exited(status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(message: Value) -> Envelope {
        Envelope::parse(&serde_json::to_vec(&message).unwrap()).unwrap()
    }

    fn uri(path: &str) -> String {
        format!("{WORKSPACE_URI}/{path}")
    }

    #[test]
    fn mirrors_whole_documents_by_project_path() {
        let mut documents = Documents::default();
        documents.apply(&envelope(json!({ "method": method::DID_OPEN, "params": {
            "textDocument": { "uri": uri("src/main.rs"), "text": "fn main() {}" } } })));
        documents.apply(&envelope(json!({ "method": method::DID_OPEN, "params": {
            "textDocument": { "uri": uri("src/util.rs"), "text": "" } } })));
        documents.apply(&envelope(json!({ "method": method::DID_CHANGE, "params": {
            "textDocument": { "uri": uri("src/main.rs") },
            "contentChanges": [{ "text": "fn main() { 1 }" }] } })));
        documents.apply(&envelope(json!({ "method": method::DID_CLOSE, "params": {
            "textDocument": { "uri": uri("src/util.rs") } } })));

        let project = documents.project().unwrap();
        let sources: Vec<_> = project
            .sources()
            .iter()
            .map(|file| (&*file.path, &*file.content))
            .collect();
        assert_eq!(sources, [("src/main.rs", "fn main() { 1 }")]);
    }

    #[test]
    fn ignores_ranged_changes_and_foreign_uris() {
        let mut documents = Documents::default();
        documents.apply(&envelope(json!({ "method": method::DID_OPEN, "params": {
            "textDocument": { "uri": uri("src/main.rs"), "text": "a" } } })));
        documents.apply(&envelope(json!({ "method": method::DID_CHANGE, "params": {
            "textDocument": { "uri": uri("src/main.rs") },
            "contentChanges": [{ "range": {}, "text": "b" }] } })));
        documents.apply(&envelope(json!({ "method": method::DID_OPEN, "params": {
            "textDocument": { "uri": "file:///etc/passwd", "text": "x" } } })));
        assert_eq!(documents.0.len(), 1);
        assert_eq!(documents.0["src/main.rs"], "a");
    }
}
