//! Opening a shared snapshot by its link.

use crate::models::{Project, is_project_id};
use crate::persistence::unit_of_work;

pub struct OpenProject {
    pub id: String,
}

/// The snapshot named by the link, or `None` when there isn't one. An id no snapshot could have isn't looked up.
pub async fn handle(query: OpenProject) -> laravel::Result<Option<Project>> {
    if !is_project_id(&query.id) {
        return Ok(None);
    }
    unit_of_work(async |unit| unit.projects().find(&query.id).await).await
}
