use laravel::testing::prelude::*;

#[laravel::test]
async fn a_new_project_opens_in_the_editor(app: Application) {
    app.get("/")
        .await
        .assert_inertia()
        .component("Editor")
        .equals("project.id", serde_json::Value::Null)
        .has_count("project.files", 3)
        .first("project.files", |file| file.equals("path", "src/main.rs").has("content"))
        .contains("project.files", serde_json::json!({
            "path": "Cargo.toml",
            "content": "[package]\nname = \"playground\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n",
        }));
}

#[laravel::test]
async fn unknown_pages_render_the_error_page(app: Application) {
    app.get("/no-such-page")
        .await
        .assert_not_found()
        .assert_inertia()
        .component("Error")
        .equals("error.status", 404);
}
