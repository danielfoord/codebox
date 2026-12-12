use std::future::Future;
use std::time::Duration;

use codebox_protocol::{Mode, OutputStream, Project, RunEvent, Stage};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::output::{Budget, pump};
use crate::sandbox::{Container, Sandbox, source_tar};

pub const EXTRACT_LIMIT: Duration = Duration::from_secs(10);
pub const BUILD_LIMIT: Duration = Duration::from_secs(45);
pub const RUN_LIMIT: Duration = Duration::from_secs(10);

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
    events: mpsc::Sender<RunEvent>,
    cancel: impl Future<Output = ()>,
) -> RunEvent {
    let started = Instant::now();
    let container = match sandbox.start().await {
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

        let (build, run) = match mode {
            Mode::Test => ("test-build", "test"),
            Mode::Build | Mode::Run => ("build", "run"),
        };
        let _ = self
            .events
            .send(RunEvent::Stage {
                stage: Stage::Building,
            })
            .await;
        let end = self.stage(build, None, BUILD_LIMIT).await?;
        if mode == Mode::Build || !end.succeeded() {
            return Ok(self.exited(Stage::Building, end, started));
        }

        let _ = self
            .events
            .send(RunEvent::Stage {
                stage: Stage::Running,
            })
            .await;
        let end = self.stage(run, None, RUN_LIMIT).await?;
        Ok(self.exited(Stage::Running, end, started))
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
