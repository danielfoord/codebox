use std::collections::HashMap;
use std::io;
use std::process::Stdio;
use std::time::Duration;

use codebox_application::Unavailable;
use codebox_application::runs::ports::{Container, Pipe, Process, Sandbox, Step};
use codebox_domain::runs::limits::EXTRACT;
use codebox_domain::{Channel, Project};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::time::Instant;

use crate::setup::GVISOR_RUNTIME;

/// The most a formatted `src/` may weigh as a tar stream: the project limit, room for rustfmt to grow the sources, and
/// tar's per-file headers.
const EXPORT_BYTES: u64 = 1024 * 1024;

/// The arguments `sandbox-stage` (sandbox/stage.sh) takes for each step, and for copying the sources in and out.
fn stage_arg(step: Step) -> &'static str {
    match step {
        Step::Build => "build",
        Step::Run => "run",
        Step::TestBuild => "test-build",
        Step::Test => "test",
        Step::Clippy => "clippy",
        Step::Format => "format",
    }
}
const EXTRACT_ARG: &str = "extract";
const EXPORT_ARG: &str = "export";

#[derive(Debug, thiserror::Error)]
enum StartError {
    #[error("docker could not be run")]
    Docker(#[from] std::io::Error),
    #[error("docker refused to start the job container: {stderr}")]
    Refused { stderr: String },
}

/// The label on every container a runner starts, set to the runner's name: how it finds its own again,
/// including those an earlier run of it left behind.
pub const OWNER_LABEL: &str = "codebox.runner";

/// How long [`DockerSandbox::remove_all`] waits for removals, and how often it checks. Well inside the grace
/// period docker gives a stopping runner.
const REMOVE_DEADLINE: Duration = Duration::from_secs(20);
const REMOVE_RETRY: Duration = Duration::from_millis(250);

const JOB_CONTAINER_PREFIX: &str = "codebox-job";
const JOB_MEMORY: &str = "1g";

#[derive(Debug, Clone)]
pub struct DockerSandbox {
    pub image: String,
    /// Container runtime: `runsc` (gVisor) in production, `runc` only where gVisor isn't available.
    pub runtime: String,
    /// The runner's name, on its containers as [`OWNER_LABEL`]. Runners sharing a Docker daemon need
    /// different names, or each would remove the other's containers.
    pub owner: String,
}

impl DockerSandbox {
    /// Starts an idle job container for `channel`. Steps then run inside it, and inherit the channel from its
    /// environment.
    async fn start_container(&self, channel: Channel) -> Result<DockerContainer, StartError> {
        let container = DockerContainer {
            name: format!("{JOB_CONTAINER_PREFIX}-{}", uuid::Uuid::new_v4()),
        };
        let mut command = Command::new("docker");
        command
            .args(["run", "--detach", "--rm", "--name", &container.name])
            .args(["--label", &format!("{OWNER_LABEL}={}", self.owner)])
            .args(["--runtime", &self.runtime])
            .args(["--network", "none"])
            .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
            .args([
                "--memory",
                JOB_MEMORY,
                "--memory-swap",
                JOB_MEMORY,
                "--cpus",
                "1",
            ])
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

    /// Removes every container this runner started and waits until they're gone, returning how many
    /// there were. Dropping a [`DockerContainer`] removes it in the background, which a stopping runner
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
pub struct DockerContainer {
    name: String,
}

impl DockerContainer {
    /// Spawns `sandbox-stage <arg>` inside the container, with piped stdout and stderr, and stdin piped too when
    /// `with_stdin`.
    fn stage(&self, arg: &str, with_stdin: bool) -> io::Result<Child> {
        let mut command = Command::new("docker");
        command.arg("exec");
        if with_stdin {
            command.arg("--interactive");
        }
        command
            .args([&self.name, "sandbox-stage", arg])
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

    /// Reads `src/` back out of the container as a tar stream.
    async fn export_tar(&self) -> Result<Vec<u8>, ExportError> {
        let mut child = self.stage(EXPORT_ARG, false)?;
        let mut stdout = child.stdout.take().expect("piped").take(EXPORT_BYTES + 1);
        let mut archive = Vec::new();
        let read = async {
            stdout.read_to_end(&mut archive).await?;
            child.wait().await
        };
        let status = tokio::time::timeout(EXTRACT, read)
            .await
            .map_err(|_| ExportError::TimedOut)??;
        if !status.success() {
            return Err(ExportError::Exited(status));
        }
        if archive.len() as u64 > EXPORT_BYTES {
            return Err(ExportError::TooLarge);
        }
        Ok(archive)
    }
}

/// Why the sources couldn't be read back out of the container.
#[derive(Debug, thiserror::Error)]
enum ExportError {
    #[error("reading the sources failed")]
    Io(#[from] io::Error),
    #[error("reading the sources took longer than {EXTRACT:?}")]
    TimedOut,
    #[error("the export step exited with {0}")]
    Exited(std::process::ExitStatus),
    #[error("the sources are larger than {EXPORT_BYTES} bytes")]
    TooLarge,
}

impl Sandbox for DockerSandbox {
    type Container = DockerContainer;

    async fn start(&self, channel: Channel) -> Result<DockerContainer, Unavailable> {
        self.start_container(channel)
            .await
            .map_err(Unavailable::new)
    }
}

impl Container for DockerContainer {
    type Process = DockerProcess;

    fn extract(&self, project: &Project) -> io::Result<DockerProcess> {
        let mut child = self.stage(EXTRACT_ARG, true)?;
        let input = source_tar(project);
        let mut pipe = child.stdin.take().expect("piped");
        // Dropping the pipe afterwards closes stdin, which ends the tar stream.
        tokio::spawn(async move {
            let _ = pipe.write_all(&input).await;
        });
        Ok(DockerProcess(child))
    }

    fn exec(&self, step: Step) -> io::Result<DockerProcess> {
        self.stage(stage_arg(step), false).map(DockerProcess)
    }

    async fn export(&self) -> Result<HashMap<String, String>, Unavailable> {
        let archive = self.export_tar().await.map_err(Unavailable::new)?;
        read_sources(&archive).map_err(Unavailable::new)
    }

    /// Kills the container's processes now (SIGKILL), which ends any step running in it. Removing the container is
    /// left to `Drop`: deleting its writable layer (a copy of `target/`) can take seconds on a slow disk, and nothing
    /// should wait for that.
    async fn kill(&self) {
        let _ = Command::new("docker")
            .args(["kill", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
}

/// A step's `docker exec` client.
pub struct DockerProcess(Child);

impl Process for DockerProcess {
    fn output(&mut self) -> (Pipe, Pipe) {
        let stdout = self.0.stdout.take().expect("piped, and taken once");
        let stderr = self.0.stderr.take().expect("piped, and taken once");
        (Box::new(stdout), Box::new(stderr))
    }

    async fn wait(&mut self) -> io::Result<Option<i32>> {
        Ok(self.0.wait().await?.code())
    }

    async fn kill(&mut self) {
        let _ = self.0.kill().await;
    }
}

impl Drop for DockerContainer {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["rm", "--force", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// The project's `src/` tree as a tar archive, with paths relative to `src/`.
fn source_tar(project: &Project) -> Vec<u8> {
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
fn read_sources(archive: &[u8]) -> io::Result<HashMap<String, String>> {
    let mut sources = HashMap::new();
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
    use codebox_domain::File;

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
