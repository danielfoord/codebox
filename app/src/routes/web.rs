use laravel::prelude::*;

use crate::http::handlers::{projects, runs};

pub fn routes(route: &mut Router) {
    route.get("/", projects::create);
    route.post("/p", projects::store);
    route.get("/p/{project}", projects::show);

    route.post("/runs", runs::store);
    route.post("/runs/{run}/cancel", runs::cancel);

    route.fallback(async || laravel::abort(StatusCode::NOT_FOUND));
}
