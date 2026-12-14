//! How much one address may share (docs/architecture.md, *Persistence*). The counters live in the cache store, not
//! in the application's tables.

use std::net::IpAddr;

use laravel::rate_limit::{self, Limit, TooManyAttempts};
use sha2::{Digest, Sha256};

/// New snapshots one address may share: bursts of saving and sharing fit, a script filling the disk doesn't.
pub const PER_MINUTE: u32 = 10;
pub const PER_HOUR: u32 = 200;

/// Whether `ip` may share another new snapshot.
pub async fn check(ip: IpAddr) -> laravel::Result<Result<(), TooManyAttempts>> {
    for (key, limit) in limits(ip) {
        if let Err(refused) = rate_limit::check(&key, limit).await? {
            return Ok(Err(refused));
        }
    }
    Ok(Ok(()))
}

/// Counts a new snapshot shared by `ip`.
pub async fn hit(ip: IpAddr) -> laravel::Result<()> {
    for (key, limit) in limits(ip) {
        rate_limit::hit(&key, limit).await?;
    }
    Ok(())
}

/// Who shared a snapshot, for cleaning up abuse, without storing their address: keyed with the app's secret.
pub fn address_hash(ip: IpAddr) -> String {
    let key = laravel::config().app.key.clone().unwrap_or_default();
    hex::encode(Sha256::digest(format!("{key}|{ip}")))
}

fn limits(ip: IpAddr) -> [(String, Limit); 2] {
    [
        (format!("snapshots:minute:{ip}"), Limit::per_minute(PER_MINUTE)),
        (format!("snapshots:hour:{ip}"), Limit::per_hour(PER_HOUR)),
    ]
}
