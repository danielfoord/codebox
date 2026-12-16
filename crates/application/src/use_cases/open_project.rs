//! Opening a shared snapshot by its link.

use codebox_domain::{SharedSnapshot, SnapshotId};

use crate::ports::{PortError, ProjectRepository, UnitOfWork, UnitOfWorkFactory};

pub struct OpenProject {
    pub id: String,
}

/// The snapshot named by the link, or `None` when there isn't one. An id no snapshot could have isn't looked up.
pub async fn handle(
    units: &impl UnitOfWorkFactory,
    query: OpenProject,
) -> Result<Option<SharedSnapshot>, PortError> {
    let Some(id) = SnapshotId::parse(&query.id) else {
        return Ok(None);
    };
    let mut unit = units.begin().await?;
    unit.projects().find(&id).await
}
