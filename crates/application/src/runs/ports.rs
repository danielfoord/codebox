//! What the runs use cases need from the outside world: the queue and event log web and the runners share, and the
//! sandbox a runner executes runs in.

use std::collections::HashMap;
use std::future::Future;
use std::io;

use codebox_domain::{Channel, Project, RunEvent, RunId, RunRequest};
use futures::Stream;
use tokio::io::AsyncRead;

use crate::Unavailable;

/// The queue runners take runs from, and the line to the runner holding one.
pub trait RunQueue: Send + Sync {
    /// Queues the request for a runner. A retried request for the same run is queued once.
    fn enqueue(
        &self,
        request: &RunRequest,
    ) -> impl Future<Output = Result<(), EnqueueError>> + Send;

    /// Asks the runner holding the run to stop it. A run that already ended is no error.
    fn cancel(&self, run: &RunId) -> impl Future<Output = Result<(), Unavailable>> + Send;
}

#[derive(Debug, thiserror::Error)]
pub enum EnqueueError {
    #[error("the run queue is full")]
    Full,
    #[error(transparent)]
    Unavailable(#[from] Unavailable),
}

/// Each run's events, in order, replayable for a while.
pub trait RunLog: Send + Sync {
    /// Appends `event` to the run's log, where followers read it.
    fn publish(
        &self,
        run: &RunId,
        event: &RunEvent,
    ) -> impl Future<Output = Result<(), Unavailable>> + Send;

    /// Whether the run has events left: false for unknown runs and runs whose events expired.
    fn exists(&self, run: &RunId) -> impl Future<Output = bool> + Send;

    /// The run's events with their sequence numbers, from the start or from just after `after`, so a follower that
    /// connects late misses nothing. The stream doesn't end on its own: a follower stops after the final event.
    fn follow(
        &self,
        run: &RunId,
        after: Option<u64>,
    ) -> impl Future<
        Output = Result<
            impl Stream<Item = Result<(u64, RunEvent), Unavailable>> + Send + 'static,
            Unavailable,
        >,
    > + Send;
}

/// The steps a sandbox runs a project through once its sources are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    Build,
    Run,
    TestBuild,
    Test,
    Clippy,
    Format,
}

/// One of a step's output streams.
pub type Pipe = Box<dyn AsyncRead + Send + Unpin>;

/// Where untrusted code runs.
pub trait Sandbox: Send + Sync {
    type Container: Container;

    /// Starts an idle container for `channel`; steps then run inside it.
    fn start(
        &self,
        channel: Channel,
    ) -> impl Future<Output = Result<Self::Container, Unavailable>> + Send;
}

/// A running sandbox container. Dropping it removes the container.
pub trait Container: Send + Sync {
    type Process: Process;

    /// Starts copying the project's sources in. The process ends once they're in.
    fn extract(&self, project: &Project) -> io::Result<Self::Process>;

    /// Starts `step`.
    fn exec(&self, step: Step) -> io::Result<Self::Process>;

    /// The sources as they are now in the container, by path: how `Format`'s changes come back out.
    fn export(&self) -> impl Future<Output = Result<HashMap<String, String>, Unavailable>> + Send;

    /// Kills everything running in the container now.
    fn kill(&self) -> impl Future<Output = ()> + Send;
}

/// A step running in a container.
pub trait Process: Send {
    /// Its stdout and stderr. Taken once.
    fn output(&mut self) -> (Pipe, Pipe);

    /// Waits for the step to end: its exit code, or `None` when it was killed.
    fn wait(&mut self) -> impl Future<Output = io::Result<Option<i32>>> + Send;

    /// Stops waiting on the step: kills the process that runs it, closing its output.
    fn kill(&mut self) -> impl Future<Output = ()> + Send;
}
