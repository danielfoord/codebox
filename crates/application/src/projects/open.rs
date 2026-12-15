use codebox_domain::{SharedSnapshot, SnapshotId};

use super::ports::Snapshots;
use crate::Unavailable;

/// The snapshot a link names, or `None` when there isn't one. An id no snapshot could have isn't looked up.
pub async fn open(
    snapshots: &impl Snapshots,
    id: &str,
) -> Result<Option<SharedSnapshot>, Unavailable> {
    match SnapshotId::parse(id) {
        Some(id) => snapshots.find(&id).await,
        None => Ok(None),
    }
}
