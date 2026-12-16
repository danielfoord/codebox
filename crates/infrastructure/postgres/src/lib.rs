//! The database, through Laravel for Rust: the unit of work and its repositories (the application's persistence
//! ports), the tables' rows as Laravel models ([`records`]), the migrations that make the tables, and the per-address
//! rate limits and fingerprints. The only code that queries the database: clippy refuses
//! a query anywhere in the app (`app/clippy.toml`). See docs/architecture.md, *Layers*.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "the one place that queries"
)]

pub mod addresses;
mod projects;
pub mod rate_limits;
pub mod records;

use codebox_application::ports::{self, PortError};
use laravel::db::{self, SchemaDumps, Transaction};

pub use projects::ProjectRepository;

laravel::db::migrations!(pub fn migrations = "database/migrations");

/// The schema dumps that stand in for the migrations they squash, for the app to register.
pub fn schema() -> SchemaDumps {
    laravel::db::schema!("database/schema")
}

/// Starts units of work on the default connection.
#[derive(Debug, Clone, Copy, Default)]
pub struct Database;

impl ports::UnitOfWorkFactory for Database {
    type Unit = UnitOfWork;

    async fn begin(&self) -> Result<UnitOfWork, PortError> {
        let transaction = db::begin().await.map_err(PortError::new)?;
        Ok(UnitOfWork { transaction })
    }
}

/// One database transaction. Its repositories run every query inside it. Dropping it unfinished rolls it back.
pub struct UnitOfWork {
    transaction: Transaction<'static>,
}

impl UnitOfWork {
    /// Runs `query` inside the transaction: model queries don't take a transaction, so it's made theirs for the call.
    async fn run<T>(
        &mut self,
        query: impl AsyncFnOnce() -> laravel::Result<T>,
    ) -> Result<T, PortError> {
        self.transaction
            .scope(async |_| query().await)
            .await
            .map_err(PortError::new)
    }
}

impl ports::UnitOfWork for UnitOfWork {
    type Projects<'unit> = ProjectRepository<'unit>;

    fn projects(&mut self) -> ProjectRepository<'_> {
        ProjectRepository::new(self)
    }

    async fn commit(self) -> Result<(), PortError> {
        self.transaction.commit().await.map_err(PortError::new)
    }

    async fn rollback(self) -> Result<(), PortError> {
        self.transaction.rollback().await.map_err(PortError::new)
    }
}
