use std::net::IpAddr;

use codebox_domain::projects::limits::{DAILY_WINDOW, PER_ADDRESS, within_daily_cap};
use codebox_domain::{InvalidProject, Project, SharedSnapshot, Snapshot, SnapshotId};

use super::ports::{NewSnapshot, Sharers, Snapshots};
use crate::Unavailable;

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
    /// A server error, not the person's.
    #[error("the project couldn’t be shared")]
    Unavailable(#[from] Unavailable),
}

/// Shares the project, returning its snapshot. Content already shared returns the snapshot holding it, and counts
/// against no limit, since it stores nothing new.
///
/// The checks and the insert need no transaction: every refusal comes before the one write, and a share that races
/// this one to the same content gets the stored snapshot back from [`Snapshots::insert`].
pub async fn share(
    snapshots: &impl Snapshots,
    sharers: &impl Sharers,
    snapshot: Snapshot,
    parent: Option<&str>,
    sharer: IpAddr,
) -> Result<SharedSnapshot, ShareError> {
    Project::validate(snapshot.files.clone())?;
    let parent = match parent {
        Some(id) => Some(SnapshotId::parse(id).ok_or(ShareError::UnknownParent)?),
        None => None,
    };

    if let Some(existing) = snapshots.find_by_content(&snapshot).await? {
        return Ok(existing);
    }
    if let Some(parent) = &parent
        && !snapshots.exists(parent).await?
    {
        return Err(ShareError::UnknownParent);
    }
    if !sharers.allows(sharer, PER_ADDRESS).await? {
        return Err(ShareError::TooMany);
    }
    let stored_today = snapshots.bytes_stored_within(DAILY_WINDOW).await?;
    if !within_daily_cap(stored_today, snapshot.bytes()) {
        return Err(ShareError::DailyCapReached);
    }

    let shared = snapshots
        .insert(NewSnapshot {
            parent,
            snapshot,
            sharer: sharers.fingerprint(sharer),
        })
        .await?;
    sharers.count(sharer, PER_ADDRESS).await?;
    Ok(shared)
}
