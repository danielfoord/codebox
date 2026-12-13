use laravel::prelude::*;

use crate::http::handlers::{analyzer, projects, runs};

pub fn routes(route: &mut Router) {
    route.get("/", projects::create);

    route.post("/runs", runs::store);
    route.get("/runs/{run}/events", runs::events);
    route.post("/runs/{run}/cancel", runs::cancel);

    route.get("/analyzer/{channel}", analyzer::show);

    route.fallback(async || laravel::abort(StatusCode::NOT_FOUND));
}
