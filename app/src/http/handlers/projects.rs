use codebox_protocol::{Channel, File};
use laravel::inertia::{self, Page};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::models::Snapshot;
use crate::use_cases::open_project::{self, OpenProject};
use crate::use_cases::share_project::{self, ShareError, ShareProject};

const STARTER_MAIN: &str = r#"mod greeting;

fn main() {
    println!("{}", greeting::hello("Codebox"));
}
"#;

const STARTER_GREETING: &str = r#"pub fn hello(name: &str) -> String {
    format!("Hello, {name}!")
}
"#;

const STARTER_MANIFEST: &str = r#"[package]
name = "playground"
version = "0.1.0"
edition = "2024"

[dependencies]
"#;

#[derive(Serialize)]
struct EditorProps {
    project: ProjectProps,
}

#[derive(Serialize)]
struct ProjectProps {
    id: Option<String>,
    /// A snapshot's toolchain; a new project uses the visitor's last choice.
    channel: Option<Channel>,
    files: Vec<File>,
}

fn editor(project: ProjectProps) -> Page {
    inertia::render("Editor", EditorProps { project })
}

/// `GET /`: a new project, from the starter files.
pub async fn create() -> Page {
    let file = |path: &str, content: &str| File {
        path: path.into(),
        content: content.into(),
    };
    editor(ProjectProps {
        id: None,
        channel: None,
        files: vec![
            file("src/main.rs", STARTER_MAIN),
            file("src/greeting.rs", STARTER_GREETING),
            file("Cargo.toml", STARTER_MANIFEST),
        ],
    })
}

/// `GET /p/{project}`: a shared snapshot in the editor.
pub async fn show(Params(id): Params<String>) -> laravel::Result<Page> {
    let Some(project) = open_project::handle(OpenProject { id }).await? else {
        return Err(laravel::abort(StatusCode::NOT_FOUND));
    };
    Ok(editor(ProjectProps {
        id: Some(project.id),
        channel: Some(project.content.channel),
        files: project.content.files,
    }))
}

/// The body of `POST /p`, from resources/js/lib/editor.svelte.ts.
#[derive(Deserialize)]
pub struct NewSnapshot {
    #[serde(default)]
    pub channel: Channel,
    pub files: Vec<File>,
    /// The snapshot the editor opened, when it opened one.
    pub parent: Option<String>,
}

/// `POST /p`: saves the project as a snapshot (or finds the identical one) and opens it at its link. A refusal,
/// whatever the reason, comes back as the `share` error on the editor, and the edits stay where they are.
pub async fn store(request: Request) -> laravel::Result<Redirect> {
    // Decoded with serde rather than Laravel's input parsing: the shapes come from codebox-protocol.
    let body = request.content().map(|bytes| bytes.as_ref()).unwrap_or_default();
    let Ok(input) = serde_json::from_slice::<NewSnapshot>(body) else {
        invalid!(share => "That isn’t a project Codebox can share.");
    };
    let command = ShareProject {
        snapshot: Snapshot {
            channel: input.channel,
            files: input.files,
        },
        parent: input.parent,
        sharer: request.ip(),
    };
    match share_project::handle(command).await {
        Ok(project) => Ok(Redirect::to(format!("/p/{}", project.id))),
        Err(ShareError::Failed(error)) => Err(error),
        Err(refused) => {
            let message = refused.to_string();
            invalid!(share => message);
        }
    }
}
