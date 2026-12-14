//! Starting a new project from the starter files.

use codebox_protocol::File;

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

pub struct StartProject;

/// The files a new project starts with: a binary with a module, so the editor shows more than one file.
pub fn handle(_: StartProject) -> Vec<File> {
    let file = |path: &str, content: &str| File {
        path: path.into(),
        content: content.into(),
    };
    vec![
        file("src/main.rs", STARTER_MAIN),
        file("src/greeting.rs", STARTER_GREETING),
        file("Cargo.toml", STARTER_MANIFEST),
    ]
}
