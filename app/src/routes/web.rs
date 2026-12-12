use laravel::prelude::*;

use crate::http::handlers::projects;

pub fn routes(route: &mut Router) {
    route.get("/", projects::create);

    route.fallback(async || laravel::abort(404));
}
