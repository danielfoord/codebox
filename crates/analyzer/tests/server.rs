//! The language server end to end, natively: JSON-RPC in, JSON-RPC out.
//!
//! Most tests use a project with no standard library, so they need nothing built. Those marked
//! `#[ignore]` load the real packs: build them with `task analyzer:build`, then
//! `cargo test -- --ignored` (CODEBOX_ANALYZER_DIR defaults to app/public/analyzer).

use std::collections::BTreeSet;

use codebox_analyzer::graph::{Crate, Graph, Kind, Origin, Pack, World};
use codebox_analyzer::server::Server;
use serde_json::{Value, json};

const MAIN: &str = "file:///playground/src/main.rs";
const UTIL: &str = "file:///playground/src/util.rs";

/// A server for a project of its own crate alone: no standard library, nothing to download.
fn bare() -> Server {
    let graph = Graph {
        data_layout: None,
        crates: vec![Crate {
            root: "/playground/src/main.rs".into(),
            pack: None,
            edition: "2024".into(),
            name: Some("playground".into()),
            version: None,
            origin: Origin::Local,
            cfg: vec![("test".into(), None)],
            env: Vec::new(),
            deps: Vec::new(),
            kind: Kind::Bin,
            attrs: Vec::new(),
        }],
        packs: Vec::new(),
    };
    let crates: BTreeSet<usize> = [0].into();
    Server::new(World::build(&graph, &crates, Vec::new()))
}

/// A server over the packs `task analyzer:build` writes, for a project depending on `dependencies`.
fn real(dependencies: &[&str]) -> Server {
    let dir = std::env::var("CODEBOX_ANALYZER_DIR").unwrap_or_else(|_| {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/public/analyzer").into()
    });
    let read = |name: &str| std::fs::read_to_string(format!("{dir}/{name}")).expect("built packs");
    let manifest: Value = serde_json::from_str(&read("manifest.json")).unwrap();
    let graph: Graph = serde_json::from_str(&read(manifest["graph"].as_str().unwrap())).unwrap();
    let dependencies: Vec<String> = dependencies.iter().map(|name| (*name).to_owned()).collect();
    let crates = graph.needed(&dependencies);
    let packs = graph
        .packs_for(&crates)
        .into_iter()
        .map(|index| {
            let pack: Pack = serde_json::from_str(&read(&graph.packs[index].file)).unwrap();
            (index, pack)
        })
        .collect();
    Server::new(World::build(&graph, &crates, packs))
}

/// One file's `publishDiagnostics`: its URI, the version they describe, and each as `(code, message)`.
type Published = (String, i64, Vec<(String, String)>);

struct Client {
    server: Server,
    next_id: u64,
    versions: std::collections::HashMap<&'static str, i64>,
}

impl Client {
    fn new(server: Server) -> Self {
        let mut client = Self {
            server,
            next_id: 1,
            versions: Default::default(),
        };
        client.request("initialize", json!({ "capabilities": {} }));
        client
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let out = self.server.handle(&message.to_string());
        let response: Value = serde_json::from_str(&out[0]).unwrap();
        assert_eq!(response["id"], id, "{response}");
        response["result"].clone()
    }

    fn notify(&mut self, method: &str, params: Value) {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        assert!(self.server.handle(&message.to_string()).is_empty());
    }

    fn open(&mut self, uri: &'static str, text: &str) {
        self.versions.insert(uri, 1);
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": uri, "languageId": "rust", "version": 1, "text": text } }),
        );
    }

    fn change(&mut self, uri: &'static str, text: &str) {
        let version = self.versions[uri] + 1;
        self.versions.insert(uri, version);
        self.notify(
            "textDocument/didChange",
            json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] }),
        );
    }

    fn close(&mut self, uri: &'static str) {
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
    }

    /// Each open file's diagnostics.
    fn diagnostics(&mut self) -> Vec<Published> {
        assert!(self.server.pending());
        self.server
            .diagnostics()
            .iter()
            .map(|text| serde_json::from_str::<Value>(text).unwrap())
            .filter(|message| message["method"] == "textDocument/publishDiagnostics")
            .map(|message| {
                let params = &message["params"];
                let found = params["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|d| {
                        (
                            d["code"].as_str().unwrap().to_owned(),
                            d["message"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect();
                (
                    params["uri"].as_str().unwrap().to_owned(),
                    params["version"].as_i64().unwrap(),
                    found,
                )
            })
            .collect()
    }

    fn codes(&mut self, uri: &str) -> Vec<String> {
        self.diagnostics()
            .into_iter()
            .find(|(found, _, _)| found == uri)
            .map(|(_, _, found)| found.into_iter().map(|(code, _)| code).collect())
            .unwrap_or_default()
    }

    fn completions(&mut self, uri: &str, text: &str, after: &str) -> Vec<String> {
        let result = self.request(
            "textDocument/completion",
            json!({ "textDocument": { "uri": uri }, "position": at(text, after) }),
        );
        let mut items = result["items"].as_array().cloned().unwrap_or_default();
        items.sort_by_key(|item| item["sortText"].as_str().unwrap().to_owned());
        items
            .iter()
            .map(|item| item["label"].as_str().unwrap().to_owned())
            .collect()
    }

    fn hover(&mut self, uri: &str, text: &str, after: &str) -> String {
        let result = self.request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": uri }, "position": at(text, after) }),
        );
        result["contents"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
}

/// The LSP position just after the first `after` in `text`.
fn at(text: &str, after: &str) -> Value {
    let offset = text.find(after).expect("the marker is in the text") + after.len();
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let column = before.rsplit('\n').next().unwrap().encode_utf16().count();
    json!({ "line": line, "character": column })
}

#[test]
fn says_what_it_can_do_then_that_its_ready_after_the_first_diagnostics() {
    let mut server = bare();
    let out = server.handle(
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }).to_string(),
    );
    let response: Value = serde_json::from_str(&out[0]).unwrap();
    let capabilities = &response["result"]["capabilities"];
    assert_eq!(
        capabilities["completionProvider"]["triggerCharacters"],
        json!([":", ".", "'", "("])
    );
    assert_eq!(capabilities["definitionProvider"], true);
    let status: Value = serde_json::from_str(&out[1]).unwrap();
    assert_eq!(status["method"], "experimental/serverStatus");
    assert_eq!(status["params"]["quiescent"], false);

    let mut client = Client {
        server,
        next_id: 2,
        versions: Default::default(),
    };
    client.open(MAIN, "fn main() {}\n");
    let out = client.server.diagnostics();
    let last: Value = serde_json::from_str(out.last().unwrap()).unwrap();
    assert_eq!(last["params"]["quiescent"], true);
    assert!(!client.server.pending());
}

#[test]
fn flags_type_errors_with_the_version_they_describe() {
    let mut client = Client::new(bare());
    client.open(
        MAIN,
        "fn number() -> i32 { 1 }\nfn main() {\n    let s: bool = number();\n}\n",
    );
    let diagnostics = client.diagnostics();
    assert_eq!(diagnostics.len(), 1);
    let (uri, version, found) = &diagnostics[0];
    assert_eq!((uri.as_str(), *version), (MAIN, 1));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "E0308");
    assert!(
        found[0].1.contains("expected bool, found i32"),
        "{}",
        found[0].1
    );

    client.change(
        MAIN,
        "fn number() -> i32 { 1 }\nfn main() {\n    let s: i32 = number();\n}\n",
    );
    let diagnostics = client.diagnostics();
    assert_eq!(diagnostics[0].1, 2);
    assert!(
        diagnostics[0].2.iter().all(|(code, _)| code != "E0308"),
        "{diagnostics:?}"
    );
}

#[test]
fn completes_hovers_and_finds_definitions_in_the_project() {
    let mut client = Client::new(bare());
    let text = "fn helper(count: u8) -> u8 { count }\nfn main() {\n    let total = helper(1);\n    hel\n}\n";
    client.open(MAIN, text);

    let raw = client.request(
        "textDocument/completion",
        json!({ "textDocument": { "uri": MAIN }, "position": at(text, "    hel") }),
    );
    assert!(
        !raw.to_string().contains("null"),
        "optional fields are left out: {raw}"
    );
    // Ranked by rust-analyzer's relevance; the editor filters them by what's typed.
    assert!(
        client
            .completions(MAIN, text, "    hel")
            .iter()
            .any(|label| label.starts_with("helper"))
    );
    assert!(
        client
            .hover(MAIN, text, "let tot")
            .contains("let total: u8")
    );

    let found = client.request(
        "textDocument/definition",
        json!({ "textDocument": { "uri": MAIN }, "position": at(text, "= hel") }),
    );
    assert_eq!(found[0]["uri"], MAIN);
    assert_eq!(
        found[0]["range"]["start"],
        json!({ "line": 0, "character": 3 })
    );

    let help = client.request(
        "textDocument/signatureHelp",
        json!({ "textDocument": { "uri": MAIN }, "position": at(text, "= helper(") }),
    );
    assert_eq!(help["signatures"][0]["label"], "fn helper(count: u8) -> u8");
    assert_eq!(
        help["signatures"][0]["parameters"][0]["label"],
        json!([10, 19])
    );
}

#[test]
fn follows_modules_as_files_come_and_go() {
    let mut client = Client::new(bare());
    client.open(MAIN, "mod util;\nfn main() {\n    util::greet();\n}\n");
    client.open(UTIL, "pub fn greet() {}\n");
    assert!(client.codes(MAIN).is_empty());

    client.close(UTIL);
    assert!(
        client.codes(MAIN).contains(&"E0583".to_owned()),
        "a missing module is flagged"
    );

    client.open(UTIL, "pub fn greet() {}\n");
    assert!(client.codes(MAIN).is_empty());
}

#[test]
fn positions_count_utf16_as_the_editor_does() {
    let mut client = Client::new(bare());
    // "🦀" is two UTF-16 units and four bytes: a byte-based column would land in the wrong place.
    let text = "fn main() {\n    let crab = \"🦀\"; let n: bool = 1u8;\n}\n";
    client.open(MAIN, text);
    let diagnostics = client.server.diagnostics();
    let message: Value = serde_json::from_str(&diagnostics[0]).unwrap();
    let range = &message["params"]["diagnostics"][0]["range"];
    let expected = at(text, "let n: bool = ");
    assert_eq!(range["start"], expected, "{message}");
}

#[test]
#[ignore = "needs the packs from `task analyzer:build`"]
fn knows_the_standard_library() {
    let mut client = Client::new(real(&[]));
    let text = "use std::collections::HashMap;\nfn main() {\n    let mut counts: HashMap<String, usize> = HashMap::new();\n    counts.insert(\"a\".to_string(), 1);\n    let n: i32 = \"not a number\";\n    let v = vec![1, 2, 3];\n    v.iter().ma\n}\n";
    client.open(MAIN, text);
    let found = client.diagnostics()[0].2.clone();
    assert!(
        found.iter().any(|(code, message)| code == "E0308"
            && message.contains("expected i32, found &'static str")),
        "{found:?}"
    );
    assert!(
        client
            .completions(MAIN, text, "v.iter().ma")
            .iter()
            .any(|label| label.starts_with("map"))
    );
    assert!(
        client
            .hover(MAIN, text, "counts.ins")
            .contains("pub fn insert")
    );
}

#[test]
#[ignore = "needs the packs from `task analyzer:build`"]
fn knows_the_crates_a_project_lists_and_hides_what_proc_macros_would_have_done() {
    let mut client = Client::new(real(&["serde", "serde_json", "tokio"]));
    let text = "use serde::Serialize;\n#[derive(Serialize)]\nstruct Point { x: i32 }\n#[tokio::main]\nasync fn main() {\n    let json: String = serde_json::to_string(&Point { x: 1 }).unwrap();\n}\n";
    client.open(MAIN, text);
    let found = client.diagnostics()[0].2.clone();
    assert!(
        found.iter().all(|(code, _)| code != "E0308"
            && code != "macro-error"
            && code != "unresolved-import"),
        "{found:?}"
    );
}
