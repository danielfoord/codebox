//! The database adapter the app wires (`services::UnitOfWorkFactory`): units of work and the project repository.

use std::time::Duration;

use app::services::UnitOfWorkFactory;
use codebox_application::ports::{NewSnapshot, ProjectRepository, UnitOfWork, UnitOfWorkFactory as _};
use codebox_domain::{Channel, File, SharedSnapshot, Snapshot, SnapshotId};
use laravel::testing::prelude::*;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn snapshot(main: &str) -> Snapshot {
    Snapshot {
        channel: Channel::Stable,
        files: vec![File {
            path: "src/main.rs".into(),
            content: main.into(),
        }],
    }
}

fn new_snapshot(main: &str) -> NewSnapshot {
    NewSnapshot {
        parent: None,
        snapshot: snapshot(main),
        sharer: "0".repeat(64),
    }
}

async fn stored(main: &str) -> Option<SharedSnapshot> {
    let mut unit = UnitOfWorkFactory::default().begin().await.unwrap();
    unit.projects().find_by_content(&snapshot(main)).await.unwrap()
}

#[laravel::test]
async fn a_committed_unit_keeps_its_writes(_app: Application) {
    let mut unit = UnitOfWorkFactory::default().begin().await.unwrap();
    let shared = unit.projects().add(new_snapshot("fn main() { 1; }")).await.unwrap();
    unit.commit().await.unwrap();

    assert_eq!(stored("fn main() { 1; }").await, Some(shared.clone()));
    let mut unit = UnitOfWorkFactory::default().begin().await.unwrap();
    assert_eq!(unit.projects().find(&shared.id).await.unwrap(), Some(shared));
}

#[laravel::test]
async fn a_rolled_back_unit_discards_its_writes(_app: Application) {
    let mut unit = UnitOfWorkFactory::default().begin().await.unwrap();
    unit.projects().add(new_snapshot("fn main() { 2; }")).await.unwrap();
    unit.rollback().await.unwrap();

    assert_eq!(stored("fn main() { 2; }").await, None);
}

#[laravel::test]
async fn adding_content_already_stored_returns_the_stored_snapshot(_app: Application) {
    let mut unit = UnitOfWorkFactory::default().begin().await.unwrap();
    let first = unit.projects().add(new_snapshot("fn main() { 3; }")).await.unwrap();
    unit.commit().await.unwrap();

    // As a share that checked before the first was stored would: the insert loses, and the unit carries on.
    let mut unit = UnitOfWorkFactory::default().begin().await.unwrap();
    let mut projects = unit.projects();
    let again = projects.add(new_snapshot("fn main() { 3; }")).await.unwrap();
    let bytes = projects.bytes_stored_within(DAY).await.unwrap();
    assert_eq!(again.id, first.id);
    assert_eq!(bytes, "fn main() { 3; }".len() as i64);
}

#[laravel::test]
async fn unknown_ids_are_not_found(_app: Application) {
    let id = SnapshotId::parse("nosuchsnap").unwrap();
    let mut unit = UnitOfWorkFactory::default().begin().await.unwrap();
    assert_eq!(unit.projects().find(&id).await.unwrap(), None);
    assert!(!unit.projects().exists(&id).await.unwrap());
}
