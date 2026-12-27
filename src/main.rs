mod api;
mod domain;
mod error;
mod infra;
mod security;
mod services;

use std::net::SocketAddr;
use std::sync::Arc;

use redis::aio::ConnectionManager;
use sqlx::PgPool;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use crate::api::create_router;
use crate::infra::{create_pool, create_redis, Config};

/// Shared application state injected into every handler.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub redis: ConnectionManager,
    pub config: Arc<Config>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Logging
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "payment_infra=debug,tower_http=info,sqlx=warn".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    // Config
    let config = Config::from_env().expect("Failed to load configuration");
    tracing::info!("Starting payment_infra on {}:{}", config.host, config.port);

    // Database
    let pool = create_pool(&config.database_url)
        .await
        .expect("Failed to connect to PostgreSQL");
    tracing::info!("Connected to PostgreSQL");

    // A half-migrated database is dangerous, so any failure stops startup.
    infra::db::run_migrations(&pool).await?;
    bootstrap_admin(&pool, &config).await?;

    // Redis
    let redis = create_redis(&config.redis_url)
        .await
        .expect("Failed to connect to Redis");
    tracing::info!("Connected to Redis");

    let state = AppState {
        pool,
        redis,
        config: Arc::new(config.clone()),
    };

    let app = create_router(state);

    let addr: SocketAddr = format!("{}:{}", config.host, config.port)
        .parse()
        .expect("Invalid address");

    tracing::info!("Listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;

    Ok(())
}

/// Creates the first super_admin from the environment, once.
async fn bootstrap_admin(pool: &PgPool, config: &Config) -> anyhow::Result<()> {
    let (Some(email), Some(password)) = (&config.bootstrap_admin_email, &config.bootstrap_admin_password) else {
        return Ok(());
    };
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE role = 'super_admin')")
        .fetch_one(pool)
        .await?;
    if exists {
        return Ok(());
    }
    security::validate_password(password)?;
    let hash = security::hash_secret(password.clone()).await?;
    sqlx::query(
        "INSERT INTO users (email, full_name, password_hash, role, email_verified_at)
         VALUES ($1, 'Super Admin', $2, 'super_admin', NOW())",
    )
    .bind(services::identity::normalize_email(email)?)
    .bind(hash)
    .execute(pool)
    .await?;
    tracing::warn!("Created first super_admin: {}", email);
    Ok(())
}
