//! The unit of work and the project repository.

use app::models::{Project, Snapshot};
use app::persistence::{NewProject, unit_of_work};
use codebox_protocol::{Channel, File};
use laravel::testing::prelude::*;

fn new_project(id: &str, main: &str) -> NewProject {
    let content = Snapshot {
        channel: Channel::Stable,
        files: vec![File {
            path: "src/main.rs".into(),
            content: main.into(),
        }],
    };
    NewProject {
        id: id.into(),
        parent_id: None,
        content_hash: content.hash(),
        bytes: content.bytes() as i32,
        content,
        creator_ip_hash: "0".repeat(64),
    }
}

async fn stored(id: &str) -> Option<Project> {
    unit_of_work(async |unit| unit.projects().find(id).await).await.unwrap()
}

/// A use case's own refusal, as opposed to a database failure.
#[derive(Debug)]
enum Outcome {
    Refused,
    Failed(#[allow(dead_code, reason = "shown by unwrap")] laravel::Error),
}

impl From<laravel::Error> for Outcome {
    fn from(error: laravel::Error) -> Self {
        Outcome::Failed(error)
    }
}

#[laravel::test]
async fn a_unit_that_succeeds_commits_its_writes(_app: Application) {
    unit_of_work(async |unit| unit.projects().add(new_project("committed1", "fn main() {}")).await)
        .await
        .unwrap();
    assert!(stored("committed1").await.is_some());
}

#[laravel::test]
async fn a_unit_that_fails_rolls_back_its_writes(_app: Application) {
    let outcome: Result<(), Outcome> = unit_of_work(async |unit| {
        unit.projects().add(new_project("rolledback", "fn main() {}")).await?;
        Err(Outcome::Refused)
    })
    .await;
    assert!(matches!(outcome, Err(Outcome::Refused)));
    assert!(stored("rolledback").await.is_none());
}

#[laravel::test]
async fn adding_content_already_stored_returns_the_stored_snapshot(_app: Application) {
    unit_of_work(async |unit| unit.projects().add(new_project("firstsaved", "fn main() {}")).await)
        .await
        .unwrap();

    // As a share that checked before the first was stored would: the insert loses, and the unit carries on.
    let (project, bytes) = unit_of_work(async |unit| {
        let projects = unit.projects();
        let project = projects.add(new_project("lostarace0", "fn main() {}")).await?;
        let bytes = projects.bytes_stored_since(laravel::now().minus(1.day())).await?;
        Ok::<_, laravel::Error>((project, bytes))
    })
    .await
    .unwrap();
    assert_eq!(project.id, "firstsaved");
    assert_eq!(bytes, "fn main() {}".len() as i64);
    assert!(stored("lostarace0").await.is_none());
}
