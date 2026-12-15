use laravel::db::seeder;
use laravel::model::create;

use codebox_infrastructure::persistence::models::User;

#[seeder(default, without_events)]
#[allow(clippy::disallowed_macros, reason = "seeders write development data directly")]
pub async fn database() -> laravel::Result<()> {
    // User::factory().count(10).create().await?;

    create!(User::factory() {
        name: "Test User",
        email: "test@example.com",
    })
    .await?;

    Ok(())
}
