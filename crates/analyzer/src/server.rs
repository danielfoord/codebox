//! A language server over a `World`, for the browser editor: the slice of LSP it uses (open, change and
//! close files; completion, hover, signature help, go to definition; diagnostics), as JSON-RPC text in
//! and out. Positions are UTF-16, as in LSP and Monaco.
//!
//! It runs on one thread, so nothing is ever cancelled: a request sees every change sent before it.

use std::collections::BTreeMap;

use base_db::{SourceDatabase, SourceRoot, salsa::Durability};
use hir::PrefixKind;
use ide::{
    Analysis, AssistResolveStrategy, CompletionConfig, CompletionFieldsToResolve, CompletionItem,
    CompletionItemKind, DiagnosticsConfig, ExprFillDefaultMode, FileId, FilePosition, FileRange,
    GotoDefinitionConfig, HoverConfig, HoverDocFormat, LineCol, LineIndex, RaFixtureConfig,
    Severity, SubstTyLen, SymbolKind, TextRange, TextSize,
};
use ide_db::imports::insert_use::{ImportGranularity, InsertUseConfig};
use ide_db::line_index::{WideEncoding, WideLineCol};
use ide_db::text_edit::Indel;
use ide_db::{ChangeWithProcMacros, SnippetCap};
use serde_json::{Value, json};
use triomphe::Arc;
use vfs::VfsPath;

use crate::graph::{PROJECT_ROOT, World};

/// The project's files as the editor names them: `file:///playground/src/main.rs`.
const PROJECT_URI: &str = "file:///playground/";

/// rust-analyzer's completion and signature-help triggers.
const COMPLETION_TRIGGERS: [&str; 4] = [":", ".", "'", "("];
const SIGNATURE_TRIGGERS: [&str; 2] = ["(", ","];
/// The most completions one request returns, best first.
const COMPLETION_LIMIT: usize = 100;

/// JSON-RPC's error codes.
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

/// LSP's `TextDocumentSyncKind.Full`: the editor sends each file whole on every change.
const SYNC_FULL: i64 = 1;

/// LSP's completion item kinds.
mod lsp_kind {
    pub const TEXT: u8 = 1;
    pub const METHOD: u8 = 2;
    pub const FUNCTION: u8 = 3;
    pub const FIELD: u8 = 5;
    pub const VARIABLE: u8 = 6;
    pub const INTERFACE: u8 = 8;
    pub const MODULE: u8 = 9;
    pub const VALUE: u8 = 12;
    pub const ENUM: u8 = 13;
    pub const KEYWORD: u8 = 14;
    pub const SNIPPET: u8 = 15;
    pub const REFERENCE: u8 = 18;
    pub const ENUM_MEMBER: u8 = 20;
    pub const CONSTANT: u8 = 21;
    pub const STRUCT: u8 = 22;
    pub const TYPE_PARAMETER: u8 = 25;
}

/// LSP's diagnostic severities.
const ERROR: u8 = 1;
const WARNING: u8 = 2;
const HINT: u8 = 4;
/// LSP's `InsertTextFormat.Snippet`.
const SNIPPET_FORMAT: u8 = 2;

type Answer = Result<Value, (i64, String)>;

pub struct Server {
    world: World,
    /// The project's files the editor has open, by project path (`src/main.rs`).
    open: BTreeMap<String, Open>,
    /// Whether anything changed since diagnostics were last published.
    changed: bool,
    /// Whether the first diagnostics, which index the standard library and crates, are done.
    indexed: bool,
}

struct Open {
    file: FileId,
    version: i64,
}

impl Server {
    pub fn new(world: World) -> Self {
        Self {
            world,
            open: BTreeMap::new(),
            changed: false,
            indexed: false,
        }
    }

    /// Handles one JSON-RPC message, returning the messages to send back.
    pub fn handle(&mut self, message: &str) -> Vec<String> {
        let Ok(message) = serde_json::from_str::<Value>(message) else {
            return Vec::new();
        };
        let Some(method) = message["method"].as_str() else {
            return Vec::new();
        };
        let params = &message["params"];
        let Some(id) = message.get("id").cloned() else {
            self.notification(method, params);
            return Vec::new();
        };
        let mut out = vec![match self.request(method, params) {
            Ok(mut result) => {
                omit_nulls(&mut result);
                json!({ "jsonrpc": "2.0", "id": id, "result": result })
            }
            Err((code, error)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": error } })
            }
        }];
        if method == "initialize" {
            out.push(server_status(false));
        }
        out.into_iter().map(|message| message.to_string()).collect()
    }

    /// Whether files changed since diagnostics were last published.
    pub fn pending(&self) -> bool {
        self.changed
    }

    /// Diagnostics for every open file, as `publishDiagnostics`; after the first, `serverStatus` says
    /// rust-analyzer is ready.
    pub fn diagnostics(&mut self) -> Vec<String> {
        self.changed = false;
        let analysis = self.analysis();
        let config = diagnostics_config();
        let mut out = Vec::new();
        for (path, open) in &self.open {
            let Ok(index) = analysis.file_line_index(open.file) else {
                continue;
            };
            let Ok(found) =
                analysis.full_diagnostics(&config, AssistResolveStrategy::None, open.file)
            else {
                continue;
            };
            let diagnostics: Vec<Value> = found
                .into_iter()
                .filter(|diagnostic| diagnostic.range.file_id == open.file && shown(diagnostic))
                .map(|diagnostic| {
                    json!({
                        "range": range(&index, diagnostic.range.range),
                        "severity": match diagnostic.severity {
                            Severity::Error => ERROR,
                            Severity::Warning => WARNING,
                            Severity::WeakWarning | Severity::Allow => HINT,
                        },
                        "code": diagnostic.code.as_str(),
                        "source": "rust-analyzer",
                        "message": diagnostic.message,
                    })
                })
                .collect();
            out.push(json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": format!("{PROJECT_URI}{path}"),
                    "version": open.version,
                    "diagnostics": diagnostics,
                },
            }));
        }
        if !self.indexed {
            self.indexed = true;
            out.push(server_status(true));
        }
        out.into_iter().map(|message| message.to_string()).collect()
    }

    fn analysis(&self) -> Analysis {
        self.world.host.analysis()
    }

    fn request(&mut self, method: &str, params: &Value) -> Answer {
        match method {
            "initialize" => Ok(json!({
                "capabilities": {
                    "textDocumentSync": SYNC_FULL,
                    "completionProvider": { "triggerCharacters": COMPLETION_TRIGGERS, "resolveProvider": true },
                    "signatureHelpProvider": {
                        "triggerCharacters": SIGNATURE_TRIGGERS,
                        "retriggerCharacters": [","],
                    },
                    "hoverProvider": true,
                    "definitionProvider": true,
                },
                "serverInfo": { "name": "rust-analyzer (wasm)" },
            })),
            "shutdown" => Ok(Value::Null),
            "textDocument/completion" => self.completion(params),
            // Items are complete when sent.
            "completionItem/resolve" => Ok(params.clone()),
            "textDocument/hover" => self.hover(params),
            "textDocument/signatureHelp" => self.signature_help(params),
            "textDocument/definition" => self.definition(params),
            _ => Err((METHOD_NOT_FOUND, format!("unsupported method {method}"))),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) {
        let document = &params["textDocument"];
        let Some(path) = document["uri"].as_str().and_then(project_path) else {
            return;
        };
        let version = document["version"].as_i64().unwrap_or(0);
        match method {
            "textDocument/didOpen" => {
                let text = document["text"].as_str().unwrap_or_default();
                self.set_text(path, version, text);
            }
            "textDocument/didChange" => {
                // Full sync: the last change is the whole file.
                let changes = params["contentChanges"].as_array();
                if let Some(text) = changes
                    .and_then(|changes| changes.last())
                    .and_then(|change| change["text"].as_str())
                {
                    self.set_text(path, version, text);
                }
            }
            // The editor closes a file when it leaves the project: deleted, or renamed (then opened anew).
            "textDocument/didClose" => self.remove(path),
            _ => {}
        }
    }

    fn set_text(&mut self, path: &str, version: i64, text: &str) {
        let file = match self.open.get(path) {
            Some(open) => open.file,
            None => self.add_file(path),
        };
        let mut change = ChangeWithProcMacros::default();
        change.change_file(file, Some(text.to_owned()));
        change.apply(self.world.host.raw_database_mut());
        self.open.insert(path.to_owned(), Open { file, version });
        self.changed = true;
    }

    /// The file for `path` in the project's source root, which gains it if it's new.
    fn add_file(&mut self, path: &str) -> FileId {
        let virtual_path = VfsPath::new_virtual_path(format!("{PROJECT_ROOT}/{path}"));
        if let Some(&file) = self.world.local_files.file_for_path(&virtual_path) {
            return file;
        }
        let file = FileId::from_raw(self.world.paths.len() as u32);
        self.world.paths.push(format!("{PROJECT_ROOT}/{path}"));
        self.world.local_files.insert(file, virtual_path);
        self.set_local_root(Some(file));
        file
    }

    fn remove(&mut self, path: &str) {
        let Some(open) = self.open.remove(path) else {
            return;
        };
        let mut change = ChangeWithProcMacros::default();
        // `src/main.rs` is the crate's root and always exists; any other file is gone.
        if open.file == self.world.main {
            change.change_file(open.file, Some(String::new()));
        } else {
            let mut files = vfs::file_set::FileSet::default();
            for file in self
                .world
                .local_files
                .iter()
                .filter(|&file| file != open.file)
            {
                let path = self.world.local_files.path_for_file(&file).cloned();
                if let Some(path) = path {
                    files.insert(file, path);
                }
            }
            self.world.local_files = files;
            self.set_local_root(None);
            change.change_file(open.file, None);
        }
        change.apply(self.world.host.raw_database_mut());
        self.changed = true;
    }

    /// Replaces the project's source root with `local_files`, after placing `new` in it.
    fn set_local_root(&mut self, new: Option<FileId>) {
        let root = self.world.local_root;
        let files = self.world.local_files.clone();
        let db = self.world.host.raw_database_mut();
        if let Some(file) = new {
            db.set_file_source_root_with_durability(file, root, Durability::LOW);
        }
        db.set_source_root_with_durability(
            root,
            Arc::new(SourceRoot::new_local(files)),
            Durability::LOW,
        );
    }

    /// The open file, its line index and the offset a `TextDocumentPositionParams` points at.
    fn at(&self, params: &Value) -> Result<(FilePosition, Arc<LineIndex>), (i64, String)> {
        let invalid = |what: &str| (INVALID_PARAMS, what.to_owned());
        let path = params["textDocument"]["uri"]
            .as_str()
            .and_then(project_path)
            .ok_or_else(|| invalid("not a project file"))?;
        let file = self
            .open
            .get(path)
            .ok_or_else(|| invalid("not an open file"))?
            .file;
        let index = self.analysis().file_line_index(file).map_err(cancelled)?;
        let line = params["position"]["line"].as_u64().unwrap_or(0) as u32;
        let col = params["position"]["character"].as_u64().unwrap_or(0) as u32;
        let line_col = index
            .to_utf8(WideEncoding::Utf16, WideLineCol { line, col })
            .unwrap_or(LineCol { line, col });
        let offset = index.offset(line_col).unwrap_or_else(|| index.len());
        Ok((
            FilePosition {
                file_id: file,
                offset,
            },
            index,
        ))
    }

    fn completion(&self, params: &Value) -> Answer {
        let (position, index) = self.at(params)?;
        let trigger = params["context"]["triggerCharacter"]
            .as_str()
            .and_then(|text| text.chars().next());
        let analysis = self.analysis();
        let config = completion_config();
        let Some(mut items) = analysis
            .completions(&config, position, trigger)
            .map_err(cancelled)?
        else {
            return Ok(Value::Null);
        };
        // Best first; the editor sorts by `sortText`, so it carries the rank.
        items.sort_by_key(|item| std::cmp::Reverse(item.relevance.score()));
        items.truncate(COMPLETION_LIMIT);
        let items: Vec<Value> = items
            .into_iter()
            .enumerate()
            .map(|(rank, item)| completion_item(&analysis, &config, position, &index, rank, item))
            .collect();
        // As rust-analyzer does: typing on asks again, which keeps imports on the fly current.
        Ok(json!({ "isIncomplete": true, "items": items }))
    }

    fn hover(&self, params: &Value) -> Answer {
        let (position, index) = self.at(params)?;
        let config = HoverConfig {
            links_in_hover: false,
            memory_layout: None,
            documentation: true,
            keywords: true,
            format: HoverDocFormat::Markdown,
            max_trait_assoc_items_count: None,
            max_fields_count: Some(5),
            max_enum_variants_count: Some(5),
            max_subst_ty_len: SubstTyLen::Unlimited,
            show_drop_glue: false,
            ra_fixture: RaFixtureConfig::default(),
        };
        let range_at = FileRange {
            file_id: position.file_id,
            range: TextRange::empty(position.offset),
        };
        let Some(hover) = self
            .analysis()
            .hover(&config, range_at)
            .map_err(cancelled)?
        else {
            return Ok(Value::Null);
        };
        Ok(json!({
            "contents": { "kind": "markdown", "value": hover.info.markup.to_string() },
            "range": range(&index, hover.range),
        }))
    }

    fn signature_help(&self, params: &Value) -> Answer {
        let (position, _) = self.at(params)?;
        let Some(help) = self
            .analysis()
            .signature_help(position)
            .map_err(cancelled)?
        else {
            return Ok(Value::Null);
        };
        let utf16 = |byte: TextSize| help.signature[..usize::from(byte)].encode_utf16().count();
        let parameters: Vec<Value> = help
            .parameter_ranges()
            .iter()
            .map(|range| json!({ "label": [utf16(range.start()), utf16(range.end())] }))
            .collect();
        Ok(json!({
            "signatures": [{
                "label": help.signature,
                "documentation": help.doc.as_ref().map(|doc| markdown(doc.as_str())),
                "parameters": parameters,
                "activeParameter": help.active_parameter,
            }],
            "activeSignature": 0,
            "activeParameter": help.active_parameter,
        }))
    }

    fn definition(&self, params: &Value) -> Answer {
        let (position, _) = self.at(params)?;
        let analysis = self.analysis();
        let config = GotoDefinitionConfig {
            ra_fixture: RaFixtureConfig::default(),
        };
        let Some(found) = analysis
            .goto_definition(position, &config)
            .map_err(cancelled)?
        else {
            return Ok(Value::Null);
        };
        let locations: Vec<Value> = found
            .info
            .into_iter()
            .filter_map(|target| {
                let index = analysis.file_line_index(target.file_id).ok()?;
                let path = self.world.paths.get(target.file_id.index() as usize)?;
                Some(json!({
                    "uri": format!("file://{path}"),
                    "range": range(&index, target.focus_or_full_range()),
                }))
            })
            .collect();
        Ok(Value::Array(locations))
    }
}

fn completion_item(
    analysis: &Analysis,
    config: &CompletionConfig<'_>,
    position: FilePosition,
    index: &LineIndex,
    rank: usize,
    item: CompletionItem,
) -> Value {
    // The edit that covers what's being completed replaces it; any others (an import, say) come along.
    let mut text_edit = None;
    let mut additional: Vec<Value> = Vec::new();
    for indel in item.text_edit.iter() {
        if text_edit.is_none() && indel.delete.contains_range(item.source_range) {
            text_edit = Some(edit(index, indel));
        } else {
            additional.push(edit(index, indel));
        }
    }
    if !item.import_to_add.is_empty()
        && let Ok(edits) =
            analysis.resolve_completion_edits(config, position, item.import_to_add.iter().cloned())
    {
        for edits in edits {
            additional.extend(edits.iter().map(|indel| edit(index, indel)));
        }
    }
    let detail = item
        .detail
        .clone()
        .or_else(|| item.label.detail_right.clone());
    json!({
        "label": item.label.primary.as_str(),
        "kind": kind(item.kind),
        "detail": detail,
        "documentation": item.documentation.as_ref().map(|doc| markdown(doc.as_str())),
        "sortText": format!("{rank:05}"),
        "filterText": item.lookup(),
        "textEdit": text_edit,
        "additionalTextEdits": additional,
        "insertTextFormat": if item.is_snippet { Some(SNIPPET_FORMAT) } else { None },
    })
}

fn kind(kind: CompletionItemKind) -> u8 {
    use lsp_kind::*;
    match kind {
        CompletionItemKind::SymbolKind(symbol) => match symbol {
            SymbolKind::Function
            | SymbolKind::Macro
            | SymbolKind::ProcMacro
            | SymbolKind::Attribute
            | SymbolKind::BuiltinAttr
            | SymbolKind::Derive
            | SymbolKind::DeriveHelper => FUNCTION,
            SymbolKind::Method => METHOD,
            SymbolKind::Field => FIELD,
            SymbolKind::Local | SymbolKind::Label => VARIABLE,
            SymbolKind::Trait => INTERFACE,
            SymbolKind::Module | SymbolKind::CrateRoot | SymbolKind::ToolModule => MODULE,
            SymbolKind::Static | SymbolKind::SelfParam | SymbolKind::ValueParam => VALUE,
            SymbolKind::Enum => ENUM,
            SymbolKind::Variant => ENUM_MEMBER,
            SymbolKind::Const => CONSTANT,
            SymbolKind::Struct | SymbolKind::Union | SymbolKind::TypeAlias => STRUCT,
            SymbolKind::TypeParam
            | SymbolKind::ConstParam
            | SymbolKind::LifetimeParam
            | SymbolKind::SelfType => TYPE_PARAMETER,
            SymbolKind::Impl | SymbolKind::InlineAsmRegOrRegClass => TEXT,
        },
        CompletionItemKind::Binding => VARIABLE,
        CompletionItemKind::BuiltinType => STRUCT,
        CompletionItemKind::Keyword => KEYWORD,
        CompletionItemKind::Snippet
        | CompletionItemKind::InferredType
        | CompletionItemKind::Expression => SNIPPET,
        CompletionItemKind::UnresolvedReference => REFERENCE,
    }
}

/// Whether the editor shows a diagnostic. Proc macros can't run in the browser, so what their
/// absence causes is left out; each would otherwise mark every `#[derive(...)]` of serde or thiserror.
fn shown(diagnostic: &ide::Diagnostic) -> bool {
    diagnostic.severity != Severity::Allow
        && diagnostic.code.as_str() != "unresolved-proc-macro"
        && !diagnostic
            .message
            .contains("proc-macro expansion is disabled")
}

fn diagnostics_config() -> DiagnosticsConfig {
    DiagnosticsConfig {
        enabled: true,
        proc_macros_enabled: false,
        proc_attr_macros_enabled: false,
        // As rust-analyzer's own default: experimental diagnostics have false positives.
        disable_experimental: true,
        disabled: ["unlinked-file".to_owned()].into_iter().collect(),
        expr_fill_default: ExprFillDefaultMode::Todo,
        style_lints: false,
        snippet_cap: SnippetCap::new(true),
        insert_use: INSERT_USE,
        prefer_no_std: false,
        prefer_prelude: true,
        prefer_absolute: false,
        term_search_fuel: 400,
        show_rename_conflicts: false,
    }
}

const INSERT_USE: InsertUseConfig = InsertUseConfig {
    granularity: ImportGranularity::Crate,
    enforce_granularity: true,
    prefix_kind: PrefixKind::Plain,
    group: true,
    skip_glob_imports: true,
};

fn completion_config() -> CompletionConfig<'static> {
    CompletionConfig {
        enable_postfix_completions: true,
        enable_imports_on_the_fly: true,
        enable_self_on_the_fly: true,
        enable_auto_iter: true,
        enable_auto_await: true,
        enable_auto_dyn: true,
        enable_private_editable: false,
        enable_term_search: false,
        enable_turbofish: true,
        term_search_fuel: 400,
        full_function_signatures: false,
        callable: Some(ide::CallableSnippets::FillArguments),
        add_colons_to_module: true,
        add_semicolon_to_unit: true,
        snippet_cap: SnippetCap::new(true),
        insert_use: INSERT_USE,
        prefer_no_std: false,
        prefer_prelude: true,
        prefer_absolute: false,
        snippets: Vec::new(),
        limit: Some(COMPLETION_LIMIT),
        fields_to_resolve: CompletionFieldsToResolve::from_client_capabilities(&Default::default()),
        exclude_flyimport: Vec::new(),
        exclude_traits: &[],
        ra_fixture: RaFixtureConfig::default(),
    }
}

/// rust-analyzer's `experimental/serverStatus`: quiescent once it has indexed what the project uses.
fn server_status(quiescent: bool) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "experimental/serverStatus",
        "params": { "health": "ok", "quiescent": quiescent },
    })
}

/// A project path (`src/main.rs`) for a URI the editor uses, or `None` for anything else.
fn project_path(uri: &str) -> Option<&str> {
    uri.strip_prefix(PROJECT_URI)
}

/// LSP's optional fields are left out, not null: clients (ours among them) read null as a value.
fn omit_nulls(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|_, field| !field.is_null());
            fields.values_mut().for_each(omit_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(omit_nulls),
        _ => {}
    }
}

fn markdown(text: &str) -> Value {
    json!({ "kind": "markdown", "value": text })
}

fn edit(index: &LineIndex, indel: &Indel) -> Value {
    json!({ "range": range(index, indel.delete), "newText": indel.insert })
}

fn position(index: &LineIndex, offset: TextSize) -> Value {
    let line_col = index.line_col(offset);
    let wide = index
        .to_wide(WideEncoding::Utf16, line_col)
        .unwrap_or(WideLineCol {
            line: line_col.line,
            col: line_col.col,
        });
    json!({ "line": wide.line, "character": wide.col })
}

fn range(index: &LineIndex, range: TextRange) -> Value {
    json!({ "start": position(index, range.start()), "end": position(index, range.end()) })
}

fn cancelled(_: base_db::salsa::Cancelled) -> (i64, String) {
    (INTERNAL_ERROR, "cancelled".to_owned())
}
