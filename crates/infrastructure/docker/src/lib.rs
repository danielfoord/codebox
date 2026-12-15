//! Runs over Docker: sandbox containers for runs, under gVisor ([`DockerSandbox`]), and the check that the runtime
//! isolates them ([`setup`]). See docs/architecture.md, *Sandbox*.

mod runs;
pub mod setup;

pub use runs::{CleanupError, DockerContainer, DockerProcess, DockerSandbox, OWNER_LABEL};
