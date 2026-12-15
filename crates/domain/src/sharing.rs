//! How much may be shared (docs/architecture.md, *Persistence*): enough for bursts of sharing, not enough for a
//! script to fill the disk.

/// New snapshots one address may share in each window. Sharing content already stored isn't counted.
#[derive(Clone, Copy, Debug)]
pub struct Allowance {
    pub per_minute: u32,
    pub per_hour: u32,
}

pub const PER_ADDRESS: Allowance = Allowance {
    per_minute: 10,
    per_hour: 200,
};

/// New snapshot bytes accepted across everyone in 24 hours: the cap on the database's growth.
pub const DAILY_BYTES: i64 = 1024 * 1024 * 1024;
