//! rust-analyzer for the browser editor. `extract` (native) turns the sandbox's Cargo project into a crate
//! graph and source packs; in the browser, a Web Worker loads the ones a project needs (`graph::World`) and
//! answers the editor's LSP requests (`server::Server`) through the bindings in `wasm`.

pub mod graph;
pub mod server;
#[cfg(target_arch = "wasm32")]
mod wasm;
