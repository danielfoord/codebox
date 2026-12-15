//! Codebox's domain: projects and what makes one valid, runs and what they report, and sharing projects as
//! snapshots. Rules and values only: no IO and no framework, so the app and the runner apply exactly the same rules.

mod id;
pub mod project;
pub mod run;
pub mod sharing;
pub mod snapshot;

pub use id::InvalidId;
pub use project::{Channel, File, InvalidProject, Mode, Project};
pub use run::{OutputStream, RunEvent, RunFailure, RunId, RunRequest, Stage};
pub use snapshot::{SharedSnapshot, Snapshot, SnapshotId};
