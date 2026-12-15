//! The projects adapters against Postgres: the queries behind sharing and opening snapshots, and the sharing limits.

mod support;

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use codebox_application::projects::ports::{NewSnapshot, Sharers, Snapshots};
use codebox_domain::projects::limits::Allowance;
use codebox_domain::{Channel, File, Snapshot, SnapshotId};
use codebox_postgres::{PgSharers, PgSnapshots};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const VISITOR: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));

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

#[laravel::test(app = support::create)]
async fn stored_snapshots_are_found_by_id_and_content() {
    let shared = PgSnapshots
        .insert(new_snapshot("fn main() { 1; }"))
        .await
        .unwrap();

    assert_eq!(
        PgSnapshots.find(&shared.id).await.unwrap(),
        Some(shared.clone())
    );
    assert!(PgSnapshots.exists(&shared.id).await.unwrap());
    assert_eq!(
        PgSnapshots
            .find_by_content(&snapshot("fn main() { 1; }"))
            .await
            .unwrap(),
        Some(shared)
    );
}

#[laravel::test(app = support::create)]
async fn inserting_content_already_stored_returns_the_stored_snapshot() {
    let first = PgSnapshots
        .insert(new_snapshot("fn main() { 3; }"))
        .await
        .unwrap();

    // As a share that checked before the first was stored would: the insert loses, and gets the first back.
    let again = PgSnapshots
        .insert(new_snapshot("fn main() { 3; }"))
        .await
        .unwrap();
    let bytes = PgSnapshots.bytes_stored_within(DAY).await.unwrap();

    assert_eq!(again.id, first.id);
    assert_eq!(bytes, "fn main() { 3; }".len() as i64);
}

#[laravel::test(app = support::create)]
async fn a_snapshot_keeps_the_one_it_was_changed_from() {
    let parent = PgSnapshots
        .insert(new_snapshot("fn main() { 4; }"))
        .await
        .unwrap();

    let child = PgSnapshots
        .insert(NewSnapshot {
            parent: Some(parent.id.clone()),
            ..new_snapshot("fn main() { 5; }")
        })
        .await
        .unwrap();

    let found = PgSnapshots.find(&child.id).await.unwrap().unwrap();
    assert_eq!(found.parent, Some(parent.id));
}

#[laravel::test(app = support::create)]
async fn unknown_ids_are_not_found() {
    let id = SnapshotId::parse("nosuchsnap").unwrap();
    assert_eq!(PgSnapshots.find(&id).await.unwrap(), None);
    assert!(!PgSnapshots.exists(&id).await.unwrap());
}

#[laravel::test(app = support::create)]
async fn an_address_is_refused_once_its_allowance_is_used() {
    let allowance = Allowance {
        per_minute: 2,
        per_hour: 10,
    };
    for _ in 0..allowance.per_minute {
        assert!(PgSharers.allows(VISITOR, allowance).await.unwrap());
        PgSharers.count(VISITOR, allowance).await.unwrap();
    }

    assert!(!PgSharers.allows(VISITOR, allowance).await.unwrap());
    assert!(
        PgSharers
            .allows(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 1)), allowance)
            .await
            .unwrap()
    );
}

#[laravel::test(app = support::create)]
async fn a_sharer_s_fingerprint_does_not_reveal_their_address() {
    let fingerprint = PgSharers.fingerprint(VISITOR);

    assert_eq!(fingerprint.len(), 64);
    assert!(!fingerprint.contains("203.0.113.7"));
    assert_eq!(PgSharers.fingerprint(VISITOR), fingerprint);
    assert_ne!(
        PgSharers.fingerprint(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        fingerprint
    );
}
