//! The tables' rows, as Laravel models: records, not the domain's entities. Only the repositories use them, mapping
//! records to and from the domain (`codebox_domain`).

pub mod project;
pub mod user;

pub use project::{Content, ProjectRecord, ProjectRecordFactory};
pub use user::{UserRecord, UserRecordFactory};
