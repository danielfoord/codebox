//! Projects: starting one, sharing it as an immutable snapshot, and opening a shared one.

mod limits;
pub mod starter;
pub mod store;

use std::net::IpAddr;

use codebox_domain::sharing::within_daily_cap;
use codebox_domain::{InvalidProject, Project, SharedSnapshot, Snapshot, SnapshotId};
use laravel::time::{Dates, ToSpan};

use self::store::NewSnapshot;

/// Why a project wasn't shared. The messages are shown to the person sharing.
#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error("Couldn’t share: {0}.")]
    Invalid(#[from] InvalidProject),
    #[error("The project this was changed from doesn’t exist.")]
    UnknownParent,
    #[error("That’s a lot of sharing at once. Try again in a few minutes.")]
    TooMany,
    #[error("Codebox has taken all the new projects it can for today. Try again tomorrow.")]
    DailyCapReached,
    /// The database or the cache failed: a server error, not the person's.
    #[error("the project couldn’t be shared")]
    Failed(laravel::Error),
}

impl From<laravel::Error> for ShareError {
    fn from(error: laravel::Error) -> Self {
        ShareError::Failed(error)
    }
}

/// Shares the project, returning its snapshot. Content already shared returns the snapshot holding it, and counts
/// against no limit, since it stores nothing new.
///
/// The checks and the insert need no transaction: every refusal comes before the one write, and a share that races
/// this one to the same content gets the stored snapshot back from [`store::insert`].
pub async fn share(snapshot: Snapshot, parent: Option<&str>, sharer: IpAddr) -> Result<SharedSnapshot, ShareError> {
    Project::validate(snapshot.files.clone())?;
    let parent = match parent {
        Some(id) => Some(SnapshotId::parse(id).ok_or(ShareError::UnknownParent)?),
        None => None,
    };

    if let Some(existing) = store::find_by_content(&snapshot).await? {
        return Ok(existing);
    }
    if let Some(parent) = &parent
        && !store::exists(parent).await?
    {
        return Err(ShareError::UnknownParent);
    }
    if !limits::allows(sharer).await? {
        return Err(ShareError::TooMany);
    }
    let stored_today = store::bytes_stored_since(laravel::now().minus(1.day())).await?;
    if !within_daily_cap(stored_today, snapshot.bytes()) {
        return Err(ShareError::DailyCapReached);
    }

    let shared = store::insert(NewSnapshot {
        parent,
        snapshot,
        sharer: limits::address_hash(sharer),
    })
    .await?;
    limits::count(sharer).await?;
    Ok(shared)
}

/// The snapshot a link names, or `None` when there isn't one. An id no snapshot could have isn't looked up.
pub async fn open(id: &str) -> laravel::Result<Option<SharedSnapshot>> {
    match SnapshotId::parse(id) {
        Some(id) => store::find(&id).await,
        None => Ok(None),
    }
}
