//! Starting, sharing and opening projects, against in-memory stores.

mod support;

use std::net::{IpAddr, Ipv4Addr};

use codebox_application::projects::{self, ShareError};
use codebox_domain::projects::limits::DAILY_BYTES;
use support::{MemorySharers, MemorySnapshots, id, snapshot};

const VISITOR: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));

#[tokio::test]
async fn a_shared_project_is_stored_under_the_sharer_s_fingerprint() {
    let (snapshots, sharers) = (MemorySnapshots::default(), MemorySharers::default());

    let shared = projects::share(
        &snapshots,
        &sharers,
        snapshot("fn main() {}"),
        None,
        VISITOR,
    )
    .await
    .unwrap();

    let stored = snapshots.stored();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].sharer, sharers.fingerprint_of(VISITOR));
    assert_eq!(shared.snapshot, snapshot("fn main() {}"));
    assert_eq!(*sharers.counted.lock().unwrap(), [VISITOR]);
}

#[tokio::test]
async fn sharing_stored_content_returns_its_snapshot_and_counts_nothing() {
    let (snapshots, sharers) = (MemorySnapshots::default(), MemorySharers::default());
    let first = projects::share(
        &snapshots,
        &sharers,
        snapshot("fn main() {}"),
        None,
        VISITOR,
    )
    .await
    .unwrap();

    let refused = MemorySharers {
        allowed: false,
        ..MemorySharers::default()
    };
    let again = projects::share(
        &snapshots,
        &refused,
        snapshot("fn main() {}"),
        None,
        VISITOR,
    )
    .await
    .unwrap();

    assert_eq!(again, first);
    assert_eq!(snapshots.stored().len(), 1);
    assert!(refused.counted.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_project_changed_from_a_snapshot_records_it() {
    let (snapshots, sharers) = (MemorySnapshots::default(), MemorySharers::default());
    let parent = projects::share(
        &snapshots,
        &sharers,
        snapshot("fn main() { 1; }"),
        None,
        VISITOR,
    )
    .await
    .unwrap();

    let child = projects::share(
        &snapshots,
        &sharers,
        snapshot("fn main() { 2; }"),
        Some(parent.id.as_str()),
        VISITOR,
    )
    .await
    .unwrap();

    assert_eq!(child.parent, Some(parent.id));
}

#[tokio::test]
async fn an_unknown_parent_is_refused() {
    let (snapshots, sharers) = (MemorySnapshots::default(), MemorySharers::default());
    for parent in ["not an id", id(7).as_str()] {
        let refused = projects::share(
            &snapshots,
            &sharers,
            snapshot("fn main() {}"),
            Some(parent),
            VISITOR,
        )
        .await;
        assert!(
            matches!(refused, Err(ShareError::UnknownParent)),
            "{parent}"
        );
    }
    assert!(snapshots.stored().is_empty());
}

#[tokio::test]
async fn invalid_projects_are_refused() {
    let (snapshots, sharers) = (MemorySnapshots::default(), MemorySharers::default());
    let mut invalid = snapshot("fn main() {}");
    invalid.files[0].path = "build.rs".into();

    let refused = projects::share(&snapshots, &sharers, invalid, None, VISITOR).await;

    assert!(matches!(refused, Err(ShareError::Invalid(_))));
    assert!(snapshots.stored().is_empty());
}

#[tokio::test]
async fn an_address_over_its_allowance_is_refused() {
    let snapshots = MemorySnapshots::default();
    let sharers = MemorySharers {
        allowed: false,
        ..MemorySharers::default()
    };

    let refused = projects::share(
        &snapshots,
        &sharers,
        snapshot("fn main() {}"),
        None,
        VISITOR,
    )
    .await;

    assert!(matches!(refused, Err(ShareError::TooMany)));
    assert!(snapshots.stored().is_empty());
}

#[tokio::test]
async fn new_projects_stop_at_the_daily_cap() {
    let snapshots = MemorySnapshots {
        stored_today: DAILY_BYTES,
        ..MemorySnapshots::default()
    };

    let refused = projects::share(
        &snapshots,
        &MemorySharers::default(),
        snapshot("fn main() {}"),
        None,
        VISITOR,
    )
    .await;

    assert!(matches!(refused, Err(ShareError::DailyCapReached)));
    assert!(snapshots.stored().is_empty());
}

#[tokio::test]
async fn links_open_their_snapshot_and_nothing_else() {
    let (snapshots, sharers) = (MemorySnapshots::default(), MemorySharers::default());
    let shared = projects::share(
        &snapshots,
        &sharers,
        snapshot("fn main() {}"),
        None,
        VISITOR,
    )
    .await
    .unwrap();

    assert_eq!(
        projects::open(&snapshots, shared.id.as_str())
            .await
            .unwrap(),
        Some(shared)
    );
    assert_eq!(
        projects::open(&snapshots, id(9).as_str()).await.unwrap(),
        None
    );
    assert_eq!(projects::open(&snapshots, "../../etc").await.unwrap(), None);
}

#[test]
fn a_new_project_starts_with_a_main_and_a_module() {
    let paths: Vec<String> = projects::start()
        .into_iter()
        .map(|file| file.path)
        .collect();
    assert_eq!(paths, ["src/main.rs", "src/greeting.rs", "Cargo.toml"]);
}
