//! The sandbox port on Docker: one container per run, under gVisor (`runsc`) in production.

use std::collections::HashMap;
use std::io;
use std::process::Stdio;
use std::time::Duration;

use codebox_application::ports::{self, PortError, Step};
use codebox_domain::run::limits::{FILE_BYTES, MEMORY_BYTES};
use codebox_domain::{Channel, Project};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::time::Instant;

/// The gVisor container runtime: the only one that isolates user code from the host kernel.
pub const GVISOR_RUNTIME: &str = "runsc";

/// The `sandbox-stage` argument (sandbox/stage.sh) that runs `step`.
fn stage_arg(step: Step) -> &'static str {
    match step {
        Step::Extract => "extract",
        Step::Build => "build",
        Step::Run => "run",
        Step::TestBuild => "test-build",
        Step::Test => "test",
        Step::Clippy => "clippy",
        Step::Format => "format",
        Step::Export => "export",
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("docker could not be run")]
    Docker(#[from] std::io::Error),
    #[error("docker refused to start the job container: {stderr}")]
    Refused { stderr: String },
}

/// Refusing to run user code outside gVisor without an opt-in.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error(
    "refusing to run user code with runtime `{runtime}`: only `{GVISOR_RUNTIME}` (gVisor) isolates it from the host \
     kernel. Set {ALLOW_INSECURE_RUNTIME}=true to allow it in local development."
)]
pub struct InsecureRuntime {
    pub runtime: String,
}

/// The environment variable that opts in to a runtime other than gVisor.
pub const ALLOW_INSECURE_RUNTIME: &str = "RUNNER_ALLOW_INSECURE_RUNTIME";

/// gVisor (`runsc`) is the isolation boundary. Any other runtime runs user code on the host kernel,
/// so it needs an explicit opt-in, meant for local development where gVisor isn't available.
pub fn ensure_isolated_runtime(runtime: &str, allow_insecure: bool) -> Result<(), InsecureRuntime> {
    if runtime == GVISOR_RUNTIME || allow_insecure {
        Ok(())
    } else {
        Err(InsecureRuntime {
            runtime: runtime.to_owned(),
        })
    }
}

/// The label on every container a runner starts, set to the runner's name: how it finds its own again,
/// including those an earlier run of it left behind.
pub const OWNER_LABEL: &str = "codebox.runner";

/// How long [`DockerSandbox::remove_all`] waits for removals, and how often it checks. Well inside the grace
/// period docker gives a stopping runner.
const REMOVE_DEADLINE: Duration = Duration::from_secs(20);
const REMOVE_RETRY: Duration = Duration::from_millis(250);

const JOB_CONTAINER_PREFIX: &str = "codebox-job";

#[derive(Debug, Clone)]
pub struct DockerSandbox {
    pub image: String,
    /// Container runtime: `runsc` (gVisor) in production, `runc` only where gVisor isn't available.
    pub runtime: String,
    /// The runner's name, on its containers as [`OWNER_LABEL`]. Runners sharing a Docker daemon need
    /// different names, or each would remove the other's containers.
    pub owner: String,
}

impl ports::Sandbox for DockerSandbox {
    type Container = Container;

    /// Stages inherit the channel from the container's environment.
    async fn start(&self, channel: Channel) -> Result<Container, PortError> {
        self.start_container(channel).await.map_err(PortError::new)
    }

    fn pack(&self, project: &Project) -> Vec<u8> {
        source_tar(project)
    }

    fn unpack(&self, archive: &[u8]) -> io::Result<HashMap<String, String>> {
        read_sources(archive)
    }
}

impl DockerSandbox {
    async fn start_container(&self, channel: Channel) -> Result<Container, StartError> {
        let container = Container {
            name: format!("{JOB_CONTAINER_PREFIX}-{}", uuid::Uuid::new_v4()),
        };
        let mut command = Command::new("docker");
        command
            // No --rm: a container that dies (under gVisor, going past its memory limit) stays until it's
            // dropped, so `out_of_memory` can still inspect it.
            .args(["run", "--detach", "--name", &container.name])
            .args(["--label", &format!("{OWNER_LABEL}={}", self.owner)])
            .args(["--runtime", &self.runtime])
            .args(["--network", "none"])
            .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
            .args(["--memory", &MEMORY_BYTES.to_string()])
            .args(["--memory-swap", &MEMORY_BYTES.to_string()])
            .args(["--cpus", "1"])
            .args(["--ulimit", &format!("fsize={FILE_BYTES}")])
            .args(["--ulimit", "nofile=1024"])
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

impl ports::Container for Container {
    type Process = StageProcess;

    /// Spawns `sandbox-stage <step>` inside the container.
    fn exec(&self, step: Step, with_stdin: bool) -> io::Result<StageProcess> {
        let mut command = Command::new("docker");
        command.arg("exec");
        if with_stdin {
            command.arg("--interactive");
        }
        command
            .args([&self.name, "sandbox-stage", stage_arg(step)])
            .stdin(if with_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map(StageProcess)
    }

    /// Kills the container's processes now (SIGKILL), which ends any stage running in it. Removing the
    /// container is left to `Drop`: deleting its writable layer (a copy of `target/`) can take seconds on a
    /// slow disk, and nothing should wait for that.
    async fn kill(&self) {
        let _ = Command::new("docker")
            .args(["kill", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }

    /// Docker marks the container when its memory cgroup kills anything in it, whether a process inside
    /// (runc) or the sandbox itself (gVisor).
    async fn out_of_memory(&self) -> bool {
        docker(&["inspect", "--format", "{{.State.OOMKilled}}", &self.name])
            .await
            .is_ok_and(|state| state.trim() == "true")
    }
}

/// `docker exec` running a stage: the client process, whose pipes are the stage's.
pub struct StageProcess(Child);

impl ports::StepProcess for StageProcess {
    type Stdin = ChildStdin;
    type Stdout = ChildStdout;
    type Stderr = ChildStderr;

    fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.0.stdin.take()
    }

    fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.0.stdout.take()
    }

    fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.0.stderr.take()
    }

    async fn wait(&mut self) -> io::Result<Option<i32>> {
        Ok(self.0.wait().await?.code())
    }

    async fn kill(&mut self) -> io::Result<()> {
        self.0.kill().await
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
    fn only_gvisor_is_allowed_without_opting_in() {
        assert!(ensure_isolated_runtime(GVISOR_RUNTIME, false).is_ok());
        let refused = ensure_isolated_runtime("runc", false).unwrap_err();
        assert_eq!(
            refused,
            InsecureRuntime {
                runtime: "runc".into()
            }
        );
        assert!(refused.to_string().contains(ALLOW_INSECURE_RUNTIME));
        assert!(ensure_isolated_runtime("runc", true).is_ok());
    }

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
