//! The application's only access to the database (docs/architecture.md, *Layers*).
//!
//! A use case opens a [`UnitOfWork`] with [`unit_of_work`], reads and writes through its repositories, and the unit
//! commits when the use case succeeds or rolls back when it fails. The repositories' public methods are the whole
//! contract between the application and the database: no query is written anywhere else, and clippy refuses one
//! that is (`clippy.toml`, `disallowed-methods`).

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "the one place that queries"
)]

mod projects;

use laravel::db;

pub use projects::{NewProject, ProjectRepository};

/// One transaction, and the repositories that work inside it. Only [`unit_of_work`] makes one, so a repository is
/// never used outside a transaction.
pub struct UnitOfWork {
    _private: (),
}

impl UnitOfWork {
    pub fn projects(&self) -> ProjectRepository<'_> {
        ProjectRepository::new(self)
    }
}

/// Runs `work` in a new transaction, committing it when `work` returns `Ok` and rolling it back when it returns
/// `Err`. Writes the framework makes for the request in the meantime (rate-limit counters in the database cache
/// store, for one) join the same transaction.
pub async fn unit_of_work<T, E>(work: impl AsyncFnOnce(&UnitOfWork) -> Result<T, E>) -> Result<T, E>
where
    E: From<laravel::Error>,
{
    let unit = UnitOfWork { _private: () };
    let mut transaction = db::begin().await?;
    // `scope` makes queries that don't go through `transaction` (every model query) join it.
    let outcome = transaction.scope(async |_| Ok(work(&unit).await)).await?;
    match outcome {
        Ok(value) => {
            transaction.commit().await?;
            Ok(value)
        }
        Err(error) => {
            transaction.rollback().await?;
            Err(error)
        }
    }
}
