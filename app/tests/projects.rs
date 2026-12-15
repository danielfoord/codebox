//! `GET /`, `POST /p` and `GET /p/{project}` (docs/architecture.md, *Persistence*). The rules behind sharing are tested
//! in crates/application, and the queries in crates/infrastructure/postgres; these check what a visitor sees.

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

/// Shares `body`, returning the link it redirects to.
async fn shared(app: &Application, body: Value) -> String {
    let response = app.post("/p").json(body).await;
    response.assert_redirect_contains("/p/");
    let location = response.header("location").expect("a redirect");
    let id = location.rsplit('/').next().expect("an id");
    format!("/p/{id}")
}

#[laravel::test]
async fn a_new_project_opens_in_the_editor(app: Application) {
    app.get("/")
        .await
        .assert_inertia()
        .component("Editor")
        .equals("project.id", Value::Null)
        .has_count("project.files", 3)
        .first("project.files", |file| file.equals("path", "src/main.rs").has("content"))
        .contains("project.files", json!({
            "path": "Cargo.toml",
            "content": "[package]\nname = \"playground\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n",
        }));
}

#[laravel::test]
async fn a_shared_project_opens_at_its_link(app: Application) {
    let link = shared(
        &app,
        json!({ "channel": "nightly", "files": files("fn main() {}\n") }),
    )
    .await;
    let id = link.trim_start_matches("/p/");

    app.get(&link)
        .await
        .assert_inertia()
        .component("Editor")
        .equals("project.id", id)
        .equals("project.channel", "nightly")
        .equals("project.files", files("fn main() {}\n"))
        .missing("project.creator_ip_hash");
}

#[laravel::test]
async fn the_same_project_shares_to_the_same_link(app: Application) {
    let first = shared(&app, share("fn main() {}\n")).await;

    // The same files in another order are the same project.
    let mut reordered = files("fn main() {}\n");
    reordered.as_array_mut().unwrap().reverse();
    app.post("/p")
        .json(json!({ "channel": "stable", "files": reordered }))
        .await
        .assert_redirect_to(&first);

    // Another toolchain is another project.
    let nightly = shared(
        &app,
        json!({ "channel": "nightly", "files": files("fn main() {}\n") }),
    )
    .await;
    assert_ne!(nightly, first);
}

#[laravel::test]
async fn a_project_changed_from_an_unknown_snapshot_is_refused(app: Application) {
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
        .assert_json_path_where("errors.share.0", |message: String| {
            message.contains("build.rs")
        });
    app.post("/p")
        .json(json!({ "files": "not a list" }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.share.0", "That isn’t a project Codebox can share.");
}

#[laravel::test]
async fn an_address_may_share_ten_new_projects_a_minute(app: Application) {
    const VISITOR: [u8; 4] = [203, 0, 113, 7];
    for n in 0..codebox_domain::projects::limits::PER_ADDRESS.per_minute {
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
async fn unknown_links_are_not_found(app: Application) {
    app.get("/p/abcdefghij")
        .await
        .assert_not_found()
        .assert_inertia()
        .component("Error");
    app.get("/p/too-short").await.assert_not_found();
    app.get("/p/../../etc").await.assert_not_found();
}
