//! What the app registers so the database is there: the migrations and schema dumps, the users for authentication,
//! and development data.

use laravel::db::SchemaDumps;
use laravel::model::create;

use crate::models::User;

laravel::db::migrations!(pub fn migrations = "database/migrations");

/// The schema dumps that stand in for the migrations they squash.
pub fn schema() -> SchemaDumps {
    laravel::db::schema!("database/schema")
}

/// The users session authentication looks up.
pub type Users = laravel::model::Users<User>;

/// Development data, for the app's default seeder.
pub async fn seed() -> laravel::Result<()> {
    create!(User::factory() {
        name: "Test User",
        email: "test@example.com",
    })
    .await?;
    Ok(())
}
