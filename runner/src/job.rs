use std::future::Future;
use std::time::Duration;

use codebox_protocol::{Channel, File, Mode, OutputStream, Project, RunEvent, Stage};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::output::{Budget, pump};
use crate::sandbox::{Container, Sandbox, read_sources, source_tar};

pub const EXTRACT_LIMIT: Duration = Duration::from_secs(10);
pub const BUILD_LIMIT: Duration = Duration::from_secs(45);
pub const RUN_LIMIT: Duration = Duration::from_secs(10);
pub const FORMAT_LIMIT: Duration = Duration::from_secs(10);
/// The most a formatted `src/` may weigh as a tar stream: the project limit, room for rustfmt to grow
/// the sources, and tar's per-file headers.
const EXPORT_LIMIT: u64 = 1024 * 1024;

enum StageEnd {
    Exited(Option<i32>),
    TimedOut,
    Cancelled,
}

impl StageEnd {
    fn succeeded(&self) -> bool {
        matches!(self, StageEnd::Exited(Some(0)))
    }
}

/// Runs one job to completion, sending `Stage` and `Output` events as it goes, and returns the final
/// event (`Exited` or `Failed`) for the caller to send. Resolving `cancel` stops the job.
pub async fn run_job(
    sandbox: &Sandbox,
    project: &Project,
    mode: Mode,
    channel: Channel,
    events: mpsc::Sender<RunEvent>,
    cancel: impl Future<Output = ()>,
) -> RunEvent {
    let started = Instant::now();
    let container = match sandbox.start(channel).await {
        Ok(container) => container,
        Err(error) => {
            tracing::error!(%error, "sandbox failed to start");
            return RunEvent::Failed {
                message: "the sandbox failed to start".into(),
            };
        }
    };
    let mut job = Job {
        container: &container,
        events,
        cancel: std::pin::pin!(cancel),
        stdout: Budget::default(),
        stderr: Budget::default(),
    };
    let outcome = job.drive(project, mode, started).await;
    // Removal happens in the background (Drop), so the final event isn't held up by it.
    drop(job);
    drop(container);
    outcome.unwrap_or_else(|error| {
        tracing::error!(%error, "job failed");
        RunEvent::Failed {
            message: "the sandbox failed while running the job".into(),
        }
    })
}

struct Job<'a, C: Future<Output = ()>> {
    container: &'a Container,
    events: mpsc::Sender<RunEvent>,
    cancel: std::pin::Pin<&'a mut C>,
    stdout: Budget,
    stderr: Budget,
}

impl<C: Future<Output = ()>> Job<'_, C> {
    async fn drive(
        &mut self,
        project: &Project,
        mode: Mode,
        started: Instant,
    ) -> std::io::Result<RunEvent> {
        match self
            .stage("extract", Some(source_tar(project)), EXTRACT_LIMIT)
            .await?
        {
            end if end.succeeded() => {}
            StageEnd::Cancelled => {
                return Ok(self.exited(Stage::Building, StageEnd::Cancelled, started));
            }
            _ => {
                return Ok(RunEvent::Failed {
                    message: "the project could not be unpacked in the sandbox".into(),
                });
            }
        }

        enter(&self.events, Stage::Building).await;
        let (build, run) = match mode {
            Mode::Clippy => {
                let end = self.stage("clippy", None, BUILD_LIMIT).await?;
                return Ok(self.exited(Stage::Building, end, started));
            }
            Mode::Format => return self.format(project, started).await,
            Mode::Test => ("test-build", "test"),
            Mode::Build | Mode::Run => ("build", "run"),
        };
        let end = self.stage(build, None, BUILD_LIMIT).await?;
        if mode == Mode::Build || !end.succeeded() {
            return Ok(self.exited(Stage::Building, end, started));
        }

        enter(&self.events, Stage::Running).await;
        let end = self.stage(run, None, RUN_LIMIT).await?;
        Ok(self.exited(Stage::Running, end, started))
    }

    /// Runs rustfmt, then reads the sources back and sends the ones it changed.
    async fn format(&mut self, project: &Project, started: Instant) -> std::io::Result<RunEvent> {
        let end = self.stage("format", None, FORMAT_LIMIT).await?;
        if !end.succeeded() {
            return Ok(self.exited(Stage::Building, end, started));
        }
        let archive = match export(self.container).await {
            Ok(archive) => archive,
            Err(error) => {
                tracing::error!(%error, "reading formatted sources failed");
                return Ok(RunEvent::Failed {
                    message: "the formatted sources could not be read back".into(),
                });
            }
        };
        let files = changed_sources(project, &archive)?;
        let _ = self.events.send(RunEvent::Formatted { files }).await;
        Ok(self.exited(Stage::Building, end, started))
    }

    async fn stage(
        &mut self,
        stage: &str,
        stdin: Option<Vec<u8>>,
        limit: Duration,
    ) -> std::io::Result<StageEnd> {
        let mut child = self.container.exec(stage, stdin.is_some())?;
        if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
            // Dropping the pipe afterwards closes stdin, which ends the tar stream.
            tokio::spawn(async move {
                let _ = pipe.write_all(&input).await;
            });
        }
        let stdout = tokio::spawn(pump(
            child.stdout.take().expect("piped"),
            OutputStream::Stdout,
            self.stdout,
            self.events.clone(),
        ));
        let stderr = tokio::spawn(pump(
            child.stderr.take().expect("piped"),
            OutputStream::Stderr,
            self.stderr,
            self.events.clone(),
        ));

        let end = tokio::select! {
            // Cancel first: a cancel that arrived while the container was starting wins over the stage.
            biased;
            () = &mut self.cancel => StageEnd::Cancelled,
            () = tokio::time::sleep(limit) => StageEnd::TimedOut,
            status = child.wait() => StageEnd::Exited(status?.code()),
        };
        if !matches!(end, StageEnd::Exited(_)) {
            // Killing the container ends the stage. The `docker exec` client can still take seconds to
            // notice (it may wait for the daemon's cleanup of the dead container), so don't wait on it for
            // long: kill the client too, which closes the output pipes.
            self.container.kill().await;
            if tokio::time::timeout(Duration::from_secs(1), child.wait())
                .await
                .is_err()
            {
                let _ = child.kill().await;
            }
        }
        self.stdout = stdout.await.unwrap_or(self.stdout);
        self.stderr = stderr.await.unwrap_or(self.stderr);
        Ok(end)
    }

    fn exited(&self, stage: Stage, end: StageEnd, started: Instant) -> RunEvent {
        RunEvent::Exited {
            stage,
            code: match end {
                StageEnd::Exited(code) => code,
                StageEnd::TimedOut | StageEnd::Cancelled => None,
            },
            duration_ms: started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
            timed_out: matches!(end, StageEnd::TimedOut),
            cancelled: matches!(end, StageEnd::Cancelled),
            truncated: self.stdout.truncated || self.stderr.truncated,
        }
    }
}

async fn enter(events: &mpsc::Sender<RunEvent>, stage: Stage) {
    let _ = events.send(RunEvent::Stage { stage }).await;
}

/// Reads `src/` back out of the container as a tar stream.
async fn export(container: &Container) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut child = container.exec("export", false)?;
    let mut stdout = child.stdout.take().expect("piped").take(EXPORT_LIMIT + 1);
    let mut archive = Vec::new();
    let read = async {
        stdout.read_to_end(&mut archive).await?;
        child.wait().await
    };
    let status = tokio::time::timeout(EXTRACT_LIMIT, read)
        .await
        .map_err(|_| std::io::Error::other("timed out"))??;
    if !status.success() {
        return Err(std::io::Error::other(format!(
            "export exited with {status}"
        )));
    }
    if archive.len() as u64 > EXPORT_LIMIT {
        return Err(std::io::Error::other("formatted sources are too large"));
    }
    Ok(archive)
}

/// The project's sources whose content differs in `archive` (a tar of `src/`). Paths the project didn't
/// send are ignored: format mode only ever rewrites existing files.
fn changed_sources(project: &Project, archive: &[u8]) -> std::io::Result<Vec<File>> {
    let formatted = read_sources(archive)?;
    Ok(project
        .sources()
        .iter()
        .filter_map(|file| {
            let content = formatted.get(&file.path)?;
            (*content != file.content).then(|| File {
                path: file.path.clone(),
                content: content.clone(),
            })
        })
        .collect())
}
