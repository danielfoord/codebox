use laravel::model::create;
use laravel::time::ZonedDateTime;

use super::UnitOfWork;
use crate::models::{Project, Snapshot};

/// Shared snapshots, in the `projects` table.
pub struct ProjectRepository<'unit> {
    _unit: &'unit UnitOfWork,
}

/// A snapshot to store: everything but what the database fills in.
pub struct NewProject {
    pub id: String,
    pub parent_id: Option<String>,
    pub content: Snapshot,
    pub content_hash: String,
    pub bytes: i32,
    pub creator_ip_hash: String,
}

impl<'unit> ProjectRepository<'unit> {
    pub(super) fn new(unit: &'unit UnitOfWork) -> Self {
        Self { _unit: unit }
    }

    pub async fn find(&self, id: &str) -> laravel::Result<Option<Project>> {
        Project::find(id.to_owned()).await
    }

    pub async fn exists(&self, id: &str) -> laravel::Result<bool> {
        Project::query().filter(Project::id.eq(id)).exists().await
    }

    /// The snapshot holding exactly this content, by [`Snapshot::hash`].
    pub async fn find_by_content_hash(&self, hash: &str) -> laravel::Result<Option<Project>> {
        Project::query().filter(Project::content_hash.eq(hash)).first().await
    }

    /// The size of the snapshots stored since `since`.
    pub async fn bytes_stored_since(&self, since: ZonedDateTime) -> laravel::Result<i64> {
        // Postgres sums an integer column as a bigint.
        let bytes: Option<i64> = Project::query()
            .filter(Project::created_at.ge(since))
            .sum(Project::bytes)
            .await?;
        Ok(bytes.unwrap_or_default())
    }

    /// Stores `project`, or returns the snapshot that already holds its content: one stored by a share that raced
    /// this one after it checked. A savepoint keeps the unit's transaction usable when the insert loses.
    pub async fn add(&self, project: NewProject) -> laravel::Result<Project> {
        let NewProject {
            id,
            parent_id,
            content,
            content_hash,
            bytes,
            creator_ip_hash,
        } = project;
        Project::first_or_create(
            Project::content_hash.eq(content_hash),
            create!(Project {
                id,
                parent_id,
                content,
                bytes,
                creator_ip_hash,
                ..
            }),
        )
        .await
    }
}
