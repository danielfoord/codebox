use std::collections::BTreeSet;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

pub const MAX_FILES: usize = 50;
pub const MAX_TOTAL_BYTES: usize = 256 * 1024;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Build,
    Run,
    Test,
    /// `cargo clippy`: lints only, nothing runs.
    Clippy,
    /// `cargo fmt`: the formatted sources come back in a `Formatted` event.
    Format,
}

impl Mode {
    pub fn as_arg(self) -> &'static str {
        match self {
            Mode::Build => "build",
            Mode::Run => "run",
            Mode::Test => "test",
            Mode::Clippy => "clippy",
            Mode::Format => "format",
        }
    }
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
    #[error("a project can hold at most {MAX_FILES} files")]
    TooManyFiles,
    #[error("a project can hold at most {} KiB of source", MAX_TOTAL_BYTES / 1024)]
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
        if files.len() > MAX_FILES {
            return Err(InvalidProject::TooManyFiles);
        }
        if files.iter().map(|file| file.content.len()).sum::<usize>() > MAX_TOTAL_BYTES {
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

        let too_many = (0..=MAX_FILES)
            .map(|i| file(&format!("src/m{i}.rs"), ""))
            .collect();
        assert_eq!(
            Project::validate(too_many).unwrap_err(),
            InvalidProject::TooManyFiles
        );

        let huge = vec![file("src/main.rs", &"x".repeat(MAX_TOTAL_BYTES + 1))];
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
}
