use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::time::Duration;

use codebox_domain::runs::limits::{BUILD, EXTRACT, FORMAT, OUTPUT_BYTES, RUN};
use codebox_domain::{File, Mode, OutputStream, Project, RunEvent, RunFailure, RunRequest, Stage};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};

use super::ports::{Container, Process, Sandbox, Step};

/// How long the client of a killed step gets to notice, before it's killed too.
const KILL_GRACE: Duration = Duration::from_secs(1);

/// Runs the request to completion in a sandbox, sending `Stage`, `Output` and `Formatted` events as it goes, and
/// returns the final event (`Exited` or `Failed`) for the caller to send. Resolving `cancel` stops the run.
pub async fn execute(
    sandbox: &impl Sandbox,
    request: RunRequest,
    events: mpsc::Sender<RunEvent>,
    cancel: impl Future<Output = ()>,
) -> RunEvent {
    // Web validates before queueing; the runner checks again rather than trust the queue.
    let project = match Project::validate(request.files) {
        Ok(project) => project,
        Err(invalid) => {
            tracing::warn!(%invalid, "rejecting a job whose project is invalid");
            return RunEvent::Failed {
                reason: RunFailure::InvalidJob,
            };
        }
    };
    let started = Instant::now();
    let container = match sandbox.start(request.channel).await {
        Ok(container) => container,
        Err(error) => {
            tracing::error!(?error, "sandbox failed to start");
            return RunEvent::Failed {
                reason: RunFailure::SandboxStart,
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
    let outcome = job.drive(&project, request.mode, started).await;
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

struct Job<'a, C, F> {
    container: &'a C,
    events: mpsc::Sender<RunEvent>,
    cancel: Pin<&'a mut F>,
    stdout: Budget,
    stderr: Budget,
}

impl<C: Container, F: Future<Output = ()>> Job<'_, C, F> {
    async fn drive(
        &mut self,
        project: &Project,
        mode: Mode,
        started: Instant,
    ) -> io::Result<RunEvent> {
        match self.stage(self.container.extract(project), EXTRACT).await? {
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

        self.enter(Stage::Building).await;
        let (build, run) = match mode {
            Mode::Clippy => {
                let end = self.step(Step::Clippy, BUILD).await?;
                return Ok(self.exited(Stage::Building, end, started));
            }
            Mode::Format => return self.format(project, started).await,
            Mode::Test => (Step::TestBuild, Step::Test),
            Mode::Build | Mode::Run => (Step::Build, Step::Run),
        };
        let end = self.step(build, BUILD).await?;
        if mode == Mode::Build || !end.succeeded() {
            return Ok(self.exited(Stage::Building, end, started));
        }

        self.enter(Stage::Running).await;
        let end = self.step(run, RUN).await?;
        Ok(self.exited(Stage::Running, end, started))
    }

    /// Runs rustfmt, then reads the sources back and sends the ones it changed.
    async fn format(&mut self, project: &Project, started: Instant) -> io::Result<RunEvent> {
        let end = self.step(Step::Format, FORMAT).await?;
        if !end.succeeded() {
            return Ok(self.exited(Stage::Building, end, started));
        }
        let formatted = match self.container.export().await {
            Ok(formatted) => formatted,
            Err(error) => {
                tracing::error!(?error, "reading formatted sources failed");
                return Ok(RunEvent::Failed {
                    reason: RunFailure::FormatUnreadable,
                });
            }
        };
        let files = changed_sources(project, &formatted);
        let _ = self.events.send(RunEvent::Formatted { files }).await;
        Ok(self.exited(Stage::Building, end, started))
    }

    async fn step(&mut self, step: Step, limit: Duration) -> io::Result<StageEnd> {
        self.stage(self.container.exec(step), limit).await
    }

    async fn stage(
        &mut self,
        process: io::Result<C::Process>,
        limit: Duration,
    ) -> io::Result<StageEnd> {
        let mut process = process?;
        let (stdout, stderr) = process.output();
        let stdout = tokio::spawn(pump(
            stdout,
            OutputStream::Stdout,
            self.stdout,
            self.events.clone(),
        ));
        let stderr = tokio::spawn(pump(
            stderr,
            OutputStream::Stderr,
            self.stderr,
            self.events.clone(),
        ));

        let end = tokio::select! {
            // Cancel first: a cancel that arrived while the container was starting wins over the stage.
            biased;
            () = &mut self.cancel => StageEnd::Cancelled,
            () = tokio::time::sleep(limit) => StageEnd::TimedOut,
            code = process.wait() => StageEnd::Exited(code?),
        };
        if !matches!(end, StageEnd::Exited(_)) {
            // Killing the container ends the stage. The process running it can still take seconds to notice (it may
            // wait for the container's cleanup), so don't wait on it for long: kill it too, which closes the output.
            self.container.kill().await;
            if tokio::time::timeout(KILL_GRACE, process.wait())
                .await
                .is_err()
            {
                process.kill().await;
            }
        }
        self.stdout = stdout.await.unwrap_or(self.stdout);
        self.stderr = stderr.await.unwrap_or(self.stderr);
        Ok(end)
    }

    async fn enter(&mut self, stage: Stage) {
        let _ = self.events.send(RunEvent::Stage { stage }).await;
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

/// The project's sources whose content differs in `formatted`. Paths the project didn't send are ignored: format mode
/// only ever rewrites existing files.
fn changed_sources(project: &Project, formatted: &HashMap<String, String>) -> Vec<File> {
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

/// Output is sent once this much is buffered...
const FLUSH_BYTES: usize = 4096;
/// ...or this long after the first unsent byte, whichever comes first.
const FLUSH_AFTER: Duration = Duration::from_millis(50);

/// How much of each stream a run has used so far, across all its stages.
#[derive(Debug, Default, Clone, Copy)]
struct Budget {
    used: usize,
    truncated: bool,
}

/// Forwards `reader` to `events` as `Output` events: batched, cut at UTF-8 character boundaries,
/// and capped by `budget`. Returns the updated budget once the reader is exhausted.
async fn pump(
    mut reader: impl AsyncRead + Unpin,
    stream: OutputStream,
    mut budget: Budget,
    events: mpsc::Sender<RunEvent>,
) -> Budget {
    let mut pending = Vec::new();
    let mut buffer = [0u8; 8192];
    let mut eof = false;

    while !eof {
        // Wait for output, then gather more for a moment so chatty programs don't produce one event per write.
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => eof = true,
            Ok(read) => pending.extend_from_slice(&buffer[..read]),
        }
        let deadline = Instant::now() + FLUSH_AFTER;
        while !eof && pending.len() < FLUSH_BYTES {
            match timeout_at(deadline, reader.read(&mut buffer)).await {
                Ok(Ok(0) | Err(_)) => eof = true,
                Ok(Ok(read)) => pending.extend_from_slice(&buffer[..read]),
                Err(_) => break,
            }
        }

        if budget.truncated {
            pending.clear();
            continue;
        }
        let room = OUTPUT_BYTES - budget.used;
        let over = pending.len() > room;
        if over {
            pending.truncate(room);
            budget.truncated = true;
        }
        let (text, kept) = take_utf8(&mut pending, eof || over);
        budget.used += kept;
        if over {
            pending.clear();
        }
        if !text.is_empty() {
            let _ = events.send(RunEvent::Output { stream, data: text }).await;
        }
    }
    budget
}

/// Takes the longest prefix of `pending` that is complete UTF-8, leaving a partial trailing character for
/// the next chunk (unless `last`). Invalid bytes become U+FFFD. Returns the text and the bytes consumed.
fn take_utf8(pending: &mut Vec<u8>, last: bool) -> (String, usize) {
    let complete = match std::str::from_utf8(pending) {
        Err(error) if error.error_len().is_none() && !last => error.valid_up_to(),
        _ => pending.len(),
    };
    let rest = pending.split_off(complete);
    let text = String::from_utf8_lossy(pending).into_owned();
    *pending = rest;
    (text, complete)
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;

    async fn collect(input: &[u8]) -> (String, usize, Budget) {
        let (tx, mut rx) = mpsc::channel(1024);
        let budget = pump(input, OutputStream::Stdout, Budget::default(), tx).await;
        let mut text = String::new();
        let mut events = 0;
        while let Ok(RunEvent::Output { data, .. }) = rx.try_recv() {
            text.push_str(&data);
            events += 1;
        }
        (text, events, budget)
    }

    #[tokio::test]
    async fn forwards_everything_under_the_limit() {
        let (text, _, budget) = collect(b"hello\nworld\n").await;
        assert_eq!(text, "hello\nworld\n");
        assert!(!budget.truncated);
        assert_eq!(budget.used, 12);
    }

    #[tokio::test]
    async fn caps_output_exactly_at_the_limit() {
        let input = vec![b'x'; OUTPUT_BYTES * 3];
        let (text, _, budget) = collect(&input).await;
        assert_eq!(text.len(), OUTPUT_BYTES);
        assert!(budget.truncated);
    }

    #[tokio::test]
    async fn the_budget_carries_across_stages() {
        let (tx, _rx) = mpsc::channel(1024);
        let first = pump(
            &vec![b'a'; OUTPUT_BYTES - 10][..],
            OutputStream::Stdout,
            Budget::default(),
            tx.clone(),
        )
        .await;
        let second = pump(&b"0123456789abcdef"[..], OutputStream::Stdout, first, tx).await;
        assert_eq!(second.used, OUTPUT_BYTES);
        assert!(second.truncated);
    }

    #[test]
    fn never_splits_a_character() {
        let mut pending = "héllo".as_bytes()[..2].to_vec(); // "h" plus the first byte of "é"
        assert_eq!(take_utf8(&mut pending, false), ("h".into(), 1));
        assert_eq!(pending.len(), 1);
        pending.extend_from_slice(&"héllo".as_bytes()[2..]);
        assert_eq!(take_utf8(&mut pending, false), ("éllo".into(), 5));
        assert!(pending.is_empty());

        let mut invalid = vec![b'a', 0xff, b'b'];
        assert_eq!(take_utf8(&mut invalid, false).0, "a\u{fffd}b");
    }

    #[tokio::test]
    async fn sends_output_as_it_arrives_rather_than_at_the_end() {
        let (mut writer, reader) = tokio::io::duplex(64);
        let (tx, mut rx) = mpsc::channel(16);
        let pumping = tokio::spawn(pump(reader, OutputStream::Stdout, Budget::default(), tx));

        writer.write_all(b"first\n").await.unwrap();
        let first = tokio::time::timeout(Duration::from_secs(1), rx.recv())
            .await
            .expect("first chunk sent early");
        assert_eq!(
            first,
            Some(RunEvent::Output {
                stream: OutputStream::Stdout,
                data: "first\n".into()
            })
        );

        writer.write_all(b"second\n").await.unwrap();
        drop(writer);
        pumping.await.unwrap();
        assert_eq!(
            rx.recv().await,
            Some(RunEvent::Output {
                stream: OutputStream::Stdout,
                data: "second\n".into()
            })
        );
    }

    #[tokio::test]
    async fn batches_rapid_small_writes() {
        let input: Vec<u8> = (0..1000).flat_map(|_| b"ab".to_vec()).collect();
        let (text, events, _) = collect(&input).await;
        assert_eq!(text.len(), 2000);
        assert_eq!(events, 1);
    }
}
