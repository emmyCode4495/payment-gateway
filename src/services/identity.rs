//! Helpers shared by the auth, self-service and admin endpoints.

use redis::aio::ConnectionManager;
use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

use crate::domain::{User, USER_COLUMNS};
use crate::error::{AppError, AppResult};
use crate::security;

pub async fn find_user(db: impl PgExecutor<'_>, id: Uuid) -> AppResult<User> {
    sqlx::query_as::<_, User>(&format!("SELECT {USER_COLUMNS} FROM users WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found".into()))
}

pub async fn audit(
    db: impl PgExecutor<'_>,
    user_id: Uuid,
    actor_id: Uuid,
    action: &str,
    details: serde_json::Value,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO audit_logs (entity_type, entity_id, action, actor_id, new_values)
         VALUES ('user', $1, $2, $3, $4)",
    )
    .bind(user_id)
    .bind(action)
    .bind(actor_id)
    .bind(details)
    .execute(db)
    .await?;
    Ok(())
}

pub fn normalize_email(email: &str) -> AppResult<String> {
    let e = email.trim().to_lowercase();
    let valid = e.len() <= 255
        && !e.contains(char::is_whitespace)
        && e.split_once('@')
            .is_some_and(|(l, d)| !l.is_empty() && d.contains('.') && !d.contains('@'));
    if valid {
        Ok(e)
    } else {
        Err(AppError::Validation("Invalid email address".into()))
    }
}

pub fn clean_name(name: &str) -> AppResult<String> {
    let n = name.trim();
    if (2..=255).contains(&n.chars().count()) {
        Ok(n.to_string())
    } else {
        Err(AppError::Validation("full_name must be 2-255 characters".into()))
    }
}

pub fn clean_phone(phone: Option<&str>) -> AppResult<Option<String>> {
    let Some(p) = phone.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    let digits = p.strip_prefix('+').unwrap_or(p);
    if (7..=15).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit()) {
        Ok(Some(p.to_string()))
    } else {
        Err(AppError::Validation("phone must be 7-15 digits, optionally starting with +".into()))
    }
}

pub fn map_email_taken(e: sqlx::Error) -> AppError {
    match &e {
        sqlx::Error::Database(db) if db.constraint().is_some_and(|c| c.starts_with("users_email")) => {
            AppError::Conflict("Email already registered".into())
        }
        _ => e.into(),
    }
}

/// Fixed-window counter in Redis.
pub async fn rate_limit(redis: &ConnectionManager, key: &str, max: i64, window_secs: i64) -> AppResult<()> {
    let mut conn = redis.clone();
    let key = format!("rate:{key}");
    // SET NX first, so the counter can never exist without an expiry.
    let (_, count): (Option<String>, i64) = redis::pipe()
        .atomic()
        .cmd("SET").arg(&key).arg(0).arg("EX").arg(window_secs).arg("NX")
        .cmd("INCR").arg(&key)
        .query_async(&mut conn)
        .await?;
    if count > max {
        return Err(AppError::RateLimited);
    }
    Ok(())
}

pub async fn revoke_sessions(db: impl PgExecutor<'_>, user_id: Uuid, keep: Option<Uuid>) -> AppResult<()> {
    sqlx::query(
        "UPDATE sessions SET revoked_at = NOW()
         WHERE user_id = $1 AND revoked_at IS NULL AND ($2::uuid IS NULL OR id <> $2)",
    )
    .bind(user_id)
    .bind(keep)
    .execute(db)
    .await?;
    Ok(())
}

/// Creates a fresh 6-digit code, cancelling any earlier one for the same purpose.
pub async fn issue_code(pool: &PgPool, key: &str, user_id: Uuid, purpose: &str, minutes: i32) -> AppResult<String> {
    let code = security::random_otp();
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE one_time_codes SET used_at = NOW() WHERE user_id = $1 AND purpose = $2 AND used_at IS NULL")
        .bind(user_id)
        .bind(purpose)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO one_time_codes (user_id, purpose, code_hash, expires_at)
         VALUES ($1, $2, $3, NOW() + make_interval(mins => $4))",
    )
    .bind(user_id)
    .bind(purpose)
    .bind(security::keyed_hash(key, &code))
    .bind(minutes)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(code)
}

/// Each try is counted before comparing, so parallel guesses cannot beat the limit of 5.
pub async fn consume_code(pool: &PgPool, key: &str, user_id: Uuid, purpose: &str, code: &str) -> AppResult<()> {
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "UPDATE one_time_codes SET attempts = attempts + 1
         WHERE user_id = $1 AND purpose = $2 AND used_at IS NULL
           AND expires_at > NOW() AND attempts < 5
         RETURNING id, code_hash",
    )
    .bind(user_id)
    .bind(purpose)
    .fetch_optional(pool)
    .await?;

    let (id, hash) = row.ok_or(AppError::InvalidCode)?;
    if hash != security::keyed_hash(key, code.trim()) {
        return Err(AppError::InvalidCode);
    }
    let used = sqlx::query("UPDATE one_time_codes SET used_at = NOW() WHERE id = $1 AND used_at IS NULL")
        .bind(id)
        .execute(pool)
        .await?;
    if used.rows_affected() != 1 {
        return Err(AppError::InvalidCode);
    }
    Ok(())
}

/// Checks the password of an already signed-in user before a sensitive action.
pub async fn require_password(
    pool: &PgPool,
    redis: &ConnectionManager,
    user_id: Uuid,
    password: &str,
) -> AppResult<()> {
    rate_limit(redis, &format!("reauth:{user_id}"), 10, 900).await?;
    let hash: Option<String> = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    let hash = hash.ok_or(AppError::InvalidCredentials)?;
    if security::verify_secret(password.to_string(), hash).await? {
        Ok(())
    } else {
        Err(AppError::InvalidCredentials)
    }
}

/// Transaction PIN: 5 wrong tries locks it for 30 minutes.
pub async fn require_pin(pool: &PgPool, user_id: Uuid, pin: &str) -> AppResult<()> {
    let row: Option<(Option<String>,)> = sqlx::query_as(
        "UPDATE users SET
            pin_failed_count = CASE WHEN pin_locked_until <= NOW() THEN 1 ELSE pin_failed_count + 1 END,
            pin_locked_until = CASE
                WHEN pin_locked_until <= NOW() THEN NULL
                WHEN pin_failed_count + 1 >= 5 THEN NOW() + INTERVAL '30 minutes'
                ELSE NULL END
         WHERE id = $1 AND (pin_locked_until IS NULL OR pin_locked_until <= NOW())
         RETURNING pin_hash",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;

    let (hash,) = row.ok_or(AppError::RateLimited)?;
    let hash = hash.ok_or_else(|| AppError::Forbidden("Set a transaction PIN first".into()))?;
    if !security::verify_secret(pin.to_string(), hash).await? {
        return Err(AppError::Forbidden("Incorrect transaction PIN".into()));
    }
    sqlx::query("UPDATE users SET pin_failed_count = 0, pin_locked_until = NULL WHERE id = $1")
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}
