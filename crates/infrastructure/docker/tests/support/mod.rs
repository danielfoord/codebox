#![allow(dead_code)]

use std::time::Duration;

use codebox_docker::{DockerSandbox, OWNER_LABEL};
use codebox_domain::{File, OutputStream, RunEvent, Stage};

/// SANDBOX_IMAGE and RUNNER_RUNTIME select the image and runtime (default: codebox-sandbox:dev, runc).
/// Each gets an owner of its own, so a test only ever finds, kills or removes its own containers, never
/// those of the dev runner or another test.
pub fn sandbox() -> DockerSandbox {
    DockerSandbox {
        image: std::env::var("SANDBOX_IMAGE").unwrap_or_else(|_| "codebox-sandbox:dev".into()),
        runtime: std::env::var("RUNNER_RUNTIME").unwrap_or_else(|_| "runc".into()),
        owner: format!("test-{}", uuid::Uuid::new_v4()),
    }
}

/// How many containers `owner` has, running or not.
pub fn containers(owner: &str) -> usize {
    let listed = std::process::Command::new("docker")
        .args(["ps", "--all", "--quiet", "--filter"])
        .arg(format!("label={OWNER_LABEL}={owner}"))
        .output()
        .expect("docker runs");
    String::from_utf8_lossy(&listed.stdout)
        .split_whitespace()
        .count()
}

pub fn files(files: &[(&str, &str)]) -> Vec<File> {
    files
        .iter()
        .map(|(path, content)| File {
            path: (*path).into(),
            content: (*content).into(),
        })
        .collect()
}

/// Everything a run sent, with the time each event arrived.
pub struct Run {
    pub timeline: Vec<(Duration, RunEvent)>,
    pub finished_at: Duration,
    /// When the test asked for the run to be cancelled, if it did.
    pub cancelled_at: Option<Duration>,
}

pub struct Exit {
    pub stage: Stage,
    pub code: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub out_of_memory: bool,
    pub truncated: bool,
    pub duration_ms: u64,
}

impl Run {
    pub fn events(&self) -> impl Iterator<Item = &RunEvent> {
        self.timeline.iter().map(|(_, event)| event)
    }

    pub fn output(&self, which: OutputStream) -> String {
        self.events()
            .filter_map(|event| match event {
                RunEvent::Output { stream, data } if *stream == which => Some(data.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn stdout(&self) -> String {
        self.output(OutputStream::Stdout)
    }

    pub fn stderr(&self) -> String {
        self.output(OutputStream::Stderr)
    }

    /// When the run entered `stage`.
    pub fn stage_at(&self, stage: Stage) -> Option<Duration> {
        self.timeline
            .iter()
            .find(|(_, event)| *event == RunEvent::Stage { stage })
            .map(|(at, _)| *at)
    }

    /// The files a format run sent back, if it sent any.
    pub fn formatted(&self) -> Option<&[File]> {
        self.events().find_map(|event| match event {
            RunEvent::Formatted { files } => Some(files.as_slice()),
            _ => None,
        })
    }

    pub fn stages(&self) -> Vec<Stage> {
        self.events()
            .filter_map(|event| match event {
                RunEvent::Stage { stage } => Some(*stage),
                _ => None,
            })
            .collect()
    }

    pub fn exit(&self) -> Exit {
        match self.events().last() {
            Some(RunEvent::Exited {
                stage,
                code,
                duration_ms,
                timed_out,
                cancelled,
                out_of_memory,
                truncated,
            }) => Exit {
                stage: *stage,
                code: *code,
                timed_out: *timed_out,
                cancelled: *cancelled,
                out_of_memory: *out_of_memory,
                truncated: *truncated,
                duration_ms: *duration_ms,
            },
            other => panic!(
                "run didn't end with an exit: {other:?}\nstderr: {}",
                self.stderr()
            ),
        }
    }
}
