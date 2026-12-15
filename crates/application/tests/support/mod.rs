//! In-memory stand-ins for the ports, so the use cases are tested without a database, NATS or Docker.

#![allow(dead_code)]

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use codebox_application::Unavailable;
use codebox_application::projects::ports::{NewSnapshot, Sharers, Snapshots};
use codebox_application::runs::ports::{
    Container, EnqueueError, Pipe, Process, RunLog, RunQueue, Sandbox, Step,
};
use codebox_domain::projects::limits::Allowance;
use codebox_domain::{
    Channel, File, Project, RunEvent, RunId, RunRequest, SharedSnapshot, Snapshot, SnapshotId,
};
use futures::{Stream, StreamExt, stream};

pub fn files(main: &str) -> Vec<File> {
    vec![File {
        path: "src/main.rs".into(),
        content: main.into(),
    }]
}

pub fn snapshot(main: &str) -> Snapshot {
    Snapshot {
        channel: Channel::Stable,
        files: files(main),
    }
}

fn down() -> Unavailable {
    Unavailable::new(io::Error::other("down"))
}

// --- Projects ----------------------------------------------------------------------------------------------------

#[derive(Default)]
pub struct MemorySnapshots {
    pub stored: Mutex<Vec<NewSnapshot>>,
    /// Bytes stored before the test, within the daily window.
    pub stored_today: i64,
}

impl MemorySnapshots {
    fn shared(index: usize, new: &NewSnapshot) -> SharedSnapshot {
        SharedSnapshot {
            id: id(index),
            parent: new.parent.clone(),
            snapshot: new.snapshot.clone(),
        }
    }

    pub fn stored(&self) -> Vec<NewSnapshot> {
        self.stored.lock().unwrap().clone()
    }
}

pub fn id(index: usize) -> SnapshotId {
    SnapshotId::parse(&format!("{index:0>10}")).unwrap()
}

impl Snapshots for MemorySnapshots {
    async fn find(&self, id: &SnapshotId) -> Result<Option<SharedSnapshot>, Unavailable> {
        let stored = self.stored.lock().unwrap();
        Ok(stored
            .iter()
            .enumerate()
            .map(|(index, new)| Self::shared(index, new))
            .find(|shared| &shared.id == id))
    }

    async fn exists(&self, id: &SnapshotId) -> Result<bool, Unavailable> {
        Ok(self.find(id).await?.is_some())
    }

    async fn find_by_content(
        &self,
        snapshot: &Snapshot,
    ) -> Result<Option<SharedSnapshot>, Unavailable> {
        let stored = self.stored.lock().unwrap();
        Ok(stored
            .iter()
            .enumerate()
            .find(|(_, new)| new.snapshot.hash() == snapshot.hash())
            .map(|(index, new)| Self::shared(index, new)))
    }

    async fn bytes_stored_within(&self, _window: Duration) -> Result<i64, Unavailable> {
        let stored = self.stored.lock().unwrap();
        Ok(self.stored_today
            + stored
                .iter()
                .map(|new| new.snapshot.bytes() as i64)
                .sum::<i64>())
    }

    async fn insert(&self, new: NewSnapshot) -> Result<SharedSnapshot, Unavailable> {
        let mut stored = self.stored.lock().unwrap();
        stored.push(new.clone());
        Ok(Self::shared(stored.len() - 1, &new))
    }
}

pub struct MemorySharers {
    pub allowed: bool,
    pub counted: Mutex<Vec<IpAddr>>,
}

impl Default for MemorySharers {
    fn default() -> Self {
        Self {
            allowed: true,
            counted: Mutex::default(),
        }
    }
}

impl Sharers for MemorySharers {
    async fn allows(&self, _ip: IpAddr, _allowance: Allowance) -> Result<bool, Unavailable> {
        Ok(self.allowed)
    }

    async fn count(&self, ip: IpAddr, _allowance: Allowance) -> Result<(), Unavailable> {
        self.counted.lock().unwrap().push(ip);
        Ok(())
    }

    fn fingerprint(&self, ip: IpAddr) -> String {
        self.fingerprint_of(ip)
    }
}

impl MemorySharers {
    pub fn fingerprint_of(&self, ip: IpAddr) -> String {
        format!("fingerprint of {ip}")
    }
}

// --- Runs --------------------------------------------------------------------------------------------------------

/// What [`MemoryRuns::enqueue`] answers.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Queue {
    #[default]
    Open,
    Full,
    Down,
}

/// The run queue and event log.
#[derive(Default)]
pub struct MemoryRuns {
    pub queue: Queue,
    pub queued: Mutex<Vec<RunRequest>>,
    pub log: Mutex<Vec<(RunId, RunEvent)>>,
    pub cancelled: Mutex<Vec<RunId>>,
}

impl MemoryRuns {
    pub fn events(&self, run: &RunId) -> Vec<RunEvent> {
        let log = self.log.lock().unwrap();
        log.iter()
            .filter(|(id, _)| id == run)
            .map(|(_, event)| event.clone())
            .collect()
    }
}

impl RunQueue for MemoryRuns {
    async fn enqueue(&self, request: &RunRequest) -> Result<(), EnqueueError> {
        match self.queue {
            Queue::Open => {
                self.queued.lock().unwrap().push(request.clone());
                Ok(())
            }
            Queue::Full => Err(EnqueueError::Full),
            Queue::Down => Err(EnqueueError::Unavailable(down())),
        }
    }

    async fn cancel(&self, run: &RunId) -> Result<(), Unavailable> {
        self.cancelled.lock().unwrap().push(run.clone());
        Ok(())
    }
}

impl RunLog for MemoryRuns {
    async fn publish(&self, run: &RunId, event: &RunEvent) -> Result<(), Unavailable> {
        self.log.lock().unwrap().push((run.clone(), event.clone()));
        Ok(())
    }

    async fn exists(&self, run: &RunId) -> bool {
        !self.events(run).is_empty()
    }

    /// The events logged so far, then silence: like a log nobody writes to any more.
    async fn follow(
        &self,
        run: &RunId,
        after: Option<u64>,
    ) -> Result<
        impl Stream<Item = Result<(u64, RunEvent), Unavailable>> + Send + 'static,
        Unavailable,
    > {
        let events: Vec<_> = (1..)
            .zip(self.events(run))
            .filter(|(sequence, _)| after.is_none_or(|after| *sequence > after))
            .map(Ok)
            .collect();
        Ok(stream::iter(events).chain(stream::pending()))
    }
}

// --- Sandbox -----------------------------------------------------------------------------------------------------

/// How a step ends in a [`FakeSandbox`].
#[derive(Clone)]
pub enum Outcome {
    Exits {
        code: i32,
        stdout: &'static str,
    },
    /// Runs until it's killed.
    Hangs,
}

/// A sandbox whose steps end as scripted. Steps not scripted exit 0 silently.
#[derive(Default)]
pub struct FakeSandbox {
    pub refuses: bool,
    pub extract: Option<Outcome>,
    pub steps: HashMap<Step, Outcome>,
    /// What the container holds after `Format`.
    pub formatted: HashMap<String, String>,
    pub ran: Mutex<Vec<Step>>,
    pub killed: AtomicBool,
    pub started: AtomicUsize,
}

impl Sandbox for &FakeSandbox {
    type Container = Self;

    async fn start(&self, _channel: Channel) -> Result<Self, Unavailable> {
        if self.refuses {
            return Err(down());
        }
        self.started.fetch_add(1, Ordering::SeqCst);
        Ok(*self)
    }
}

impl Container for &FakeSandbox {
    type Process = FakeProcess;

    fn extract(&self, _project: &Project) -> io::Result<FakeProcess> {
        Ok(FakeProcess::new(self.extract.clone()))
    }

    fn exec(&self, step: Step) -> io::Result<FakeProcess> {
        self.ran.lock().unwrap().push(step);
        Ok(FakeProcess::new(self.steps.get(&step).cloned()))
    }

    async fn export(&self) -> Result<HashMap<String, String>, Unavailable> {
        Ok(self.formatted.clone())
    }

    async fn kill(&self) {
        self.killed.store(true, Ordering::SeqCst);
    }
}

pub struct FakeProcess {
    outcome: Outcome,
}

impl FakeProcess {
    fn new(outcome: Option<Outcome>) -> Self {
        Self {
            outcome: outcome.unwrap_or(Outcome::Exits {
                code: 0,
                stdout: "",
            }),
        }
    }
}

impl Process for FakeProcess {
    fn output(&mut self) -> (Pipe, Pipe) {
        let stdout = match self.outcome {
            Outcome::Exits { stdout, .. } => stdout,
            Outcome::Hangs => "",
        };
        (Box::new(stdout.as_bytes()), Box::new(&b""[..]))
    }

    async fn wait(&mut self) -> io::Result<Option<i32>> {
        match self.outcome {
            Outcome::Exits { code, .. } => Ok(Some(code)),
            Outcome::Hangs => std::future::pending().await,
        }
    }

    async fn kill(&mut self) {}
}
