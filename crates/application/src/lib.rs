//! Codebox's application layer: the use cases, one file each, and the ports (traits) they need from the outside
//! world. Depends on the domain only; the infrastructure crates implement the ports, and the app and the runner
//! choose the implementations (docs/architecture.md, *Layers*).

pub mod projects;
pub mod runs;
mod unavailable;

pub use unavailable::Unavailable;
