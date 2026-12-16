use std::net::IpAddr;

use codebox_application::ports;
use sha2::{Digest, Sha256};

/// Fingerprints addresses with a SHA-256 keyed with the app's secret, so a fingerprint can't be reversed by trying
/// every address.
#[derive(Debug, Clone, Copy, Default)]
pub struct Addresses;

impl ports::Addresses for Addresses {
    fn fingerprint(&self, ip: IpAddr) -> String {
        let key = laravel::config().app.key.clone().unwrap_or_default();
        hex::encode(Sha256::digest(format!("{key}|{ip}")))
    }
}
