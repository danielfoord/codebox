//! What the use cases need from the outside world, as traits the infrastructure implements. The application
//! depends on these and on the domain only.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::time::Duration;

use codebox_domain::sharing::Allowance;
use codebox_domain::{
    Channel, Project, RunEvent, RunId, RunRequest, SharedSnapshot, Snapshot, SnapshotId,
};
use futures::Stream;
use tokio::io::{AsyncRead, AsyncWrite};

/// A failure outside the application: the database, NATS, docker. Carries the adapter's description, for logs.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct PortError(pub String);

impl PortError {
    pub fn new(error: impl std::fmt::Display) -> Self {
        Self(error.to_string())
    }
}

// --- Persistence -------------------------------------------------------------------------------------------

/// Starts units of work: the factory each use case that touches the database asks for one.
pub trait UnitOfWorkFactory: Send + Sync {
    type Unit: UnitOfWork;

    fn begin(&self) -> impl Future<Output = Result<Self::Unit, PortError>> + Send;
}

/// One transaction, and the repositories that work inside it. Use cases that write go through [`transact`], which
/// commits or rolls back; one dropped unfinished is rolled back too, eventually.
pub trait UnitOfWork: Send {
    type Projects<'unit>: ProjectRepository
    where
        Self: 'unit;

    fn projects(&mut self) -> Self::Projects<'_>;

    fn commit(self) -> impl Future<Output = Result<(), PortError>> + Send;

    fn rollback(self) -> impl Future<Output = Result<(), PortError>> + Send;
}

/// Runs `work` in a new unit of work, committing it when `work` returns `Ok` and rolling it back when it returns
/// `Err`, refusals included.
pub async fn transact<U, T, E>(
    units: &U,
    work: impl AsyncFnOnce(&mut U::Unit) -> Result<T, E>,
) -> Result<T, E>
where
    U: UnitOfWorkFactory,
    E: From<PortError>,
{
    let mut unit = units.begin().await?;
    match work(&mut unit).await {
        Ok(value) => {
            unit.commit().await?;
            Ok(value)
        }
        Err(error) => {
            unit.rollback().await?;
            Err(error)
        }
    }
}

/// Stored snapshots.
pub trait ProjectRepository: Send {
    fn find(
        &mut self,
        id: &SnapshotId,
    ) -> impl Future<Output = Result<Option<SharedSnapshot>, PortError>> + Send;

    fn exists(&mut self, id: &SnapshotId) -> impl Future<Output = Result<bool, PortError>> + Send;

    /// The stored snapshot with exactly this content ([`Snapshot::hash`]).
    fn find_by_content(
        &mut self,
        snapshot: &Snapshot,
    ) -> impl Future<Output = Result<Option<SharedSnapshot>, PortError>> + Send;

    /// The size of the snapshots stored within the last `window`.
    fn bytes_stored_within(
        &mut self,
        window: Duration,
    ) -> impl Future<Output = Result<i64, PortError>> + Send;

    /// Stores the snapshot under a new id, or returns the stored one with the same content (a share that raced
    /// this one after it checked).
    fn add(
        &mut self,
        new: NewSnapshot,
    ) -> impl Future<Output = Result<SharedSnapshot, PortError>> + Send;
}

/// A snapshot to store.
pub struct NewSnapshot {
    pub parent: Option<SnapshotId>,
    pub snapshot: Snapshot,
    /// Who shared it, from [`Addresses::fingerprint`].
    pub sharer: String,
}

// --- Visitors ------------------------------------------------------------------------------------------------

/// Counts what each address does, against an [`Allowance`].
pub trait RateLimits: Send + Sync {
    /// Whether `ip` may do `action` again.
    fn allows(
        &self,
        action: &str,
        ip: IpAddr,
        allowance: Allowance,
    ) -> impl Future<Output = Result<bool, PortError>> + Send;

    /// Counts `action` done by `ip`.
    fn count(
        &self,
        action: &str,
        ip: IpAddr,
        allowance: Allowance,
    ) -> impl Future<Output = Result<(), PortError>> + Send;
}

/// Identifies an address without revealing it.
pub trait Addresses: Send + Sync {
    /// The same for the same address, and not reversible to it.
    fn fingerprint(&self, ip: IpAddr) -> String;
}

// --- Runs ----------------------------------------------------------------------------------------------------

/// The queue runners take runs from.
pub trait RunQueue: Send + Sync {
    fn enqueue(
        &self,
        request: &RunRequest,
    ) -> impl Future<Output = Result<(), EnqueueError>> + Send;
}

#[derive(Debug, thiserror::Error)]
pub enum EnqueueError {
    #[error("the run queue is full")]
    Full,
    #[error("the run queue is unavailable: {0}")]
    Unavailable(PortError),
}

/// Each run's events, in order, replayable for a while.
pub trait RunEvents: Send + Sync {
    fn publish(
        &self,
        run: &RunId,
        event: &RunEvent,
    ) -> impl Future<Output = Result<(), PortError>> + Send;

    /// Whether the run has events left: false for unknown runs and runs whose events expired.
    fn exists(&self, run: &RunId) -> impl Future<Output = bool> + Send;

    /// The run's events with their sequence numbers, from the start or from just after `after`. The stream
    /// doesn't end on its own: a follower stops after the final event.
    fn follow(
        &self,
        run: &RunId,
        after: Option<u64>,
    ) -> impl Future<
        Output = Result<
            impl Stream<Item = Result<(u64, RunEvent), PortError>> + Send + 'static,
            PortError,
        >,
    > + Send;
}

/// Asking the runner holding a run to stop it.
pub trait RunCancellation: Send + Sync {
    fn request(&self, run: &RunId) -> impl Future<Output = Result<(), PortError>> + Send;
}

// --- Sandbox -------------------------------------------------------------------------------------------------

/// The steps a sandbox container runs a project through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Unpacks the project's sources (from [`Sandbox::pack`]) on stdin.
    Extract,
    Build,
    Run,
    TestBuild,
    Test,
    Clippy,
    Format,
    /// Writes the sources to stdout, for [`Sandbox::unpack`].
    Export,
}

/// Where untrusted code runs.
pub trait Sandbox: Send + Sync {
    type Container: Container;

    /// Starts an idle container for `channel`; steps then run inside it.
    fn start(
        &self,
        channel: Channel,
    ) -> impl Future<Output = Result<Self::Container, PortError>> + Send;

    /// The project's sources as the `Extract` step reads them.
    fn pack(&self, project: &Project) -> Vec<u8>;

    /// The sources the `Export` step wrote, by path.
    fn unpack(&self, archive: &[u8]) -> io::Result<HashMap<String, String>>;
}

/// A running sandbox container. Dropping it removes the container.
pub trait Container: Send + Sync {
    type Process: StepProcess;

    /// Starts `step`, with stdout and stderr piped, and stdin too when `with_stdin`.
    fn exec(&self, step: Step, with_stdin: bool) -> io::Result<Self::Process>;

    /// Kills everything running in the container now.
    fn kill(&self) -> impl Future<Output = ()> + Send;

    /// Whether going past its memory limit has killed anything in the container. Under gVisor the limit
    /// applies to the whole sandbox, so this can be the container itself.
    fn out_of_memory(&self) -> impl Future<Output = bool> + Send;
}

/// A step running in a container.
pub trait StepProcess: Send {
    type Stdin: AsyncWrite + Send + Unpin + 'static;
    type Stdout: AsyncRead + Send + Unpin + 'static;
    type Stderr: AsyncRead + Send + Unpin + 'static;

    fn take_stdin(&mut self) -> Option<Self::Stdin>;
    fn take_stdout(&mut self) -> Option<Self::Stdout>;
    fn take_stderr(&mut self) -> Option<Self::Stderr>;

    /// Waits for the step to end: its exit code, or `None` when it was killed.
    fn wait(&mut self) -> impl Future<Output = io::Result<Option<i32>>> + Send;

    /// Kills the step's client process, closing its pipes.
    fn kill(&mut self) -> impl Future<Output = io::Result<()>> + Send;
}
