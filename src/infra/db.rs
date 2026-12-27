use sqlx::postgres::{PgPool, PgPoolOptions};
use std::time::Duration;

pub async fn create_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(5))
        .idle_timeout(Duration::from_secs(300))
        .connect(database_url)
        .await
}

/// Run the init migration.
/// sqlx::query() only accepts a single statement, so we split the file.
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::Error> {
    let sql = include_str!("../../migrations/001_init.sql");

    // Split on semicolons, keep non-empty statements
    for statement in sql.split(';') {
        let trimmed = statement.trim();
        // Skip empty or comment-only chunks
        if trimmed.is_empty() || trimmed.starts_with("--") && !trimmed.contains('\n') {
            continue;
        }
        // Skip pure comment blocks
        let without_comments: String = trimmed
            .lines()
            .filter(|l| !l.trim().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string();
        if without_comments.is_empty() {
            continue;
        }

        sqlx::query(trimmed).execute(pool).await?;
    }

    Ok(())
}
