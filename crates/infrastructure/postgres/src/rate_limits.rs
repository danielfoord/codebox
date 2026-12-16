//! Per-address counters in the cache store (the database store in production).

use std::net::IpAddr;

use codebox_application::ports::{self, PortError};
use codebox_domain::sharing::Allowance;
use laravel::rate_limit::{self, Limit};

#[derive(Debug, Clone, Copy, Default)]
pub struct RateLimits;

impl ports::RateLimits for RateLimits {
    async fn allows(
        &self,
        action: &str,
        ip: IpAddr,
        allowance: Allowance,
    ) -> Result<bool, PortError> {
        for (key, limit) in limits(action, ip, allowance) {
            if rate_limit::check(&key, limit)
                .await
                .map_err(PortError::new)?
                .is_err()
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn count(&self, action: &str, ip: IpAddr, allowance: Allowance) -> Result<(), PortError> {
        for (key, limit) in limits(action, ip, allowance) {
            rate_limit::hit(&key, limit).await.map_err(PortError::new)?;
        }
        Ok(())
    }
}

fn limits(action: &str, ip: IpAddr, allowance: Allowance) -> [(String, Limit); 2] {
    [
        (
            format!("{action}:minute:{ip}"),
            Limit::per_minute(allowance.per_minute),
        ),
        (
            format!("{action}:hour:{ip}"),
            Limit::per_hour(allowance.per_hour),
        ),
    ]
}
