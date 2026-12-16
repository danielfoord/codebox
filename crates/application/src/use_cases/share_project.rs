//! Sharing a project: storing it as an immutable snapshot, or finding the one that already holds it.

use std::net::IpAddr;
use std::time::Duration;

use codebox_domain::sharing::{DAILY_BYTES, PER_ADDRESS};
use codebox_domain::{InvalidProject, Project, SharedSnapshot, Snapshot, SnapshotId};

use crate::ports::{
    Addresses, NewSnapshot, PortError, ProjectRepository, RateLimits, UnitOfWork,
    UnitOfWorkFactory, transact,
};

/// What new snapshots are counted under, per address.
const SHARES: &str = "snapshots";
/// The window the daily cap counts over.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub struct ShareProject {
    pub snapshot: Snapshot,
    /// The snapshot the project was opened from, when it was.
    pub parent: Option<String>,
    pub sharer: IpAddr,
}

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
    /// Storage failed: a server error, not the person's.
    #[error("the project couldn’t be shared")]
    Failed(#[from] PortError),
}

/// The adapters sharing uses.
pub struct Sharing<'a, U, L, A> {
    pub units: &'a U,
    pub limits: &'a L,
    pub addresses: &'a A,
}

/// Shares the project, returning its snapshot. Content already shared returns the snapshot holding it, and counts
/// against no limit, since it stores nothing new.
pub async fn handle<U, L, A>(
    sharing: Sharing<'_, U, L, A>,
    command: ShareProject,
) -> Result<SharedSnapshot, ShareError>
where
    U: UnitOfWorkFactory,
    L: RateLimits,
    A: Addresses,
{
    let ShareProject {
        snapshot,
        parent,
        sharer,
    } = command;
    Project::validate(snapshot.files.clone())?;
    let parent = match parent {
        Some(id) => Some(SnapshotId::parse(&id).ok_or(ShareError::UnknownParent)?),
        None => None,
    };

    let shared = transact(sharing.units, async |unit| {
        let mut projects = unit.projects();
        if let Some(existing) = projects.find_by_content(&snapshot).await? {
            return Ok(Shared::Existing(existing));
        }
        if let Some(parent) = &parent
            && !projects.exists(parent).await?
        {
            return Err(ShareError::UnknownParent);
        }
        if !sharing.limits.allows(SHARES, sharer, PER_ADDRESS).await? {
            return Err(ShareError::TooMany);
        }
        let stored_today = projects.bytes_stored_within(DAY).await?;
        if stored_today + snapshot.bytes() as i64 > DAILY_BYTES {
            return Err(ShareError::DailyCapReached);
        }
        let new = NewSnapshot {
            parent,
            snapshot,
            sharer: sharing.addresses.fingerprint(sharer),
        };
        Ok(Shared::New(projects.add(new).await?))
    })
    .await?;

    match shared {
        Shared::Existing(existing) => Ok(existing),
        Shared::New(new) => {
            // Counted once stored: a share that fails stores nothing and uses no allowance.
            if let Err(error) = sharing.limits.count(SHARES, sharer, PER_ADDRESS).await {
                tracing::warn!(%error, "counting a share failed");
            }
            Ok(new)
        }
    }
}

enum Shared {
    Existing(SharedSnapshot),
    New(SharedSnapshot),
}
