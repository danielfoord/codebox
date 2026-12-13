//! LSP's stdio framing (`Content-Length` headers) and the few messages the runner reads or answers.

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const CONTENT_LENGTH: &str = "content-length";
const JSON_RPC_VERSION: &str = "2.0";

/// The LSP methods the runner handles itself rather than only relaying.
pub mod method {
    pub const INITIALIZE: &str = "initialize";
    pub const INITIALIZED: &str = "initialized";
    pub const SHUTDOWN: &str = "shutdown";
    pub const EXIT: &str = "exit";
    pub const DID_OPEN: &str = "textDocument/didOpen";
    pub const DID_CHANGE: &str = "textDocument/didChange";
    pub const DID_CLOSE: &str = "textDocument/didClose";
    pub const DID_SAVE: &str = "textDocument/didSave";
    pub const DID_CHANGE_CONFIGURATION: &str = "workspace/didChangeConfiguration";
    pub const CONFIGURATION: &str = "workspace/configuration";
    /// rust-analyzer's own: whether it has finished loading and indexing (`quiescent`).
    pub const SERVER_STATUS: &str = "experimental/serverStatus";
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("reading the message failed")]
    Io(#[from] std::io::Error),
    #[error("a message had no Content-Length header")]
    MissingLength,
}

/// Reads one message's body, or `None` at the end of the stream.
pub async fn read_message<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> Result<Option<Vec<u8>>, FrameError> {
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case(CONTENT_LENGTH)
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length.ok_or(FrameError::MissingLength)?];
    reader.read_exact(&mut body).await?;
    Ok(Some(body))
}

pub async fn write_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    body: &[u8],
) -> std::io::Result<()> {
    writer
        .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
        .await?;
    writer.write_all(body).await?;
    writer.flush().await
}

/// Enough of a JSON-RPC message to route it: a request has an id and a method, a notification only a
/// method, a response only an id.
#[derive(Debug, Deserialize)]
pub struct Envelope {
    pub id: Option<Value>,
    pub method: Option<String>,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub result: Value,
}

impl Envelope {
    pub fn parse(body: &[u8]) -> Option<Self> {
        serde_json::from_slice(body).ok()
    }

    pub fn is(&self, method: &str) -> bool {
        self.method.as_deref() == Some(method)
    }

    pub fn is_request(&self) -> bool {
        self.id.is_some() && self.method.is_some()
    }
}

pub fn request(id: &Value, method: &str, params: Value) -> Vec<u8> {
    encode(json!({ "jsonrpc": JSON_RPC_VERSION, "id": id, "method": method, "params": params }))
}

pub fn notification(method: &str, params: Value) -> Vec<u8> {
    encode(json!({ "jsonrpc": JSON_RPC_VERSION, "method": method, "params": params }))
}

pub fn response(id: &Value, result: Value) -> Vec<u8> {
    encode(json!({ "jsonrpc": JSON_RPC_VERSION, "id": id, "result": result }))
}

fn encode(message: Value) -> Vec<u8> {
    serde_json::to_vec(&message).expect("JSON values always serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_what_it_writes() {
        let mut wire = Vec::new();
        write_message(&mut wire, br#"{"a":1}"#).await.unwrap();
        write_message(&mut wire, br#"{"b":2}"#).await.unwrap();
        let mut reader = tokio::io::BufReader::new(wire.as_slice());
        assert_eq!(
            read_message(&mut reader).await.unwrap().unwrap(),
            br#"{"a":1}"#
        );
        assert_eq!(
            read_message(&mut reader).await.unwrap().unwrap(),
            br#"{"b":2}"#
        );
        assert!(read_message(&mut reader).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn ignores_other_headers_and_their_case() {
        let wire = b"content-type: application/vscode-jsonrpc\r\nCONTENT-LENGTH: 2\r\n\r\n{}";
        let mut reader = tokio::io::BufReader::new(&wire[..]);
        assert_eq!(read_message(&mut reader).await.unwrap().unwrap(), b"{}");
    }

    #[tokio::test]
    async fn refuses_a_message_without_a_length() {
        let mut reader = tokio::io::BufReader::new(&b"X: 1\r\n\r\n{}"[..]);
        assert!(matches!(
            read_message(&mut reader).await,
            Err(FrameError::MissingLength)
        ));
    }

    #[test]
    fn routes_by_id_and_method() {
        let request =
            Envelope::parse(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
                .unwrap();
        assert!(request.is_request() && request.is(method::INITIALIZE));
        let notification = Envelope::parse(br#"{"jsonrpc":"2.0","method":"initialized"}"#).unwrap();
        assert!(!notification.is_request());
        let response = Envelope::parse(br#"{"jsonrpc":"2.0","id":1,"result":null}"#).unwrap();
        assert!(!response.is_request() && response.method.is_none());
    }
}
