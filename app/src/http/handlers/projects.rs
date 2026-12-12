use laravel::inertia::{self, Page};
use serde::Serialize;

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
    files: Vec<ProjectFile>,
}

#[derive(Serialize)]
struct ProjectFile {
    path: &'static str,
    content: &'static str,
}

pub async fn create() -> Page {
    let files = vec![
        ProjectFile {
            path: "src/main.rs",
            content: STARTER_MAIN,
        },
        ProjectFile {
            path: "src/greeting.rs",
            content: STARTER_GREETING,
        },
        ProjectFile {
            path: "Cargo.toml",
            content: STARTER_MANIFEST,
        },
    ];

    inertia::render(
        "Editor",
        EditorProps {
            project: ProjectProps { id: None, files },
        },
    )
}
