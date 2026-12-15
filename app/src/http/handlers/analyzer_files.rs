use laravel::prelude::*;
use tower::ServiceExt;
use tower_http::services::ServeFile;

/// Where `task analyzer:build` (the Dockerfile's `analyzer` stage) puts rust-analyzer's files, under public/.
const DIRECTORY: &str = "analyzer";
/// Names the current files, so it's revalidated; every other file is named by its content and never changes.
const MANIFEST: &str = "manifest.json";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const REVALIDATE: &str = "no-cache";

/// Serves rust-analyzer's files (docs/architecture.md, *Code intelligence*). The build compressed each once,
/// as `<file>.br` and `<file>.gz`; this serves the one the browser accepts, so a download costs no CPU.
/// Routes come before public/, so this answers for those files.
pub async fn show(Params(file): Params<String>, request: Request) -> Response {
    if !is_build_file(&file) {
        return laravel::abort(StatusCode::NOT_FOUND).into_response();
    }
    let path = laravel::config()
        .app
        .public_path(format!("{DIRECTORY}/{file}"));
    if !path.is_file() {
        return laravel::abort(StatusCode::NOT_FOUND).into_response();
    }
    let cache_control = if file == MANIFEST {
        REVALIDATE
    } else {
        IMMUTABLE
    };

    // `File` can't send precompressed copies; tower's `ServeFile`, beneath it, can: it picks the encoding,
    // sets `Content-Encoding` and `Vary`, and answers conditional and range requests.
    let served = ServeFile::new(path)
        .precompressed_br()
        .precompressed_gzip()
        .oneshot(request.into_http())
        .await
        .unwrap_or_else(|never| match never {});
    served
        .into_response()
        .with_header("cache-control", cache_control)
}

/// Whether `file` is a name the build gives: letters, digits, `-` and `_`, then `.js`, `.wasm` or `.json`.
/// Nothing else, so no path reaches the disk.
fn is_build_file(file: &str) -> bool {
    let Some((stem, extension)) = file.split_once('.') else {
        return false;
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !stem.is_empty() && stem.chars().all(plain) && matches!(extension, "js" | "wasm" | "json")
}
