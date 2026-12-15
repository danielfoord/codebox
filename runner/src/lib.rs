//! A Codebox runner: pulls runs from the NATS queue and executes them in sandbox containers, streaming their events
//! back. See docs/architecture.md, *Run pipeline*.

pub mod worker;
