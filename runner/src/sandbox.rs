use std::process::Stdio;
use std::time::Duration;

use codebox_protocol::{Channel, Project};
use tokio::process::{Child, Command};
use tokio::time::Instant;

/// The gVisor container runtime: the only one that isolates user code from the host kernel.
pub const GVISOR_RUNTIME: &str = "runsc";

/// The steps `sandbox-stage` runs inside a job container (sandbox/stage.sh).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Unpacks the project's `src/` from a tar stream on stdin.
    Extract,
    Build,
    Run,
    TestBuild,
    Test,
    Clippy,
    Format,
    /// Writes `src/` to stdout as a tar stream.
    Export,
    /// rust-analyzer, speaking LSP on stdin and stdout, for an analyzer session.
    Analyzer,
}

impl Step {
    pub fn as_arg(self) -> &'static str {
        match self {
            Step::Extract => "extract",
            Step::Build => "build",
            Step::Run => "run",
            Step::TestBuild => "test-build",
            Step::Test => "test",
            Step::Clippy => "clippy",
            Step::Format => "format",
            Step::Export => "export",
            Step::Analyzer => "analyzer",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("docker could not be run")]
    Docker(#[from] std::io::Error),
    #[error("docker refused to start the job container: {stderr}")]
    Refused { stderr: String },
}

/// The label on every container a runner starts, set to the runner's name: how it finds its own again,
/// including those an earlier run of it left behind.
pub const OWNER_LABEL: &str = "codebox.runner";

/// How long [`Sandbox::remove_all`] waits for removals, and how often it checks. Well inside the grace
/// period docker gives a stopping runner.
const REMOVE_DEADLINE: Duration = Duration::from_secs(20);
const REMOVE_RETRY: Duration = Duration::from_millis(250);

const JOB_CONTAINER_PREFIX: &str = "codebox-job";
const ANALYZER_CONTAINER_PREFIX: &str = "codebox-analyzer";
const JOB_MEMORY: &str = "1g";
/// rust-analyzer's index of the allowlisted crates alone takes about 1.07 GB.
const ANALYZER_MEMORY: &str = "1536m";

#[derive(Debug, Clone)]
pub struct Sandbox {
    pub image: String,
    /// Container runtime: `runsc` (gVisor) in production, `runc` only where gVisor isn't available.
    pub runtime: String,
    /// The runner's name, on its containers as [`OWNER_LABEL`]. Runners sharing a Docker daemon need
    /// different names, or each would remove the other's containers.
    pub owner: String,
}

impl Sandbox {
    /// Starts an idle job container for `channel`. Stages then run inside it with [`Container::exec`],
    /// and inherit the channel from its environment.
    pub async fn start(&self, channel: Channel) -> Result<Container, StartError> {
        self.launch(JOB_CONTAINER_PREFIX, channel, JOB_MEMORY, None)
            .await
    }

    /// Starts an idle container for an analyzer session, which outlives any job: it stays up for
    /// `lifetime` (a backstop: the runner removes it when the session ends) and has room for
    /// rust-analyzer's index.
    pub async fn start_analyzer(
        &self,
        channel: Channel,
        lifetime: Duration,
    ) -> Result<Container, StartError> {
        self.launch(
            ANALYZER_CONTAINER_PREFIX,
            channel,
            ANALYZER_MEMORY,
            Some(lifetime),
        )
        .await
    }

    /// Removes every container this runner started and waits until they're gone, returning how many
    /// there were. Dropping a [`Container`] removes it in the background, which a stopping runner
    /// doesn't wait for: its processes die with it. So this runs on shutdown, and on startup for
    /// whatever a runner killed before it could clean up left behind.
    pub async fn remove_all(&self) -> Result<usize, CleanupError> {
        let found = self.containers().await?.len();
        let deadline = Instant::now() + REMOVE_DEADLINE;
        loop {
            let ids = self.containers().await?;
            if ids.is_empty() {
                return Ok(found);
            }
            if Instant::now() >= deadline {
                return Err(CleanupError::Remaining(ids.len()));
            }
            // Fails for a container whose removal a drop already started, or that is already gone, which
            // is the outcome wanted: the next listing is what counts.
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            let _ = docker(&[&["rm", "--force"], ids.as_slice()].concat()).await;
            tokio::time::sleep(REMOVE_RETRY).await;
        }
    }

    /// The ids of this runner's containers, running or not.
    async fn containers(&self) -> Result<Vec<String>, CleanupError> {
        let filter = format!("label={OWNER_LABEL}={}", self.owner);
        let listed = docker(&["ps", "--all", "--quiet", "--filter", &filter]).await?;
        Ok(listed.split_whitespace().map(str::to_owned).collect())
    }

    async fn launch(
        &self,
        prefix: &str,
        channel: Channel,
        memory: &str,
        lifetime: Option<Duration>,
    ) -> Result<Container, StartError> {
        let container = Container {
            name: format!("{prefix}-{}", uuid::Uuid::new_v4()),
        };
        let mut command = Command::new("docker");
        command
            .args(["run", "--detach", "--rm", "--name", &container.name])
            .args(["--label", &format!("{OWNER_LABEL}={}", self.owner)])
            .args(["--runtime", &self.runtime])
            .args(["--network", "none"])
            .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
            .args(["--memory", memory, "--memory-swap", memory, "--cpus", "1"])
            .args(["--ulimit", "fsize=104857600", "--ulimit", "nofile=1024"])
            .args(["--env", &format!("SANDBOX_CHANNEL={}", channel.as_arg())]);
        if self.runtime == GVISOR_RUNTIME {
            // gVisor applies cgroup limits to its own host process, not to the tasks inside the sandbox,
            // so --pids-limit doesn't bound them. Its kernel does enforce RLIMIT_NPROC, per sandbox.
            command.args(["--ulimit", "nproc=256"]);
        } else {
            // Under runc, RLIMIT_NPROC would count the sandbox user's processes across every job on the
            // host; the pids cgroup is per container.
            command.args(["--pids-limit", "256"]);
        }
        command.arg(&self.image);
        if let Some(lifetime) = lifetime {
            // In place of the image's short `sleep`.
            command.args(["sleep", &lifetime.as_secs().to_string()]);
        }
        let output = command.stdin(Stdio::null()).output().await?;
        if output.status.success() {
            Ok(container)
        } else {
            // Nothing to clean up: the container never started.
            std::mem::forget(container);
            Err(StartError::Refused {
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            })
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CleanupError {
    #[error("docker could not be run")]
    Docker(#[from] std::io::Error),
    #[error("docker failed: {stderr}")]
    Failed { stderr: String },
    #[error("{0} containers were still there after removing them")]
    Remaining(usize),
}

/// Runs a docker command to completion, returning its stdout.
async fn docker(args: &[&str]) -> Result<String, CleanupError> {
    let output = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(CleanupError::Failed {
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        })
    }
}

/// A running job container. Dropping it removes the container in the background, whatever state the job is in.
pub struct Container {
    name: String,
}

impl Container {
    /// Spawns `sandbox-stage <step>` inside the container, with piped stdout and stderr, and stdin
    /// piped too when `with_stdin`.
    pub fn exec(&self, step: Step, with_stdin: bool) -> std::io::Result<Child> {
        let mut command = Command::new("docker");
        command.arg("exec");
        if with_stdin {
            command.arg("--interactive");
        }
        command
            .args([&self.name, "sandbox-stage", step.as_arg()])
            .stdin(if with_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
    }

    /// Kills the container's processes now (SIGKILL), which ends any stage running in it. Removing the
    /// container is left to `Drop`: deleting its writable layer (a copy of `target/`) can take seconds on a
    /// slow disk, and nothing should wait for that.
    pub async fn kill(&self) {
        let _ = Command::new("docker")
            .args(["kill", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "--force", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// The project's `src/` tree as a tar archive, with paths relative to `src/`.
pub fn source_tar(project: &Project) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    for file in project.sources() {
        let mut header = tar::Header::new_gnu();
        header.set_size(file.content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        let relative = file
            .path
            .strip_prefix("src/")
            .expect("validated as a src/ path");
        archive
            .append_data(&mut header, relative, file.content.as_bytes())
            .expect("writing to a Vec cannot fail");
    }
    archive.into_inner().expect("writing to a Vec cannot fail")
}

/// Reads a tar of `src/` (as written by the `export` stage) into a map from `src/...` path to content.
/// Entries that aren't UTF-8 regular files are skipped.
pub fn read_sources(archive: &[u8]) -> std::io::Result<std::collections::HashMap<String, String>> {
    let mut sources = std::collections::HashMap::new();
    for entry in tar::Archive::new(archive).entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()?
            .to_string_lossy()
            .trim_start_matches("./")
            .to_owned();
        let mut content = String::new();
        if std::io::Read::read_to_string(&mut entry, &mut content).is_ok() {
            sources.insert(format!("src/{path}"), content);
        }
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use codebox_protocol::File;

    use super::*;

    #[test]
    fn archives_sources_relative_to_src() {
        let files = vec![
            File {
                path: "src/main.rs".into(),
                content: "mod util;\nfn main() {}\n".into(),
            },
            File {
                path: "src/util.rs".into(),
                content: String::new(),
            },
            File {
                path: "Cargo.toml".into(),
                content: "[dependencies]\n".into(),
            },
        ];
        let tar = source_tar(&Project::validate(files).unwrap());
        let mut archive = tar::Archive::new(tar.as_slice());
        let paths: Vec<String> = archive
            .entries()
            .unwrap()
            .map(|entry| entry.unwrap().path().unwrap().display().to_string())
            .collect();
        assert_eq!(paths, ["main.rs", "util.rs"]);
    }

    #[test]
    fn reads_sources_back_from_a_tar_of_src() {
        let files = vec![
            File {
                path: "src/main.rs".into(),
                content: "fn main() {}\n".into(),
            },
            File {
                path: "src/a/b.rs".into(),
                content: "pub fn b() {}\n".into(),
            },
        ];
        let tar = source_tar(&Project::validate(files).unwrap());
        let sources = read_sources(&tar).unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources["src/main.rs"], "fn main() {}\n");
        assert_eq!(sources["src/a/b.rs"], "pub fn b() {}\n");
    }
}
