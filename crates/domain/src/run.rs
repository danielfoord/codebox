//! A run: what happens when a project is built, run, tested or formatted, as the runner reports it.

use serde::{Deserialize, Serialize};

use crate::project::{Channel, File, Mode};

crate::id::uuid_id! {
    /// A run's id: a lowercase UUID. It is unguessable, so it doubles as the capability to read the
    /// run's events, and it is safe to embed in a NATS subject.
    RunId
}

/// A request to run a project: what web queues and a runner executes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRequest {
    pub run_id: RunId,
    pub mode: Mode,
    /// Absent in requests queued before channels existed, which were all stable.
    #[serde(default)]
    pub channel: Channel,
    pub files: Vec<File>,
}

/// How long each stage of a run may take.
pub mod limits {
    use std::time::Duration;

    /// Unpacking the project into the sandbox, and reading formatted sources back out.
    pub const EXTRACT: Duration = Duration::from_secs(10);
    pub const BUILD: Duration = Duration::from_secs(45);
    pub const RUN: Duration = Duration::from_secs(10);
    pub const FORMAT: Duration = Duration::from_secs(10);
    /// Bytes of output kept per stream for a whole run; the rest is dropped and the run marked truncated.
    pub const OUTPUT_BYTES: usize = 64 * 1024;
    /// A job's memory, swap included. Past it the run ends, marked out of memory.
    pub const MEMORY_BYTES: u64 = 1024 * 1024 * 1024;
    /// The largest file a job can write. Past it, the write kills the program (`SIGXFSZ`).
    pub const FILE_BYTES: u64 = 100 * 1024 * 1024;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Building,
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// Why the platform couldn't finish a run: every reason a `Failed` event can carry. The browser words each
/// one for people (`failureMessages` in resources/js/lib/run.svelte.ts); the messages here are for logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum RunFailure {
    #[error("the sandbox failed to start")]
    SandboxStart,
    #[error("the sandbox failed while running the job")]
    SandboxCrashed,
    #[error("the project could not be unpacked in the sandbox")]
    Unpack,
    #[error("the formatted sources could not be read back")]
    FormatUnreadable,
    #[error("too many runs are waiting")]
    QueueFull,
    #[error("the run queue is unavailable")]
    QueueUnavailable,
    #[error("the run didn't report back in time")]
    NoReport,
    /// The runner rejected the job's project. Web validates before queueing, so this means the two disagree.
    #[error("the runner rejected the project")]
    InvalidJob,
}

/// One step in a run, published to the run's event subject in order. A run ends with exactly one
/// `Exited` (the user's code finished, failed, timed out or was cancelled) or `Failed` (the platform broke).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RunEvent {
    /// Published by web as soon as the job is in the queue.
    Queued,
    Stage {
        stage: Stage,
    },
    Output {
        stream: OutputStream,
        data: String,
    },
    /// Format mode: the sources rustfmt changed, with their new content. Sent before `Exited`.
    Formatted {
        files: Vec<File>,
    },
    Exited {
        /// The stage that ended the run.
        stage: Stage,
        /// None when the process was killed (timeout, cancel, out of memory).
        code: Option<i32>,
        duration_ms: u64,
        timed_out: bool,
        cancelled: bool,
        /// The job went past its memory limit (`limits::MEMORY_BYTES`).
        out_of_memory: bool,
        truncated: bool,
    },
    Failed {
        reason: RunFailure,
    },
}

impl RunEvent {
    pub fn is_final(&self) -> bool {
        matches!(self, RunEvent::Exited { .. } | RunEvent::Failed { .. })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::id::InvalidId;

    #[test]
    fn run_ids_must_be_canonical_uuids() {
        let id = RunId::generate();
        assert_eq!(id.as_str().parse::<RunId>().unwrap(), id);
        for bad in [
            "",
            "runs.*",
            "6F1C2B4E-0000-4000-8000-000000000000",
            "6f1c2b4e00004000800000000000000a",
            "x.y",
        ] {
            assert_eq!(bad.parse::<RunId>(), Err(InvalidId), "{bad}");
        }
    }

    #[test]
    fn requests_reject_invalid_run_ids_when_decoding() {
        let job = json!({ "run_id": "runs.>", "mode": "run", "files": [] });
        assert!(serde_json::from_value::<RunRequest>(job).is_err());
    }

    #[test]
    fn requests_round_trip() {
        let job = RunRequest {
            run_id: RunId::generate(),
            mode: Mode::Test,
            channel: Channel::Nightly,
            files: vec![File {
                path: "src/main.rs".into(),
                content: "fn main() {}".into(),
            }],
        };
        let decoded: RunRequest =
            serde_json::from_str(&serde_json::to_string(&job).unwrap()).unwrap();
        assert_eq!(decoded, job);
    }

    #[test]
    fn requests_without_a_channel_build_on_stable() {
        let job = json!({ "run_id": RunId::generate(), "mode": "run", "files": [] });
        let decoded: RunRequest = serde_json::from_value(job).unwrap();
        assert_eq!(decoded.channel, Channel::Stable);
    }

    #[test]
    fn events_have_a_stable_wire_format() {
        let cases = [
            (RunEvent::Queued, json!({ "type": "queued" })),
            (
                RunEvent::Stage {
                    stage: Stage::Building,
                },
                json!({ "type": "stage", "stage": "building" }),
            ),
            (
                RunEvent::Output {
                    stream: OutputStream::Stderr,
                    data: "warning\n".into(),
                },
                json!({ "type": "output", "stream": "stderr", "data": "warning\n" }),
            ),
            (
                RunEvent::Formatted {
                    files: vec![File {
                        path: "src/main.rs".into(),
                        content: "fn main() {}\n".into(),
                    }],
                },
                json!({ "type": "formatted", "files": [{ "path": "src/main.rs", "content": "fn main() {}\n" }] }),
            ),
            (
                RunEvent::Exited {
                    stage: Stage::Running,
                    code: Some(0),
                    duration_ms: 412,
                    timed_out: false,
                    cancelled: false,
                    out_of_memory: false,
                    truncated: false,
                },
                json!({ "type": "exited", "stage": "running", "code": 0, "duration_ms": 412,
                        "timed_out": false, "cancelled": false, "out_of_memory": false, "truncated": false }),
            ),
            (
                RunEvent::Failed {
                    reason: RunFailure::NoReport,
                },
                json!({ "type": "failed", "reason": "no_report" }),
            ),
        ];
        for (event, wire) in cases {
            assert_eq!(serde_json::to_value(&event).unwrap(), wire);
            assert_eq!(serde_json::from_value::<RunEvent>(wire).unwrap(), event);
        }
    }

    #[test]
    fn only_exited_and_failed_end_a_run() {
        assert!(!RunEvent::Queued.is_final());
        assert!(
            !RunEvent::Stage {
                stage: Stage::Running
            }
            .is_final()
        );
        assert!(
            RunEvent::Failed {
                reason: RunFailure::SandboxCrashed
            }
            .is_final()
        );
    }
}
