//! How much one address may share: counters in the cache store, and the address kept only as a keyed hash.

use std::net::IpAddr;

use codebox_domain::sharing::PER_ADDRESS;
use laravel::rate_limit::{self, Limit};
use sha2::{Digest, Sha256};

/// Whether `ip` may share another new snapshot.
pub async fn allows(ip: IpAddr) -> laravel::Result<bool> {
    for (key, limit) in limits(ip) {
        if rate_limit::check(&key, limit).await?.is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Counts a new snapshot shared by `ip`.
pub async fn count(ip: IpAddr) -> laravel::Result<()> {
    for (key, limit) in limits(ip) {
        rate_limit::hit(&key, limit).await?;
    }
    Ok(())
}

/// Who shared a snapshot, for cleaning up abuse, without storing their address: keyed with the app's secret, so the
/// hash can't be reversed by trying every address.
pub fn address_hash(ip: IpAddr) -> String {
    let key = laravel::config().app.key.clone().unwrap_or_default();
    hex::encode(Sha256::digest(format!("{key}|{ip}")))
}

fn limits(ip: IpAddr) -> [(String, Limit); 2] {
    [
        (
            format!("snapshots:minute:{ip}"),
            Limit::per_minute(PER_ADDRESS.per_minute),
        ),
        (format!("snapshots:hour:{ip}"), Limit::per_hour(PER_ADDRESS.per_hour)),
    ]
}
