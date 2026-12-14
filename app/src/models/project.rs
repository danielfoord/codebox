use codebox_protocol::{Channel, File};
use laravel::db;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Letters and digits: 62^10 ids, so a random one never needs a second try in practice.
pub const ID_LENGTH: usize = 10;

/// A shared project: immutable once saved, named by a short random id and stored once per content.
#[model]
pub struct Project {
    pub id: String,
    /// The snapshot this one was changed from, when it was shared from one.
    pub parent_id: Option<String>,
    pub content: Snapshot,
    pub content_hash: String,
    pub bytes: i32,
    #[serde(skip)]
    pub creator_ip_hash: String,
    #[default]
    pub created_at: Timestamp,
}

/// What a snapshot holds: the files, and the toolchain they run on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, db::Json)]
pub struct Snapshot {
    pub channel: Channel,
    pub files: Vec<File>,
}

impl Snapshot {
    /// Equal for the same toolchain and files, in whatever order the files come.
    pub fn hash(&self) -> String {
        let mut files: Vec<&File> = self.files.iter().collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let canonical = serde_json::to_vec(&(self.channel, files)).expect("a snapshot serializes");
        hex::encode(Sha256::digest(canonical))
    }

    /// The files' size as the project limit counts it.
    pub fn bytes(&self) -> usize {
        self.files.iter().map(|file| file.content.len()).sum()
    }
}

/// Whether `id` could be a snapshot's id, so anything else is a 404 without a query.
pub fn is_project_id(id: &str) -> bool {
    id.len() == ID_LENGTH && id.chars().all(|c| c.is_ascii_alphanumeric())
}

#[factory(Project)]
pub struct ProjectFactory;

impl ProjectFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Project> {
        let snapshot = Snapshot {
            channel: Channel::Stable,
            files: vec![File {
                path: "src/main.rs".into(),
                content: format!("fn main() {{ println!(\"{}\"); }}\n", fake.unique().word()),
            }],
        };
        create!(Project {
            id: laravel::str::random(ID_LENGTH),
            parent_id: None::<String>,
            content_hash: snapshot.hash(),
            bytes: snapshot.bytes() as i32,
            content: snapshot,
            creator_ip_hash: "0".repeat(64),
        })
    }
}
