//! What the Web Worker calls (app/resources/js/lib/analyzer.worker.ts).

use std::collections::BTreeSet;

use wasm_bindgen::prelude::*;

use crate::graph::{Graph, Pack, World};
use crate::server::Server;

#[wasm_bindgen]
pub struct Analyzer {
    graph: Graph,
    crates: BTreeSet<usize>,
    packs: Vec<usize>,
    loaded: Vec<(usize, Pack)>,
    server: Option<Server>,
}

#[wasm_bindgen]
impl Analyzer {
    /// `dependencies`: the crates the project's Cargo.toml lists.
    #[wasm_bindgen(constructor)]
    pub fn new(graph: &str, dependencies: Vec<String>) -> Result<Analyzer, JsError> {
        console_error_panic_hook::set_once();
        let graph: Graph = serde_json::from_str(graph)?;
        let crates = graph.needed(&dependencies);
        let packs = graph.packs_for(&crates).into_iter().collect();
        Ok(Analyzer {
            graph,
            crates,
            packs,
            loaded: Vec::new(),
            server: None,
        })
    }

    /// The pack files to fetch.
    pub fn packs(&self) -> Vec<String> {
        self.packs
            .iter()
            .map(|&pack| self.graph.packs[pack].file.clone())
            .collect()
    }

    /// Adds the pack at `position` in `packs()`.
    pub fn add_pack(&mut self, position: usize, text: &str) -> Result<(), JsError> {
        let pack: Pack = serde_json::from_str(text)?;
        self.loaded.push((self.packs[position], pack));
        Ok(())
    }

    /// Builds rust-analyzer's database, once every pack is in.
    pub fn start(&mut self) {
        let packs = std::mem::take(&mut self.loaded);
        let world = World::build(&self.graph, &self.crates, packs);
        self.server = Some(Server::new(world));
    }

    /// Handles a JSON-RPC message, returning the ones to send back.
    pub fn handle(&mut self, message: &str) -> Vec<String> {
        self.server
            .as_mut()
            .map(|server| server.handle(message))
            .unwrap_or_default()
    }

    /// Whether files changed since diagnostics were last published.
    pub fn pending(&self) -> bool {
        self.server.as_ref().is_some_and(Server::pending)
    }

    pub fn diagnostics(&mut self) -> Vec<String> {
        self.server
            .as_mut()
            .map(Server::diagnostics)
            .unwrap_or_default()
    }
}
