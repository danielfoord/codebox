use codebox_domain::{Channel, File};
use laravel::db;
use laravel::model::model;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use codebox_domain::{SharedSnapshot, Snapshot, SnapshotId};

/// A row of `projects`: one stored snapshot (`codebox_domain::Snapshot`).
#[model]
pub struct Project {
    pub id: String,
    pub parent_id: Option<String>,
    pub content: Content,
    pub content_hash: String,
    pub bytes: i32,
    pub creator_ip_hash: String,
    #[default]
    pub created_at: Timestamp,
}

/// The `content` column: a snapshot is read and written whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
pub struct Content {
    pub channel: Channel,
    pub files: Vec<File>,
}

impl From<Snapshot> for Content {
    fn from(snapshot: Snapshot) -> Self {
        Self {
            channel: snapshot.channel,
            files: snapshot.files,
        }
    }
}

impl From<Project> for SharedSnapshot {
    fn from(row: Project) -> Self {
        let id = |id: String| SnapshotId::parse(&id).expect("stored ids are valid");
        SharedSnapshot {
            id: id(row.id),
            parent: row.parent_id.map(id),
            snapshot: Snapshot {
                channel: row.content.channel,
                files: row.content.files,
            },
        }
    }
}
