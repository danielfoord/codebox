#![allow(dead_code)]

use std::time::Duration;

use codebox_protocol::{File, OutputStream, RunEvent, Stage};
use codebox_runner::sandbox::Sandbox;

/// SANDBOX_IMAGE and RUNNER_RUNTIME select the image and runtime (default: codebox-sandbox:dev, runc).
pub fn sandbox() -> Sandbox {
    Sandbox {
        image: std::env::var("SANDBOX_IMAGE").unwrap_or_else(|_| "codebox-sandbox:dev".into()),
        runtime: std::env::var("RUNNER_RUNTIME").unwrap_or_else(|_| "runc".into()),
    }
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
                truncated,
            }) => Exit {
                stage: *stage,
                code: *code,
                timed_out: *timed_out,
                cancelled: *cancelled,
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
