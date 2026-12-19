//! Executing a run, as a runner does: validating the request, driving the project through the sandbox's steps
//! within the limits, and publishing the run's events in order.

use std::future::Future;
use std::time::Duration;

use codebox_domain::run::limits::{
    BUILD as BUILD_LIMIT, EXTRACT as EXTRACT_LIMIT, FORMAT as FORMAT_LIMIT, RUN as RUN_LIMIT,
};
use codebox_domain::{
    Channel, File, Mode, OutputStream, Project, RunEvent, RunFailure, RunRequest, Stage,
};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::Instrument;
use tracing::field::Empty;

use crate::output::{Budget, pump};
use crate::ports::{Container, RunEvents, Sandbox, Step, StepProcess};

/// Events waiting to be published, per run: enough to absorb a burst of output.
const EVENT_BACKLOG: usize = 64;

/// Executes the run and publishes its events, ending with exactly one `Exited` or `Failed`, which it also
/// returns. Resolving `cancel` stops it. A request whose project is invalid fails without running: web validates
/// before queueing, so it means the two disagree.
pub async fn handle<S, E>(
    sandbox: &S,
    events: E,
    request: RunRequest,
    cancel: impl Future<Output = ()>,
) -> RunEvent
where
    S: Sandbox,
    E: RunEvents + Clone + 'static,
{
    let run = request.run_id.clone();
    // Events go out in the order they're sent: output from two streams and stage changes interleave.
    let (sender, mut receiver) = mpsc::channel::<RunEvent>(EVENT_BACKLOG);
    let publishing = tokio::spawn({
        let events = events.clone();
        let run = run.clone();
        async move {
            while let Some(event) = receiver.recv().await {
                if let Err(error) = events.publish(&run, &event).await {
                    tracing::warn!(%error, "publishing a run event failed");
                }
            }
        }
    });

    let last = match Project::validate(request.files) {
        Err(invalid) => {
            tracing::warn!(%invalid, "rejecting a run whose project is invalid");
            RunEvent::Failed {
                reason: RunFailure::InvalidJob,
            }
        }
        Ok(project) => {
            run_job(
                sandbox,
                &project,
                request.mode,
                request.channel,
                sender.clone(),
                cancel,
            )
            .await
        }
    };
    let _ = sender.send(last.clone()).await;
    drop(sender);
    let _ = publishing.await;
    last
}
/// The most a formatted `src/` may weigh as a tar stream: the project limit, room for rustfmt to grow
/// the sources, and tar's per-file headers.
const EXPORT_LIMIT: u64 = 1024 * 1024;

/// Why the formatted sources couldn't be read back out of the container.
#[derive(Debug, thiserror::Error)]
enum ExportError {
    #[error("reading the sources failed")]
    Io(#[from] std::io::Error),
    #[error("reading the sources took longer than {EXTRACT_LIMIT:?}")]
    TimedOut,
    #[error("the export step exited with {0:?}")]
    Exited(Option<i32>),
    #[error("the sources are larger than {EXPORT_LIMIT} bytes")]
    TooLarge,
}

enum StageEnd {
    Exited(Option<i32>),
    TimedOut,
    Cancelled,
    /// Killed for going past the job's memory limit.
    OutOfMemory,
}

impl StageEnd {
    fn succeeded(&self) -> bool {
        matches!(self, StageEnd::Exited(Some(0)))
    }

    /// How the stage ended, as its span records it.
    fn name(&self) -> &'static str {
        match self {
            StageEnd::Exited(_) => "exited",
            StageEnd::TimedOut => "timed_out",
            StageEnd::Cancelled => "cancelled",
            StageEnd::OutOfMemory => "out_of_memory",
        }
    }
}

/// Runs one job to completion, sending `Stage` and `Output` events as it goes, and returns the final
/// event (`Exited` or `Failed`) for the caller to send. Resolving `cancel` stops the job.
pub async fn run_job<S: Sandbox>(
    sandbox: &S,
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
                reason: RunFailure::SandboxStart,
            };
        }
    };
    let mut job = Job {
        sandbox,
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
            reason: RunFailure::SandboxCrashed,
        }
    })
}

struct Job<'a, S: Sandbox, C: Future<Output = ()>> {
    sandbox: &'a S,
    container: &'a S::Container,
    events: mpsc::Sender<RunEvent>,
    cancel: std::pin::Pin<&'a mut C>,
    stdout: Budget,
    stderr: Budget,
}

impl<S: Sandbox, C: Future<Output = ()>> Job<'_, S, C> {
    async fn drive(
        &mut self,
        project: &Project,
        mode: Mode,
        started: Instant,
    ) -> std::io::Result<RunEvent> {
        match self
            .stage(
                Step::Extract,
                Some(self.sandbox.pack(project)),
                EXTRACT_LIMIT,
            )
            .await?
        {
            end if end.succeeded() => {}
            StageEnd::Cancelled => {
                return Ok(self.exited(Stage::Building, StageEnd::Cancelled, started));
            }
            _ => {
                return Ok(RunEvent::Failed {
                    reason: RunFailure::Unpack,
                });
            }
        }

        enter(&self.events, Stage::Building).await;
        let (build, run) = match mode {
            Mode::Clippy => {
                let end = self.stage(Step::Clippy, None, BUILD_LIMIT).await?;
                return Ok(self.exited(Stage::Building, end, started));
            }
            Mode::Format => return self.format(project, started).await,
            Mode::Test => (Step::TestBuild, Step::Test),
            Mode::Build | Mode::Run => (Step::Build, Step::Run),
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
        let end = self.stage(Step::Format, None, FORMAT_LIMIT).await?;
        if !end.succeeded() {
            return Ok(self.exited(Stage::Building, end, started));
        }
        let archive = match export(self.container).await {
            Ok(archive) => archive,
            Err(error) => {
                tracing::error!(%error, "reading formatted sources failed");
                return Ok(RunEvent::Failed {
                    reason: RunFailure::FormatUnreadable,
                });
            }
        };
        let files = changed_sources(project, &self.sandbox.unpack(&archive)?);
        let _ = self.events.send(RunEvent::Formatted { files }).await;
        Ok(self.exited(Stage::Building, end, started))
    }

    /// Runs one step in the container, in a `stage` span that records how it ended.
    async fn stage(
        &mut self,
        step: Step,
        stdin: Option<Vec<u8>>,
        limit: Duration,
    ) -> std::io::Result<StageEnd> {
        // Named by step in the trace (`otel.name`), so a run's stages read apart at a glance.
        let span = tracing::info_span!(
            "stage",
            otel.name = format!("stage {step:?}"),
            ?step,
            end = Empty,
            code = Empty
        );
        let end = self
            .run_stage(step, stdin, limit)
            .instrument(span.clone())
            .await;
        if let Ok(end) = &end {
            span.record("end", end.name());
            if let StageEnd::Exited(Some(code)) = end {
                span.record("code", code);
            }
        }
        end
    }

    async fn run_stage(
        &mut self,
        step: Step,
        stdin: Option<Vec<u8>>,
        limit: Duration,
    ) -> std::io::Result<StageEnd> {
        let mut child = self.container.exec(step, stdin.is_some())?;
        if let (Some(input), Some(mut pipe)) = (stdin, child.take_stdin()) {
            // Dropping the pipe afterwards closes stdin, which ends the tar stream.
            tokio::spawn(async move {
                let _ = pipe.write_all(&input).await;
            });
        }
        let stdout = tokio::spawn(pump(
            child.take_stdout().expect("piped"),
            OutputStream::Stdout,
            self.stdout,
            self.events.clone(),
        ));
        let stderr = tokio::spawn(pump(
            child.take_stderr().expect("piped"),
            OutputStream::Stderr,
            self.stderr,
            self.events.clone(),
        ));

        let end = tokio::select! {
            // Cancel first: a cancel that arrived while the container was starting wins over the stage.
            biased;
            () = &mut self.cancel => StageEnd::Cancelled,
            () = tokio::time::sleep(limit) => StageEnd::TimedOut,
            code = child.wait() => StageEnd::Exited(code?),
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
        match end {
            StageEnd::Exited(code) if code != Some(0) && self.container.out_of_memory().await => {
                Ok(StageEnd::OutOfMemory)
            }
            end => Ok(end),
        }
    }

    fn exited(&self, stage: Stage, end: StageEnd, started: Instant) -> RunEvent {
        RunEvent::Exited {
            stage,
            code: match end {
                StageEnd::Exited(code) => code,
                StageEnd::TimedOut | StageEnd::Cancelled | StageEnd::OutOfMemory => None,
            },
            duration_ms: started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
            timed_out: matches!(end, StageEnd::TimedOut),
            cancelled: matches!(end, StageEnd::Cancelled),
            out_of_memory: matches!(end, StageEnd::OutOfMemory),
            truncated: self.stdout.truncated || self.stderr.truncated,
        }
    }
}

async fn enter(events: &mpsc::Sender<RunEvent>, stage: Stage) {
    let _ = events.send(RunEvent::Stage { stage }).await;
}

/// Reads the sources back out of the container, as [`Sandbox::unpack`] reads them.
async fn export(container: &impl Container) -> Result<Vec<u8>, ExportError> {
    use tokio::io::AsyncReadExt;
    let mut child = container.exec(Step::Export, false)?;
    let mut stdout = child.take_stdout().expect("piped").take(EXPORT_LIMIT + 1);
    let mut archive = Vec::new();
    let read = async {
        stdout.read_to_end(&mut archive).await?;
        child.wait().await
    };
    let code = tokio::time::timeout(EXTRACT_LIMIT, read)
        .await
        .map_err(|_| ExportError::TimedOut)??;
    if code != Some(0) {
        return Err(ExportError::Exited(code));
    }
    if archive.len() as u64 > EXPORT_LIMIT {
        return Err(ExportError::TooLarge);
    }
    Ok(archive)
}

/// The project's sources whose content differs in `formatted`. Paths the project didn't send are ignored:
/// format mode only ever rewrites existing files.
fn changed_sources(
    project: &Project,
    formatted: &std::collections::HashMap<String, String>,
) -> Vec<File> {
    project
        .sources()
        .iter()
        .filter_map(|file| {
            let content = formatted.get(&file.path)?;
            (*content != file.content).then(|| File {
                path: file.path.clone(),
                content: content.clone(),
            })
        })
        .collect()
}
