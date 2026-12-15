use std::net::IpAddr;
use std::time::Duration;

use codebox_application::Unavailable;
use codebox_application::projects::ports::{NewSnapshot, Sharers, Snapshots};
use codebox_domain::projects::limits::Allowance;
use codebox_domain::{SharedSnapshot, Snapshot, SnapshotId};
use laravel::model::create;
use laravel::rate_limit::{self, Limit};
use laravel::time::{Dates, ToSpan};
use sha2::{Digest, Sha256};

use crate::models::{Content, Project};

/// A failed query or cache call, as an error the application can carry.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct LaravelError(laravel::Error);

fn unavailable(error: laravel::Error) -> Unavailable {
    Unavailable::new(LaravelError(error))
}

/// Stored snapshots, in the `projects` table ([`Snapshots`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct PgSnapshots;

impl Snapshots for PgSnapshots {
    async fn find(&self, id: &SnapshotId) -> Result<Option<SharedSnapshot>, Unavailable> {
        let row = Project::find(id.to_string()).await.map_err(unavailable)?;
        Ok(row.map(SharedSnapshot::from))
    }

    async fn exists(&self, id: &SnapshotId) -> Result<bool, Unavailable> {
        Project::query()
            .filter(Project::id.eq(id.as_str()))
            .exists()
            .await
            .map_err(unavailable)
    }

    async fn find_by_content(
        &self,
        snapshot: &Snapshot,
    ) -> Result<Option<SharedSnapshot>, Unavailable> {
        let row = Project::query()
            .filter(Project::content_hash.eq(snapshot.hash()))
            .first()
            .await
            .map_err(unavailable)?;
        Ok(row.map(SharedSnapshot::from))
    }

    async fn bytes_stored_within(&self, window: Duration) -> Result<i64, Unavailable> {
        let since = laravel::now().minus((window.as_secs() as i64).seconds());
        // Postgres sums an integer column as a bigint.
        let bytes: Option<i64> = Project::query()
            .filter(Project::created_at.ge(since))
            .sum(Project::bytes)
            .await
            .map_err(unavailable)?;
        Ok(bytes.unwrap_or_default())
    }

    /// One statement, so no transaction: the content hash is unique, and a share that raced this one to the same
    /// content gets its row back.
    async fn insert(&self, new: NewSnapshot) -> Result<SharedSnapshot, Unavailable> {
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
        .await
        .map_err(unavailable)?;
        Ok(row.into())
    }
}

/// The people sharing ([`Sharers`]): counters in the cache store, and addresses kept only as a keyed hash.
#[derive(Debug, Clone, Copy, Default)]
pub struct PgSharers;

impl PgSharers {
    fn limits(ip: IpAddr, allowance: Allowance) -> [(String, Limit); 2] {
        [
            (
                format!("snapshots:minute:{ip}"),
                Limit::per_minute(allowance.per_minute),
            ),
            (
                format!("snapshots:hour:{ip}"),
                Limit::per_hour(allowance.per_hour),
            ),
        ]
    }
}

impl Sharers for PgSharers {
    async fn allows(&self, ip: IpAddr, allowance: Allowance) -> Result<bool, Unavailable> {
        for (key, limit) in Self::limits(ip, allowance) {
            if rate_limit::check(&key, limit)
                .await
                .map_err(unavailable)?
                .is_err()
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn count(&self, ip: IpAddr, allowance: Allowance) -> Result<(), Unavailable> {
        for (key, limit) in Self::limits(ip, allowance) {
            rate_limit::hit(&key, limit).await.map_err(unavailable)?;
        }
        Ok(())
    }

    /// Keyed with the app's secret, so the hash can't be reversed by trying every address.
    fn fingerprint(&self, ip: IpAddr) -> String {
        let key = laravel::config().app.key.clone().unwrap_or_default();
        hex::encode(Sha256::digest(format!("{key}|{ip}")))
    }
}
