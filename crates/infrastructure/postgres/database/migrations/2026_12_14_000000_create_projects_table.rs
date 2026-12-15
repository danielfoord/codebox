use laravel::db::Transaction;

/// Shared snapshots (docs/architecture.md, *Persistence*): immutable, each named by a short random id, and
/// stored once per content (`content_hash`).
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("projects", |table| {
            table.string("id").length(10).primary();
            table.string("parent_id").length(10).nullable().index();
            // The toolchain and the files: a snapshot is always read and written whole.
            table.jsonb("content");
            table.string("content_hash").length(64).unique();
            // What the snapshot adds to the database, for the daily cap on new snapshots.
            table.integer("bytes");
            table.string("creator_ip_hash").length(64);
            table.timestamp("created_at").use_current().index();

            table.foreign(["parent_id"]).references("projects", ["id"]);
        })
        .await
}
