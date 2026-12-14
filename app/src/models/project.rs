use std::net::IpAddr;

use codebox_protocol::{Channel, File, InvalidProject};
use laravel::db;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::rate_limit::{self, Limit, TooManyAttempts};
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Letters and digits: 62^10 ids, so a random one never needs a second try in practice.
pub const ID_LENGTH: usize = 10;
/// New snapshots one IP address may share: bursts of saving and sharing fit, a script filling the disk doesn't.
pub const PER_MINUTE: u32 = 10;
pub const PER_HOUR: u32 = 200;
/// New snapshot bytes accepted across everyone in 24 hours: the cap on the database's growth.
pub const DAILY_BYTES: i64 = 1024 * 1024 * 1024;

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

/// Why a snapshot wasn't saved. The messages are shown to the person sharing.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("Couldn’t share: {0}.")]
    Invalid(#[from] InvalidProject),
    #[error("The project this was changed from doesn’t exist.")]
    UnknownParent,
    #[error("That’s a lot of sharing at once. Try again in a few minutes.")]
    TooMany(#[from] TooManyAttempts),
    #[error("Codebox has taken all the new projects it can for today. Try again tomorrow.")]
    DailyCapReached,
    /// The database or the cache failed: a server error, not the person's.
    #[error("the snapshot couldn’t be saved")]
    Failed(laravel::Error),
}

impl From<laravel::Error> for SaveError {
    fn from(error: laravel::Error) -> Self {
        SaveError::Failed(error)
    }
}

impl Project {
    /// Saves `snapshot` as shared by `ip`, or finds the snapshot that already holds the same content (which
    /// counts against no limit, since it stores nothing new).
    pub async fn save(snapshot: Snapshot, parent: Option<String>, ip: IpAddr) -> Result<Project, SaveError> {
        codebox_protocol::Project::validate(snapshot.files.clone())?;
        let hash = snapshot.hash();
        if let Some(existing) = Self::with_hash(&hash).await? {
            return Ok(existing);
        }
        if let Some(parent) = &parent
            && Self::find(parent.clone()).await?.is_none()
        {
            return Err(SaveError::UnknownParent);
        }

        let limits = limits(ip);
        for (key, limit) in &limits {
            rate_limit::check(key, *limit).await??;
        }
        let bytes = snapshot.bytes();
        // Postgres sums an integer column as a bigint.
        let today: i64 = Self::query()
            .filter(Self::created_at.ge(laravel::now().minus(1.day())))
            .sum(Self::bytes)
            .await?
            .unwrap_or_default();
        if today + bytes as i64 > DAILY_BYTES {
            return Err(SaveError::DailyCapReached);
        }

        let saved = create!(Project {
            id: laravel::str::random(ID_LENGTH),
            parent_id: parent,
            content: snapshot,
            content_hash: hash.clone(),
            bytes: bytes as i32,
            creator_ip_hash: ip_hash(ip),
        })
        .await;
        let project = match saved {
            Ok(project) => project,
            // Someone shared the same content a moment earlier.
            Err(error) => Self::with_hash(&hash).await?.ok_or(error)?,
        };
        for (key, limit) in &limits {
            rate_limit::hit(key, *limit).await?;
        }
        Ok(project)
    }

    async fn with_hash(hash: &str) -> laravel::Result<Option<Project>> {
        Self::query().filter(Self::content_hash.eq(hash)).first().await
    }
}

/// Whether `id` could be a snapshot's id, so anything else is a 404 without a query.
pub fn is_project_id(id: &str) -> bool {
    id.len() == ID_LENGTH && id.chars().all(|c| c.is_ascii_alphanumeric())
}

fn limits(ip: IpAddr) -> [(String, Limit); 2] {
    [
        (format!("snapshots:minute:{ip}"), Limit::per_minute(PER_MINUTE)),
        (format!("snapshots:hour:{ip}"), Limit::per_hour(PER_HOUR)),
    ]
}

/// Who shared a snapshot, for cleaning up abuse, without storing their address: keyed with the app's secret.
fn ip_hash(ip: IpAddr) -> String {
    let key = laravel::config().app.key.clone().unwrap_or_default();
    hex::encode(Sha256::digest(format!("{key}|{ip}")))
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
            creator_ip_hash: ip_hash(IpAddr::from([127, 0, 0, 1])),
        })
    }
}
