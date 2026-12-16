//! Sharing, against in-memory ports: the rules, without a database.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use codebox_application::ports::{
    Addresses, NewSnapshot, PortError, ProjectRepository, RateLimits, UnitOfWork, UnitOfWorkFactory,
};
use codebox_application::use_cases::share_project::{self, ShareError, ShareProject, Sharing};
use codebox_domain::sharing::{Allowance, DAILY_BYTES, PER_ADDRESS};
use codebox_domain::{Channel, File, SharedSnapshot, Snapshot, SnapshotId};

const SHARER: IpAddr = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7));

/// Stored snapshots, with how many bytes were stored before the test began.
#[derive(Default)]
struct Store {
    snapshots: Vec<SharedSnapshot>,
    earlier_bytes: i64,
}

#[derive(Clone, Default)]
struct Database(Arc<Mutex<Store>>);

impl Database {
    fn stored(&self) -> usize {
        self.0.lock().unwrap().snapshots.len()
    }
}

struct Unit {
    database: Database,
    added: Vec<SharedSnapshot>,
}

struct Projects<'unit>(&'unit mut Unit);

impl UnitOfWorkFactory for Database {
    type Unit = Unit;

    async fn begin(&self) -> Result<Unit, PortError> {
        Ok(Unit {
            database: self.clone(),
            added: Vec::new(),
        })
    }
}

impl UnitOfWork for Unit {
    type Projects<'unit> = Projects<'unit>;

    fn projects(&mut self) -> Projects<'_> {
        Projects(self)
    }

    async fn commit(self) -> Result<(), PortError> {
        self.database.0.lock().unwrap().snapshots.extend(self.added);
        Ok(())
    }

    async fn rollback(self) -> Result<(), PortError> {
        Ok(())
    }
}

impl Projects<'_> {
    fn all(&self) -> Vec<SharedSnapshot> {
        let store = self.0.database.0.lock().unwrap();
        store
            .snapshots
            .iter()
            .chain(&self.0.added)
            .cloned()
            .collect()
    }
}

impl ProjectRepository for Projects<'_> {
    async fn find(&mut self, id: &SnapshotId) -> Result<Option<SharedSnapshot>, PortError> {
        Ok(self.all().into_iter().find(|shared| shared.id == *id))
    }

    async fn exists(&mut self, id: &SnapshotId) -> Result<bool, PortError> {
        Ok(self.find(id).await?.is_some())
    }

    async fn find_by_content(
        &mut self,
        snapshot: &Snapshot,
    ) -> Result<Option<SharedSnapshot>, PortError> {
        let hash = snapshot.hash();
        Ok(self
            .all()
            .into_iter()
            .find(|shared| shared.snapshot.hash() == hash))
    }

    async fn bytes_stored_within(&mut self, _window: Duration) -> Result<i64, PortError> {
        let earlier = self.0.database.0.lock().unwrap().earlier_bytes;
        Ok(earlier
            + self
                .all()
                .iter()
                .map(|shared| shared.snapshot.bytes() as i64)
                .sum::<i64>())
    }

    async fn add(&mut self, new: NewSnapshot) -> Result<SharedSnapshot, PortError> {
        let id = format!("{:0>width$}", self.all().len(), width = SnapshotId::LENGTH);
        let shared = SharedSnapshot {
            id: SnapshotId::parse(&id).unwrap(),
            parent: new.parent,
            snapshot: new.snapshot,
        };
        self.0.added.push(shared.clone());
        Ok(shared)
    }
}

/// Counts per action and address; ignores the hourly window, which the infrastructure's tests cover.
#[derive(Default)]
struct Limits(Mutex<HashMap<(String, IpAddr), u32>>);

impl Limits {
    fn counted(&self) -> u32 {
        self.0.lock().unwrap().values().sum()
    }
}

impl RateLimits for Limits {
    async fn allows(
        &self,
        action: &str,
        ip: IpAddr,
        allowance: Allowance,
    ) -> Result<bool, PortError> {
        let used = self
            .0
            .lock()
            .unwrap()
            .get(&(action.to_owned(), ip))
            .copied()
            .unwrap_or_default();
        Ok(used < allowance.per_minute)
    }

    async fn count(
        &self,
        action: &str,
        ip: IpAddr,
        _allowance: Allowance,
    ) -> Result<(), PortError> {
        *self
            .0
            .lock()
            .unwrap()
            .entry((action.to_owned(), ip))
            .or_default() += 1;
        Ok(())
    }
}

struct Fingerprints;

impl Addresses for Fingerprints {
    fn fingerprint(&self, _ip: IpAddr) -> String {
        "0".repeat(64)
    }
}

fn snapshot(main: &str) -> Snapshot {
    Snapshot {
        channel: Channel::Stable,
        files: vec![File {
            path: "src/main.rs".into(),
            content: main.into(),
        }],
    }
}

async fn share(
    database: &Database,
    limits: &Limits,
    main: &str,
    parent: Option<&str>,
) -> Result<SharedSnapshot, ShareError> {
    let sharing = Sharing {
        units: database,
        limits,
        addresses: &Fingerprints,
    };
    let command = ShareProject {
        snapshot: snapshot(main),
        parent: parent.map(str::to_owned),
        sharer: SHARER,
    };
    share_project::handle(sharing, command).await
}

#[tokio::test]
async fn shares_new_content_and_counts_it() {
    let (database, limits) = (Database::default(), Limits::default());

    let shared = share(&database, &limits, "fn main() {}", None)
        .await
        .unwrap();

    assert_eq!(shared.snapshot, snapshot("fn main() {}"));
    assert_eq!(database.stored(), 1);
    assert_eq!(limits.counted(), 1);
}

#[tokio::test]
async fn sharing_stored_content_again_returns_its_snapshot_uncounted() {
    let (database, limits) = (Database::default(), Limits::default());
    let first = share(&database, &limits, "fn main() {}", None)
        .await
        .unwrap();

    let again = share(&database, &limits, "fn main() {}", None)
        .await
        .unwrap();

    assert_eq!(again.id, first.id);
    assert_eq!(database.stored(), 1);
    assert_eq!(limits.counted(), 1);
}

#[tokio::test]
async fn records_the_snapshot_it_was_changed_from() {
    let (database, limits) = (Database::default(), Limits::default());
    let parent = share(&database, &limits, "fn main() {}", None)
        .await
        .unwrap();

    let child = share(
        &database,
        &limits,
        "fn main() { 1; }",
        Some(parent.id.as_str()),
    )
    .await
    .unwrap();

    assert_eq!(child.parent, Some(parent.id));
}

#[tokio::test]
async fn refuses_a_parent_that_does_not_exist() {
    let (database, limits) = (Database::default(), Limits::default());

    for parent in ["nosuchsnap", "not an id"] {
        let refused = share(&database, &limits, "fn main() {}", Some(parent)).await;
        assert!(
            matches!(refused, Err(ShareError::UnknownParent)),
            "{parent}"
        );
    }
    assert_eq!(database.stored(), 0);
}

#[tokio::test]
async fn refuses_an_invalid_project() {
    let (database, limits) = (Database::default(), Limits::default());
    let invalid = Snapshot {
        channel: Channel::Stable,
        files: vec![],
    };
    let sharing = Sharing {
        units: &database,
        limits: &limits,
        addresses: &Fingerprints,
    };
    let command = ShareProject {
        snapshot: invalid,
        parent: None,
        sharer: SHARER,
    };

    let refused = share_project::handle(sharing, command).await;

    assert!(matches!(refused, Err(ShareError::Invalid(_))));
    assert_eq!(database.stored(), 0);
}

#[tokio::test]
async fn refuses_an_address_past_its_allowance() {
    let (database, limits) = (Database::default(), Limits::default());
    for n in 0..PER_ADDRESS.per_minute {
        share(&database, &limits, &format!("fn main() {{ {n}; }}"), None)
            .await
            .unwrap();
    }

    let refused = share(&database, &limits, "fn main() { \"one more\"; }", None).await;

    assert!(matches!(refused, Err(ShareError::TooMany)));
    assert_eq!(database.stored(), PER_ADDRESS.per_minute as usize);
}

#[tokio::test]
async fn refuses_new_content_past_the_daily_cap() {
    let (database, limits) = (Database::default(), Limits::default());
    database.0.lock().unwrap().earlier_bytes = DAILY_BYTES;

    let refused = share(&database, &limits, "fn main() {}", None).await;

    assert!(matches!(refused, Err(ShareError::DailyCapReached)));
    assert_eq!(database.stored(), 0);
    assert_eq!(limits.counted(), 0);
}
