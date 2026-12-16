use laravel::db::seeder;
use laravel::model::create;

use codebox_postgres::records::UserRecord;

#[seeder(default, without_events)]
#[allow(clippy::disallowed_macros, reason = "seeders write development data directly")]
pub async fn database() -> laravel::Result<()> {
    // UserRecord::factory().count(10).create().await?;

    create!(UserRecord::factory() {
        name: "Test User",
        email: "test@example.com",
    })
    .await?;

    Ok(())
}
