//! Routing that belongs to no handler: the fallback.

use laravel::testing::prelude::*;

#[laravel::test]
async fn unknown_pages_render_the_error_page(app: Application) {
    app.get("/no-such-page")
        .await
        .assert_not_found()
        .assert_inertia()
        .component("Error")
        .equals("error.status", 404);
}
