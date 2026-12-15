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

/// Whether a new snapshot of `new_bytes` fits under [`DAILY_BYTES`], with `stored_today` bytes already stored.
pub fn within_daily_cap(stored_today: i64, new_bytes: usize) -> bool {
    stored_today.saturating_add(new_bytes as i64) <= DAILY_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daily_cap_takes_snapshots_up_to_and_including_it() {
        assert!(within_daily_cap(0, 1));
        assert!(within_daily_cap(DAILY_BYTES - 10, 10));
        assert!(!within_daily_cap(DAILY_BYTES - 10, 11));
        assert!(!within_daily_cap(DAILY_BYTES, 1));
    }
}
