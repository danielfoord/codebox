//! Projects: what a valid one is, the files a new one starts with, and sharing one as a snapshot: immutable once
//! stored, named by a short id, and stored once per content.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How big a project may be, and how much may be shared (docs/architecture.md, *Persistence*): enough for bursts of
/// sharing, not enough for a script to fill the disk.
pub mod limits {
    use std::time::Duration;

    pub const FILES: usize = 50;
    pub const TOTAL_BYTES: usize = 256 * 1024;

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

    /// New snapshot bytes accepted across everyone in each [`DAILY_WINDOW`]: the cap on the database's growth.
    pub const DAILY_BYTES: i64 = 1024 * 1024 * 1024;
    pub const DAILY_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

    /// Whether a new snapshot of `new_bytes` fits under [`DAILY_BYTES`], with `stored_today` bytes already stored.
    pub fn within_daily_cap(stored_today: i64, new_bytes: usize) -> bool {
        stored_today.saturating_add(new_bytes as i64) <= DAILY_BYTES
    }
}

/// Crates pre-compiled into the sandbox image: the `[dependencies]` of sandbox/Cargo.toml.
pub static ALLOWED_CRATES: LazyLock<BTreeSet<String>> = LazyLock::new(|| {
    let manifest: toml::Table = include_str!("../../../sandbox/Cargo.toml")
        .parse()
        .expect("sandbox/Cargo.toml is valid TOML");
    manifest["dependencies"]
        .as_table()
        .expect("sandbox/Cargo.toml has [dependencies]")
        .keys()
        .cloned()
        .collect()
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub content: String,
}

/// The Rust toolchain a job builds with. The sandbox image pins both: see sandbox/Dockerfile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    /// A dated nightly, so `#![feature(...)]` works.
    Nightly,
}

impl Channel {
    pub fn as_arg(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Nightly => "nightly",
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InvalidProject {
    #[error("a project can hold at most {} files", limits::FILES)]
    TooManyFiles,
    #[error("a project can hold at most {} KiB of source", limits::TOTAL_BYTES / 1024)]
    TooLarge,
    #[error("{0} appears more than once")]
    Duplicate(String),
    #[error("{0} is not allowed: files must be Cargo.toml or .rs modules under src/")]
    BadPath(String),
    #[error("src/main.rs is required")]
    MissingMain,
    #[error("Cargo.toml is invalid: {0}")]
    BadManifest(String),
    #[error("unavailable crates: {}. Available: {}", .0.join(", "), allowed_list())]
    UnavailableCrates(Vec<String>),
}

fn allowed_list() -> String {
    ALLOWED_CRATES
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
}

/// A validated project: only `src/` files make it into the sandbox, since the image owns the manifest.
#[derive(Debug)]
pub struct Project {
    sources: Vec<File>,
}

impl Project {
    pub fn validate(files: Vec<File>) -> Result<Self, InvalidProject> {
        if files.len() > limits::FILES {
            return Err(InvalidProject::TooManyFiles);
        }
        if files.iter().map(|file| file.content.len()).sum::<usize>() > limits::TOTAL_BYTES {
            return Err(InvalidProject::TooLarge);
        }

        let mut seen = BTreeSet::new();
        for file in &files {
            if !seen.insert(file.path.as_str()) {
                return Err(InvalidProject::Duplicate(file.path.clone()));
            }
            if file.path != "Cargo.toml" && !is_module_path(&file.path) {
                return Err(InvalidProject::BadPath(file.path.clone()));
            }
        }
        if !seen.contains("src/main.rs") {
            return Err(InvalidProject::MissingMain);
        }
        if let Some(manifest) = files.iter().find(|file| file.path == "Cargo.toml") {
            check_dependencies(&manifest.content)?;
        }

        let sources = files
            .into_iter()
            .filter(|file| file.path != "Cargo.toml")
            .collect();
        Ok(Self { sources })
    }

    /// The project's `src/` files; `Cargo.toml` is dropped because the sandbox image owns the manifest.
    pub fn sources(&self) -> &[File] {
        &self.sources
    }
}

fn is_module_path(path: &str) -> bool {
    let Some(module) = path
        .strip_prefix("src/")
        .and_then(|rest| rest.strip_suffix(".rs"))
    else {
        return false;
    };
    module.split('/').all(|segment| {
        let mut chars = segment.chars();
        chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn check_dependencies(manifest: &str) -> Result<(), InvalidProject> {
    let manifest: toml::Table = manifest.parse().map_err(|error: toml::de::Error| {
        InvalidProject::BadManifest(error.message().to_owned())
    })?;
    let unavailable: Vec<String> = ["dependencies", "dev-dependencies", "build-dependencies"]
        .iter()
        .filter_map(|section| manifest.get(*section).and_then(toml::Value::as_table))
        .flat_map(|deps| deps.keys())
        .filter(|name| !ALLOWED_CRATES.contains(*name))
        .cloned()
        .collect();
    if unavailable.is_empty() {
        Ok(())
    } else {
        Err(InvalidProject::UnavailableCrates(unavailable))
    }
}

const STARTER_MAIN: &str = r#"mod greeting;

fn main() {
    println!("{}", greeting::hello("Codebox"));
}
"#;

const STARTER_GREETING: &str = r#"pub fn hello(name: &str) -> String {
    format!("Hello, {name}!")
}
"#;

const STARTER_MANIFEST: &str = r#"[package]
name = "playground"
version = "0.1.0"
edition = "2024"

[dependencies]
"#;

/// The files a new project starts with: a binary with a module, so the editor shows more than one file.
pub fn starter() -> Vec<File> {
    let file = |path: &str, content: &str| File {
        path: path.into(),
        content: content.into(),
    };
    vec![
        file("src/main.rs", STARTER_MAIN),
        file("src/greeting.rs", STARTER_GREETING),
        file("Cargo.toml", STARTER_MANIFEST),
    ]
}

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
    /// 62^10 ids, so a random one never needs a second try in practice. The store assigns them.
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

    fn starter() -> Vec<File> {
        vec![
            file("src/main.rs", "mod util;\nfn main() {}\n"),
            file("src/util.rs", ""),
            file(
                "Cargo.toml",
                "[package]\nname = \"playground\"\n\n[dependencies]\nrand = \"0.10\"\n",
            ),
        ]
    }

    #[test]
    fn accepts_a_multi_file_project_and_drops_the_manifest() {
        let project = Project::validate(starter()).unwrap();
        let paths: Vec<&str> = project
            .sources()
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["src/main.rs", "src/util.rs"]);
    }

    #[test]
    fn rejects_paths_outside_src() {
        for path in [
            "main.rs",
            "src/../etc/passwd.rs",
            "src/notes.txt",
            "src/my-mod.rs",
            "/src/main.rs",
            "src/1x.rs",
        ] {
            let mut files = starter();
            files.push(file(path, ""));
            assert_eq!(
                Project::validate(files).unwrap_err(),
                InvalidProject::BadPath(path.into()),
                "{path}"
            );
        }
    }

    #[test]
    fn requires_main() {
        let files = vec![file("src/lib.rs", "")];
        assert_eq!(
            Project::validate(files).unwrap_err(),
            InvalidProject::MissingMain
        );
    }

    #[test]
    fn rejects_duplicates_and_oversized_projects() {
        let mut files = starter();
        files.push(file("src/util.rs", ""));
        assert_eq!(
            Project::validate(files).unwrap_err(),
            InvalidProject::Duplicate("src/util.rs".into())
        );

        let too_many = (0..=limits::FILES)
            .map(|i| file(&format!("src/m{i}.rs"), ""))
            .collect();
        assert_eq!(
            Project::validate(too_many).unwrap_err(),
            InvalidProject::TooManyFiles
        );

        let huge = vec![file("src/main.rs", &"x".repeat(limits::TOTAL_BYTES + 1))];
        assert_eq!(
            Project::validate(huge).unwrap_err(),
            InvalidProject::TooLarge
        );
    }

    #[test]
    fn rejects_crates_outside_the_allowlist() {
        let mut files = starter();
        files[2] = file(
            "Cargo.toml",
            "[dependencies]\nrand = \"0.10\"\nopenssl = \"0.10\"\n\n[dev-dependencies]\nproptest = \"1\"\n",
        );
        assert_eq!(
            Project::validate(files).unwrap_err(),
            InvalidProject::UnavailableCrates(vec!["openssl".into(), "proptest".into()])
        );
    }

    #[test]
    fn reports_invalid_manifests() {
        let mut files = starter();
        files[2] = file("Cargo.toml", "[dependencies\n");
        assert!(matches!(
            Project::validate(files).unwrap_err(),
            InvalidProject::BadManifest(_)
        ));
    }

    #[test]
    fn allowlist_matches_the_sandbox_manifest() {
        assert!(ALLOWED_CRATES.contains("serde") && ALLOWED_CRATES.contains("tokio"));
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

    #[test]
    fn the_daily_cap_takes_snapshots_up_to_and_including_it() {
        use limits::{DAILY_BYTES, within_daily_cap};
        assert!(within_daily_cap(0, 1));
        assert!(within_daily_cap(DAILY_BYTES - 10, 10));
        assert!(!within_daily_cap(DAILY_BYTES - 10, 11));
        assert!(!within_daily_cap(DAILY_BYTES, 1));
    }

    #[test]
    fn the_starter_is_a_valid_project() {
        assert!(Project::validate(super::starter()).is_ok());
    }
}
