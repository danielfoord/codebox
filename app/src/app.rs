use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::config::services::Nats;
use crate::http::middleware::HandleInertiaRequests;
use crate::models::User;
use crate::routes;
use crate::services::runs::Runs;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .routes(routes::stateless::routes)
                .health("/up");
        })
        .with_services(|app| {
            // Connected on first use; a failed connection fails that request and the next one retries.
            app.singleton(async |app| {
                let url = app.config().section::<Nats>().url.clone();
                Ok(Runs::connect(&url).await?)
            });
        })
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
