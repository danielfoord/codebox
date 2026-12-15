use codebox_postgres::setup::{self, Users};
use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia};

use crate::http::middleware::HandleInertiaRequests;
use crate::{routes, services};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(setup::migrations())
        .with_schema(setup::schema())
        .with_auth(|auth, _| {
            auth.session::<Users>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .routes(routes::stateless::routes)
                .health("/up");
        })
        .with_services(services::register)
        .with_middleware(|middleware, _| {
            // Only Caddy can reach the app (deploy/docker-compose.yml publishes no other port), so the proxy
            // that calls it is trusted: rate limits then count each visitor's address, not Caddy's.
            middleware.trust_proxies(["*"]);
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests));
            });
        })
}

pub fn create() -> Application {
    configure().create()
}
