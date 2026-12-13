//! The contract between the Codebox web app and the runner: what a valid project is, the job
//! web publishes, the events the runner publishes back, and where they travel in NATS.

mod id;
pub mod messages;
pub mod nats;
pub mod project;

pub use id::InvalidId;
pub use messages::{OutputStream, RunEvent, RunFailure, RunId, RunJob, Stage};
pub use project::{Channel, File, InvalidProject, Mode, Project};
