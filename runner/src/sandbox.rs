use std::process::Stdio;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::project::{Mode, Project};

/// Bytes kept per stream; the rest is read and discarded so the job never blocks on a full pipe.
pub const OUTPUT_LIMIT: usize = 64 * 1024;
/// Outer bound for a whole job. The sandbox's own limits (45s build, 10s run) are tighter and exit 124.
const WALL_TIMEOUT: Duration = Duration::from_secs(70);
const TIMEOUT_EXIT: i32 = 124;

#[derive(Debug, Clone)]
pub struct Sandbox {
    pub image: String,
    /// Container runtime: `runsc` (gVisor) in production, `runc` where gVisor isn't available.
    pub runtime: String,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub truncated: bool,
    pub duration_ms: u64,
}

impl Sandbox {
    pub async fn run(&self, project: &Project, mode: Mode) -> std::io::Result<Outcome> {
        let started = Instant::now();
        let container = Container::named(format!("codebox-job-{}", uuid::Uuid::new_v4()));
        let mut child = self.command(&container.0, mode).spawn()?;

        let mut stdin = child.stdin.take().expect("stdin is piped");
        let source = project.source_tar();
        let feed = tokio::spawn(async move {
            // Dropping stdin afterwards closes it, which ends the tar stream inside the container.
            let _ = stdin.write_all(&source).await;
        });
        let stdout = tokio::spawn(read_capped(child.stdout.take().expect("stdout is piped")));
        let stderr = tokio::spawn(read_capped(child.stderr.take().expect("stderr is piped")));

        let status = match tokio::time::timeout(WALL_TIMEOUT, child.wait()).await {
            Ok(status) => Some(status?),
            Err(_) => None,
        };
        if status.is_some() {
            container.disarm();
        } else {
            drop(container);
            let _ = child.wait().await;
        }

        let _ = feed.await;
        let (stdout, stdout_truncated) = stdout.await.unwrap_or_default();
        let (stderr, stderr_truncated) = stderr.await.unwrap_or_default();
        let exit_code = status.and_then(|status| status.code());

        Ok(Outcome {
            stdout,
            stderr,
            exit_code,
            timed_out: status.is_none() || exit_code == Some(TIMEOUT_EXIT),
            truncated: stdout_truncated || stderr_truncated,
            duration_ms: started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
        })
    }

    fn command(&self, name: &str, mode: Mode) -> Command {
        let mut command = Command::new("docker");
        command
            .args(["run", "--rm", "--interactive", "--name", name])
            .args(["--runtime", &self.runtime])
            .args(["--network", "none"])
            .args(["--cap-drop", "ALL", "--security-opt", "no-new-privileges"])
            .args(["--memory", "1g", "--memory-swap", "1g", "--cpus", "1"])
            .args(["--pids-limit", "256"])
            .args(["--ulimit", "fsize=104857600", "--ulimit", "nofile=1024"])
            .arg(&self.image)
            .arg(mode.as_arg())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }
}

/// Kills the container when dropped while still armed, e.g. on timeout or when the request is abandoned.
struct Container(String);

impl Container {
    fn named(name: String) -> Self {
        Self(name)
    }

    fn disarm(self) {
        std::mem::forget(self);
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = std::process::Command::new("docker")
            .args(["kill", &self.0])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

async fn read_capped(mut reader: impl AsyncRead + Unpin) -> (String, bool) {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let room = OUTPUT_LIMIT.saturating_sub(kept.len());
                truncated |= read > room;
                kept.extend_from_slice(&buffer[..read.min(room)]);
            }
        }
    }
    (String::from_utf8_lossy(&kept).into_owned(), truncated)
}
