//! rust-analyzer's files, served in the encoding the build compressed them to.

use laravel::testing::prelude::*;

/// Files in public/analyzer/ for one test, removed when it ends. Names are unique per test, as tests run in
/// parallel beside whatever `task analyzer:build` put there.
struct Files(Vec<String>);

impl Files {
    fn write(files: &[(&str, &str)]) -> Self {
        std::fs::create_dir_all("public/analyzer").unwrap();
        for (name, text) in files {
            std::fs::write(format!("public/analyzer/{name}"), text).unwrap();
        }
        Self(
            files
                .iter()
                .map(|(name, _)| format!("public/analyzer/{name}"))
                .collect(),
        )
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[laravel::test]
async fn serves_the_precompressed_copy_the_browser_prefers(app: Application) {
    let _files = Files::write(&[
        ("test-1a2b3c.wasm", "plain"),
        ("test-1a2b3c.wasm.br", "brotli"),
        ("test-1a2b3c.wasm.gz", "gzip"),
    ]);

    app.get("/analyzer/test-1a2b3c.wasm")
        .header("accept-encoding", "gzip, deflate, br, zstd")
        .await
        .assert_ok()
        .assert_see("brotli")
        .assert_header("content-encoding", "br")
        .assert_header("content-type", "application/wasm")
        .assert_header("vary", "accept-encoding")
        .assert_header("cache-control", "public, max-age=31536000, immutable")
        // Stateless (routes/stateless.rs): loading the session would consume errors flashed for the page.
        .assert_header_missing("set-cookie");

    // Chrome offers brotli only over HTTPS.
    app.get("/analyzer/test-1a2b3c.wasm")
        .header("accept-encoding", "gzip, deflate")
        .await
        .assert_see("gzip")
        .assert_header("content-encoding", "gzip");

    app.get("/analyzer/test-1a2b3c.wasm")
        .header("accept-encoding", "br;q=0, identity")
        .await
        .assert_see("plain")
        .assert_header_missing("content-encoding");
}

#[laravel::test]
async fn serves_files_the_build_left_uncompressed_as_they_are(app: Application) {
    let _files = Files::write(&[("test-4d5e6f.js", "export {}")]);

    app.get("/analyzer/test-4d5e6f.js")
        .header("accept-encoding", "br")
        .await
        .assert_ok()
        .assert_header_missing("content-encoding")
        .assert_header("content-type", "text/javascript");
}

#[laravel::test]
async fn refuses_anything_but_the_builds_file_names(app: Application) {
    let _files = Files::write(&[("test-7a8b9c.txt", "secret")]);

    for path in [
        "/analyzer/test-7a8b9c.txt",
        "/analyzer/..%2F..%2F.env.json",
        "/analyzer/.json",
        "/analyzer/missing-0000.wasm",
    ] {
        app.get(path).await.assert_not_found();
    }
}
