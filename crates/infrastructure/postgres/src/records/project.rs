use codebox_domain::{Channel, File};
use laravel::db;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use codebox_domain::{SharedSnapshot, Snapshot, SnapshotId};

/// A row of `projects`: one stored snapshot (`codebox_domain::SharedSnapshot`).
#[model(table = "projects")]
pub struct ProjectRecord {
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

impl From<ProjectRecord> for SharedSnapshot {
    fn from(row: ProjectRecord) -> Self {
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

#[factory(ProjectRecord)]
pub struct ProjectRecordFactory;

impl ProjectRecordFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ProjectRecord> {
        let snapshot = Snapshot {
            channel: Channel::Stable,
            files: vec![File {
                path: "src/main.rs".into(),
                content: format!("fn main() {{ println!(\"{}\"); }}\n", fake.unique().word()),
            }],
        };
        create!(ProjectRecord {
            id: laravel::str::random(SnapshotId::LENGTH),
            parent_id: None::<String>,
            content_hash: snapshot.hash(),
            bytes: snapshot.bytes() as i32,
            content: Content::from(snapshot),
            creator_ip_hash: "0".repeat(64),
        })
    }
}
