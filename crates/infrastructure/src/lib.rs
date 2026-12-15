//! Codebox's infrastructure: adapters that implement the application's ports on real systems. NATS (runs) is
//! always built; `web` adds what the web app needs (the database through Laravel, rate limits, address
//! fingerprints) and `runner` what a runner needs (Docker sandboxes, the job consumer), so neither builds the
//! other's dependencies.

pub mod nats;
#[cfg(feature = "runner")]
pub mod sandbox;

#[cfg(feature = "web")]
pub mod addresses;
#[cfg(feature = "web")]
pub mod persistence;
#[cfg(feature = "web")]
pub mod rate_limits;
