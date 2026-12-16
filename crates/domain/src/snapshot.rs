//! A snapshot: a shared project, immutable once stored, named by a short id and stored once per content.

use std::fmt;

use crate::project::{Channel, File};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// A snapshot's content: the files, and the toolchain they run on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub channel: Channel,
    pub files: Vec<File>,
}

impl Snapshot {
    /// Equal for the same toolchain and files, in whatever order the files come: what makes two shares the same.
    pub fn hash(&self) -> String {
        let mut files: Vec<&File> = self.files.iter().collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let canonical = serde_json::to_vec(&(self.channel, files)).expect("a snapshot serializes");
        hex::encode(Sha256::digest(canonical))
    }

    /// The files' size as the project limit counts it.
    pub fn bytes(&self) -> usize {
        self.files.iter().map(|file| file.content.len()).sum()
    }
}

/// A snapshot's id, the last part of its link: letters and digits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SnapshotId(String);

impl SnapshotId {
    /// 62^10 ids, so a random one never needs a second try in practice. The repository assigns them.
    pub const LENGTH: usize = 10;

    /// `None` for anything that couldn't be a snapshot's id, so it isn't looked up.
    pub fn parse(id: &str) -> Option<Self> {
        let valid = id.len() == Self::LENGTH && id.chars().all(|c| c.is_ascii_alphanumeric());
        valid.then(|| Self(id.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A stored snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedSnapshot {
    pub id: SnapshotId,
    /// The snapshot this one was changed from, when it was shared from one.
    pub parent: Option<SnapshotId>,
    pub snapshot: Snapshot,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, content: &str) -> File {
        File {
            path: path.into(),
            content: content.into(),
        }
    }

    #[test]
    fn the_same_files_in_any_order_hash_the_same() {
        let a = Snapshot {
            channel: Channel::Stable,
            files: vec![
                file("src/main.rs", "fn main() {}"),
                file("Cargo.toml", "[package]"),
            ],
        };
        let mut b = a.clone();
        b.files.reverse();
        assert_eq!(a.hash(), b.hash());

        let nightly = Snapshot {
            channel: Channel::Nightly,
            ..a.clone()
        };
        assert_ne!(a.hash(), nightly.hash());
    }

    #[test]
    fn ids_are_ten_letters_and_digits() {
        assert_eq!(
            SnapshotId::parse("aZ09bY18cX").map(|id| id.to_string()),
            Some("aZ09bY18cX".into())
        );
        for bad in ["", "too-short", "abcdefghijk", "abc/efghij", "../../etc0"] {
            assert_eq!(SnapshotId::parse(bad), None, "{bad}");
        }
    }
}
