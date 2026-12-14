//! Sharing a project: storing it as an immutable snapshot, or finding the one that already holds it.

use std::net::IpAddr;

use codebox_protocol::InvalidProject;
use laravel::rate_limit::TooManyAttempts;
use laravel::time::{Dates, ToSpan};

use crate::models::{ID_LENGTH, Project, Snapshot};
use crate::persistence::{NewProject, unit_of_work};
use crate::services::share_limits;

/// New snapshot bytes accepted across everyone in 24 hours: the cap on the database's growth.
pub const DAILY_BYTES: i64 = 1024 * 1024 * 1024;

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
    TooMany(#[from] TooManyAttempts),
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
pub async fn handle(command: ShareProject) -> Result<Project, ShareError> {
    let ShareProject {
        snapshot,
        parent,
        sharer,
    } = command;
    codebox_protocol::Project::validate(snapshot.files.clone())?;
    let content_hash = snapshot.hash();

    unit_of_work(async |unit| {
        let projects = unit.projects();
        if let Some(existing) = projects.find_by_content_hash(&content_hash).await? {
            return Ok(existing);
        }
        if let Some(parent) = &parent
            && !projects.exists(parent).await?
        {
            return Err(ShareError::UnknownParent);
        }
        share_limits::check(sharer).await??;
        let bytes = snapshot.bytes();
        let stored_today = projects.bytes_stored_since(laravel::now().minus(1.day())).await?;
        if stored_today + bytes as i64 > DAILY_BYTES {
            return Err(ShareError::DailyCapReached);
        }

        let project = projects
            .add(NewProject {
                id: laravel::str::random(ID_LENGTH),
                parent_id: parent,
                content: snapshot,
                content_hash,
                bytes: bytes as i32,
                creator_ip_hash: share_limits::address_hash(sharer),
            })
            .await?;
        share_limits::hit(sharer).await?;
        Ok(project)
    })
    .await
}
