//! A Laravel application with only the database, for testing the adapters against Postgres (DATABASE_URL, default the
//! local one; `task infra:up`).

use laravel::Application;
use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

const LOCAL_DATABASE: &str = "postgres://postgres@127.0.0.1:5432/codebox";
/// Keys the sharer fingerprints; any fixed key does for tests.
const TEST_KEY: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);
    database
        .add_connection("postgres", ConnectionConfig::new(LOCAL_DATABASE))
        .apply_env(env);
    database
}

pub fn create() -> Application {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| LOCAL_DATABASE.into());
    Application::configure()
        .with_migrations(codebox_postgres::setup::migrations())
        .with_schema(codebox_postgres::setup::schema())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing".to_owned()),
            ("APP_KEY", TEST_KEY.to_owned()),
            ("DB_CONNECTION", "postgres".to_owned()),
            ("DATABASE_URL", url),
            ("CACHE_STORE", "memory".to_owned()),
        ])
        .refresh_database()
        .create()
}
