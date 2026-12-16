use std::time::Duration;

use codebox_application::ports::{self, NewSnapshot, PortError};
use codebox_domain::{SharedSnapshot, Snapshot, SnapshotId};
use laravel::model::create;

use crate::UnitOfWork;
use crate::records::{Content, ProjectRecord};

/// Shared snapshots, in the `projects` table.
pub struct ProjectRepository<'unit> {
    unit: &'unit mut UnitOfWork,
}

impl<'unit> ProjectRepository<'unit> {
    pub(crate) fn new(unit: &'unit mut UnitOfWork) -> Self {
        Self { unit }
    }
}

impl ports::ProjectRepository for ProjectRepository<'_> {
    async fn find(&mut self, id: &SnapshotId) -> Result<Option<SharedSnapshot>, PortError> {
        let id = id.to_string();
        let row = self
            .unit
            .run(async || ProjectRecord::find(id).await)
            .await?;
        Ok(row.map(SharedSnapshot::from))
    }

    async fn exists(&mut self, id: &SnapshotId) -> Result<bool, PortError> {
        let id = id.as_str();
        self.unit
            .run(async || {
                ProjectRecord::query()
                    .filter(ProjectRecord::id.eq(id))
                    .exists()
                    .await
            })
            .await
    }

    async fn find_by_content(
        &mut self,
        snapshot: &Snapshot,
    ) -> Result<Option<SharedSnapshot>, PortError> {
        let hash = snapshot.hash();
        let row = self
            .unit
            .run(async || {
                ProjectRecord::query()
                    .filter(ProjectRecord::content_hash.eq(hash))
                    .first()
                    .await
            })
            .await?;
        Ok(row.map(SharedSnapshot::from))
    }

    async fn bytes_stored_within(&mut self, window: Duration) -> Result<i64, PortError> {
        let since = laravel::now() - window;
        // Postgres sums an integer column as a bigint.
        let bytes: Option<i64> = self
            .unit
            .run(async || {
                ProjectRecord::query()
                    .filter(ProjectRecord::created_at.ge(since))
                    .sum(ProjectRecord::bytes)
                    .await
            })
            .await?;
        Ok(bytes.unwrap_or_default())
    }

    /// A savepoint (in `first_or_create`) keeps the unit's transaction usable when the insert loses a race.
    async fn add(&mut self, new: NewSnapshot) -> Result<SharedSnapshot, PortError> {
        let hash = new.snapshot.hash();
        let bytes = new.snapshot.bytes() as i32;
        let row = self
            .unit
            .run(async || {
                ProjectRecord::first_or_create(
                    ProjectRecord::content_hash.eq(hash),
                    create!(ProjectRecord {
                        id: laravel::str::random(SnapshotId::LENGTH),
                        parent_id: new.parent.map(|parent| parent.to_string()),
                        content: Content::from(new.snapshot),
                        bytes,
                        creator_ip_hash: new.sharer,
                        ..
                    }),
                )
                .await
            })
            .await?;
        Ok(row.into())
    }
}
