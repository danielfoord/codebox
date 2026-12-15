//! The `projects` table: the only code that queries it, so these functions are the whole contract between the app
//! and the stored snapshots. They take and return domain types; the rows stay in here.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "the one place that queries projects"
)]

use codebox_domain::{SharedSnapshot, Snapshot, SnapshotId};
use laravel::model::create;
use laravel::time::ZonedDateTime;

use crate::models::{Content, Project};

/// A snapshot to store.
pub struct NewSnapshot {
    pub parent: Option<SnapshotId>,
    pub snapshot: Snapshot,
    /// Who shared it, as [`super::limits::address_hash`].
    pub sharer: String,
}

pub async fn find(id: &SnapshotId) -> laravel::Result<Option<SharedSnapshot>> {
    Ok(Project::find(id.to_string()).await?.map(SharedSnapshot::from))
}

pub async fn exists(id: &SnapshotId) -> laravel::Result<bool> {
    Project::query().filter(Project::id.eq(id.as_str())).exists().await
}

/// The snapshot holding exactly this content, by [`Snapshot::hash`].
pub async fn find_by_content(snapshot: &Snapshot) -> laravel::Result<Option<SharedSnapshot>> {
    let found = Project::query()
        .filter(Project::content_hash.eq(snapshot.hash()))
        .first()
        .await?;
    Ok(found.map(SharedSnapshot::from))
}

/// The size of the snapshots stored since `since`.
pub async fn bytes_stored_since(since: ZonedDateTime) -> laravel::Result<i64> {
    // Postgres sums an integer column as a bigint.
    let bytes: Option<i64> = Project::query()
        .filter(Project::created_at.ge(since))
        .sum(Project::bytes)
        .await?;
    Ok(bytes.unwrap_or_default())
}

/// Stores the snapshot under a new id, or returns the one already holding its content: stored by a share that raced
/// this one after it checked.
pub async fn insert(new: NewSnapshot) -> laravel::Result<SharedSnapshot> {
    let hash = new.snapshot.hash();
    let bytes = new.snapshot.bytes() as i32;
    let row = Project::first_or_create(
        Project::content_hash.eq(hash),
        create!(Project {
            id: laravel::str::random(SnapshotId::LENGTH),
            parent_id: new.parent.map(|parent| parent.to_string()),
            content: Content::from(new.snapshot),
            bytes,
            creator_ip_hash: new.sharer,
            ..
        }),
    )
    .await?;
    Ok(row.into())
}
