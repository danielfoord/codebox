//! The projects store: the queries behind sharing and opening snapshots.

use app::projects::store::{self, NewSnapshot};
use codebox_domain::{Channel, File, Snapshot, SnapshotId};
use laravel::testing::prelude::*;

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

#[laravel::test]
async fn stored_snapshots_are_found_by_id_and_content(_app: Application) {
    let shared = store::insert(new_snapshot("fn main() { 1; }")).await.unwrap();

    assert_eq!(store::find(&shared.id).await.unwrap(), Some(shared.clone()));
    assert!(store::exists(&shared.id).await.unwrap());
    assert_eq!(
        store::find_by_content(&snapshot("fn main() { 1; }")).await.unwrap(),
        Some(shared)
    );
}

#[laravel::test]
async fn inserting_content_already_stored_returns_the_stored_snapshot(_app: Application) {
    let first = store::insert(new_snapshot("fn main() { 3; }")).await.unwrap();

    // As a share that checked before the first was stored would: the insert loses, and gets the first back.
    let again = store::insert(new_snapshot("fn main() { 3; }")).await.unwrap();
    let bytes = store::bytes_stored_since(laravel::now().minus(1.day())).await.unwrap();

    assert_eq!(again.id, first.id);
    assert_eq!(bytes, "fn main() { 3; }".len() as i64);
}

#[laravel::test]
async fn unknown_ids_are_not_found(_app: Application) {
    let id = SnapshotId::parse("nosuchsnap").unwrap();
    assert_eq!(store::find(&id).await.unwrap(), None);
    assert!(!store::exists(&id).await.unwrap());
}
