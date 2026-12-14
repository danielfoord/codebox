use laravel::prelude::*;

use crate::http::handlers::{analyzer_files, runs};

/// Reads that need no session or CSRF check. Outside the `web` group they don't load the session either: one
/// landing between a redirect and the page it leads to would consume what the redirect flashed (a refused share's
/// error), and the event stream would save a stale copy of the session when it ends.
pub fn routes(route: &mut Router) {
    route.get("/runs/{run}/events", runs::events);
    route.get("/analyzer/{file}", analyzer_files::show);
}
