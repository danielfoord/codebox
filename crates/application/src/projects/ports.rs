//! What the projects use cases need from the outside world.

use std::future::Future;
use std::net::IpAddr;
use std::time::Duration;

use codebox_domain::projects::limits::Allowance;
use codebox_domain::{SharedSnapshot, Snapshot, SnapshotId};

use crate::Unavailable;

/// Stored snapshots. Each method is one atomic operation, so no use case needs a transaction around them.
pub trait Snapshots: Send + Sync {
    fn find(
        &self,
        id: &SnapshotId,
    ) -> impl Future<Output = Result<Option<SharedSnapshot>, Unavailable>> + Send;

    fn exists(&self, id: &SnapshotId) -> impl Future<Output = Result<bool, Unavailable>> + Send;

    /// The stored snapshot holding exactly this content, by [`Snapshot::hash`].
    fn find_by_content(
        &self,
        snapshot: &Snapshot,
    ) -> impl Future<Output = Result<Option<SharedSnapshot>, Unavailable>> + Send;

    /// The size of the snapshots stored within the last `window`.
    fn bytes_stored_within(
        &self,
        window: Duration,
    ) -> impl Future<Output = Result<i64, Unavailable>> + Send;

    /// Stores the snapshot under a new id, or returns the stored one holding its content: stored by a share that
    /// raced this one after it checked.
    fn insert(
        &self,
        new: NewSnapshot,
    ) -> impl Future<Output = Result<SharedSnapshot, Unavailable>> + Send;
}

/// A snapshot to store.
#[derive(Clone, Debug, PartialEq)]
pub struct NewSnapshot {
    pub parent: Option<SnapshotId>,
    pub snapshot: Snapshot,
    /// Who shared it, as [`Sharers::fingerprint`] gives it.
    pub sharer: String,
}

/// The people sharing: how much each address has shared, and who shared a snapshot without storing their address.
pub trait Sharers: Send + Sync {
    /// Whether `ip` may share another new snapshot within `allowance`.
    fn allows(
        &self,
        ip: IpAddr,
        allowance: Allowance,
    ) -> impl Future<Output = Result<bool, Unavailable>> + Send;

    /// Counts a new snapshot shared by `ip` against `allowance`.
    fn count(
        &self,
        ip: IpAddr,
        allowance: Allowance,
    ) -> impl Future<Output = Result<(), Unavailable>> + Send;

    /// The same for the same address, and not reversible to it.
    fn fingerprint(&self, ip: IpAddr) -> String;
}
