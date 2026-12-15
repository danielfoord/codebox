use std::error::Error;

/// Something outside the application failed: the database, NATS, Docker. Carries the adapter's error as its source,
/// for logs; the use cases only pass it on.
#[derive(Debug, thiserror::Error)]
#[error("a service Codebox depends on failed")]
pub struct Unavailable(#[source] Box<dyn Error + Send + Sync>);

impl Unavailable {
    pub fn new(error: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self(error.into())
    }
}
