use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::Executor;
use std::time::Duration;

pub async fn create_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(5))
        .idle_timeout(Duration::from_secs(300))
        .connect(database_url)
        .await
}

const MIGRATIONS: &[(&str, &str)] = &[
    ("001_init", include_str!("../../migrations/001_init.sql")),
    ("002_auth_users", include_str!("../../migrations/002_auth_users.sql")),
];

/// Applies each migration exactly once, each inside its own transaction.
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut conn = pool.acquire().await?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            name TEXT PRIMARY KEY, applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW())",
    )
    .await?;

    // Databases created by the old runner already hold 001 but have no record of it.
    conn.execute(
        "INSERT INTO schema_migrations (name)
         SELECT '001_init' WHERE to_regclass('public.users') IS NOT NULL
         ON CONFLICT DO NOTHING",
    )
    .await?;

    for (name, sql) in MIGRATIONS {
        let mut tx = sqlx::Connection::begin(&mut *conn).await?;
        let done: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE name = $1)")
                .bind(name)
                .fetch_one(&mut *tx)
                .await?;
        if !done {
            // A plain &str runs through the simple protocol, so many statements are fine.
            (&mut *tx).execute(*sql).await?;
            sqlx::query("INSERT INTO schema_migrations (name) VALUES ($1)")
                .bind(name)
                .execute(&mut *tx)
                .await?;
            tracing::info!("Applied migration {}", name);
        }
        tx.commit().await?;
    }
    Ok(())
}
