//! Codebox's domain: projects, what makes one valid and sharing one as a snapshot; runs and what they report. Rules
//! and values only: no IO, no async and no framework, so the app and the runner apply exactly the same rules.

mod id;
pub mod projects;
pub mod runs;

pub use id::InvalidId;
pub use projects::{Channel, File, InvalidProject, Project, SharedSnapshot, Snapshot, SnapshotId};
pub use runs::{Mode, OutputStream, RunEvent, RunFailure, RunId, RunRequest, Stage};
