use crate::error::{AppError, AppResult};
use redis::aio::ConnectionManager;
use redis::AsyncCommands;
use serde::{de::DeserializeOwned, Serialize};
use sqlx::PgPool;

const IDEMPOTENCY_TTL_SECS: u64 = 24 * 60 * 60; // 24 hours

/// Idempotency guard.
/// Checks Redis first (fast path), falls back to Postgres.
/// Stores the final response so retries return the original result.
pub struct IdempotencyService {
    redis: ConnectionManager,
    pool: PgPool,
}

impl IdempotencyService {
    pub fn new(redis: ConnectionManager, pool: PgPool) -> Self {
        Self { redis, pool }
    }

    /// Try to claim an idempotency key.
    /// Returns Ok(None) if we successfully claimed it (first request).
    /// Returns Ok(Some(cached_response)) if the key already exists.
    /// Returns Err on conflict (same key, different payload hash).
    pub async fn begin<T: DeserializeOwned + Serialize>(
        &self,
        key: &str,
        request_hash: &str,
    ) -> AppResult<Option<T>> {
        let redis_key = format!("idempotency:{}", key);

        // Fast path: Redis
        let mut conn = self.redis.clone();
        let existing: Option<String> = conn.get(&redis_key).await?;

        if let Some(raw) = existing {
            let stored: IdempotencyRecord = serde_json::from_str(&raw)
                .map_err(|e| AppError::Internal(format!("Corrupt idempotency cache: {}", e)))?;

            if stored.request_hash != request_hash {
                return Err(AppError::IdempotencyConflict);
            }

            let response: T = serde_json::from_value(stored.response)
                .map_err(|e| AppError::Internal(format!("Corrupt response: {}", e)))?;
            return Ok(Some(response));
        }

        // Slow path / claim: Postgres (source of truth)
        let result = sqlx::query_as::<_, (String, Option<serde_json::Value>)>(
            r#"
            INSERT INTO idempotency_keys (key, request_hash, expires_at)
            VALUES ($1, $2, NOW() + INTERVAL '24 hours')
            ON CONFLICT (key) DO UPDATE SET key = EXCLUDED.key
            RETURNING request_hash, response_body
            "#,
        )
        .bind(key)
        .bind(request_hash)
        .fetch_one(&self.pool)
        .await?;

        let (existing_hash, response_body) = result;

        if existing_hash != request_hash {
            return Err(AppError::IdempotencyConflict);
        }

        if let Some(body) = response_body {
            let response: T = serde_json::from_value(body)
                .map_err(|e| AppError::Internal(format!("Corrupt response: {}", e)))?;
            // Warm Redis
            let _ = self.cache_response(key, request_hash, &response).await;
            return Ok(Some(response));
        }

        // We own the key now
        Ok(None)
    }

    pub async fn complete<T: Serialize>(
        &self,
        key: &str,
        request_hash: &str,
        status_code: i32,
        response: &T,
    ) -> AppResult<()> {
        let body = serde_json::to_value(response)
            .map_err(|e| AppError::Internal(e.to_string()))?;

        sqlx::query(
            r#"
            UPDATE idempotency_keys
            SET response_code = $2, response_body = $3
            WHERE key = $1
            "#,
        )
        .bind(key)
        .bind(status_code)
        .bind(&body)
        .execute(&self.pool)
        .await?;

        self.cache_response(key, request_hash, response).await?;
        Ok(())
    }

    async fn cache_response<T: Serialize>(
        &self,
        key: &str,
        request_hash: &str,
        response: &T,
    ) -> AppResult<()> {
        let record = IdempotencyRecord {
            request_hash: request_hash.to_string(),
            response: serde_json::to_value(response)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        };
        let raw = serde_json::to_string(&record)
            .map_err(|e| AppError::Internal(e.to_string()))?;

        let redis_key = format!("idempotency:{}", key);
        let mut conn = self.redis.clone();
        let _: () = conn
            .set_ex(redis_key, raw, IDEMPOTENCY_TTL_SECS)
            .await?;
        Ok(())
    }
}

#[derive(Serialize, serde::Deserialize)]
struct IdempotencyRecord {
    request_hash: String,
    response: serde_json::Value,
}

/// Simple hash for request bodies.
/// In production use a real cryptographic hash of the canonical JSON.
pub fn hash_request(body: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    body.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}
