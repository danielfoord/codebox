//! Shared snapshots: `POST /p` and `GET /p/{project}` (docs/architecture.md, *Persistence*).

#![allow(clippy::disallowed_methods, reason = "the tests check what reached the table")]

use codebox_postgres::records::ProjectRecord;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn files(main: &str) -> Value {
    json!([
        { "path": "src/main.rs", "content": main },
        { "path": "Cargo.toml", "content": "[package]\nname = \"playground\"\nedition = \"2024\"\n\n[dependencies]\n" },
    ])
}

fn share(main: &str) -> Value {
    json!({ "channel": "stable", "files": files(main) })
}

async fn only_project() -> ProjectRecord {
    let mut projects = ProjectRecord::query().get().await.unwrap();
    assert_eq!(projects.len(), 1, "one snapshot");
    projects.remove(0)
}

#[laravel::test]
async fn a_shared_project_opens_at_its_link(app: Application) {
    app.post("/p")
        .json(json!({ "channel": "nightly", "files": files("fn main() {}\n") }))
        .await
        .assert_redirect_contains("/p/");
    let project = only_project().await;

    app.get(format!("/p/{}", project.id))
        .await
        .assert_inertia()
        .component("Editor")
        .equals("project.id", project.id.as_str())
        .equals("project.channel", "nightly")
        .equals("project.files", files("fn main() {}\n"))
        .missing("project.creator_ip_hash");
}

#[laravel::test]
async fn the_same_project_shares_to_the_same_link(app: Application) {
    app.post("/p").json(share("fn main() {}\n")).await.assert_redirect();
    let first = only_project().await;

    // The same files in another order are the same project.
    let mut reordered = files("fn main() {}\n");
    reordered.as_array_mut().unwrap().reverse();
    app.post("/p")
        .json(json!({ "channel": "stable", "files": reordered }))
        .await
        .assert_redirect_to(format!("/p/{}", first.id));
    assert_eq!(only_project().await.id, first.id);

    // Another toolchain is another project.
    app.post("/p")
        .json(json!({ "channel": "nightly", "files": files("fn main() {}\n") }))
        .await
        .assert_redirect();
    assert_eq!(ProjectRecord::query().count().await.unwrap(), 2);
}

#[laravel::test]
async fn a_project_changed_from_a_snapshot_records_it(app: Application) {
    let parent = ProjectRecord::factory().create().await.unwrap();
    app.post("/p")
        .json(json!({ "channel": "stable", "files": files("fn main() { 1; }\n"), "parent": parent.id }))
        .await
        .assert_redirect();
    let child = ProjectRecord::query()
        .filter(ProjectRecord::parent_id.eq(parent.id.as_str()))
        .first()
        .await
        .unwrap();
    assert!(child.is_some());

    app.post("/p")
        .json(json!({ "channel": "stable", "files": files("fn main() { 2; }\n"), "parent": "nosuchproj" }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.share.0", "The project this was changed from doesn’t exist.");
}

#[laravel::test]
async fn projects_the_sandbox_would_refuse_are_not_shared(app: Application) {
    app.post("/p")
        .json(json!({ "channel": "stable", "files": [{ "path": "build.rs", "content": "" }] }))
        .await
        .assert_unprocessable()
        .assert_json_path_where("errors.share.0", |message: String| message.contains("build.rs"));
    app.post("/p")
        .json(json!({ "files": "not a list" }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.share.0", "That isn’t a project Codebox can share.");
    assert_eq!(ProjectRecord::query().count().await.unwrap(), 0);
}

#[laravel::test]
async fn an_address_may_share_ten_new_projects_a_minute(app: Application) {
    const VISITOR: [u8; 4] = [203, 0, 113, 7];
    for n in 0..codebox_domain::sharing::PER_ADDRESS.per_minute {
        app.post("/p")
            .with_ip(VISITOR)
            .json(share(&format!("fn main() {{ {n}; }}\n")))
            .await
            .assert_redirect();
    }
    app.post("/p")
        .with_ip(VISITOR)
        .json(share("fn main() { 99; }\n"))
        .await
        .assert_unprocessable()
        .assert_json_path_where("errors.share.0", |message: String| {
            message.starts_with("That’s a lot of sharing")
        });

    // Sharing one already saved stores nothing, so it isn't limited; nor is anyone else.
    app.post("/p")
        .with_ip(VISITOR)
        .json(share("fn main() { 0; }\n"))
        .await
        .assert_redirect();
    app.post("/p")
        .with_ip([198, 51, 100, 1])
        .json(share("fn main() { 99; }\n"))
        .await
        .assert_redirect();
}

#[laravel::test]
async fn new_projects_stop_at_the_daily_cap(app: Application) {
    ProjectRecord::factory()
        .state(|project, _| project.bytes(codebox_domain::sharing::DAILY_BYTES as i32))
        .create()
        .await
        .unwrap();
    app.post("/p")
        .json(share("fn main() {}\n"))
        .await
        .assert_unprocessable()
        .assert_json_path_where("errors.share.0", |message: String| {
            message.contains("Try again tomorrow")
        });
}

#[laravel::test]
async fn unknown_links_are_not_found(app: Application) {
    app.get("/p/abcdefghij")
        .await
        .assert_not_found()
        .assert_inertia()
        .component("Error");
    app.get("/p/too-short").await.assert_not_found();
    app.get("/p/../../etc").await.assert_not_found();
}

#[laravel::test]
async fn the_sharer_s_address_is_not_stored(app: Application) {
    app.post("/p")
        .with_ip([203, 0, 113, 7])
        .json(share("fn main() {}\n"))
        .await
        .assert_redirect();
    let project = only_project().await;
    assert_eq!(project.creator_ip_hash.len(), 64);
    assert!(!project.creator_ip_hash.contains("203.0.113.7"));
}
