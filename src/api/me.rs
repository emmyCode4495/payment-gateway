//! What a signed-in person can do to their own account.

use axum::{extract::{Path, State}, Json};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::api::extract::{ApiKeyAuth, AuthUser};
use crate::domain::*;
use crate::error::{AppError, AppResult};
use crate::security;
use crate::services::account::close_account;
use crate::services::identity::*;
use crate::AppState;

type Reply<T = Value> = AppResult<Json<ApiResponse<T>>>;

fn ok<T: serde::Serialize>(data: T) -> Reply<T> {
    Ok(Json(ApiResponse::ok(data)))
}

pub async fn profile(State(s): State<AppState>, auth: AuthUser) -> Reply<User> {
    ok(find_user(&s.pool, auth.id).await?)
}

/// Email is not editable here: changing a login identity goes through support.
pub async fn update_profile(State(s): State<AppState>, auth: AuthUser, Json(req): Json<UpdateProfileRequest>) -> Reply<User> {
    let name = req.full_name.as_deref().map(clean_name).transpose()?;
    let phone = clean_phone(req.phone.as_deref())?;
    sqlx::query("UPDATE users SET full_name = COALESCE($2, full_name), phone = COALESCE($3, phone), updated_at = NOW() WHERE id = $1")
        .bind(auth.id)
        .bind(&name)
        .bind(&phone)
        .execute(&s.pool)
        .await?;
    audit(&s.pool, auth.id, auth.id, "profile_updated", json!({ "full_name": name, "phone": phone })).await?;
    ok(find_user(&s.pool, auth.id).await?)
}

pub async fn change_password(State(s): State<AppState>, auth: AuthUser, Json(req): Json<ChangePasswordRequest>) -> Reply {
    security::validate_password(&req.new_password)?;
    require_password(&s.pool, &s.redis, auth.id, &req.current_password).await?;
    let hash = security::hash_secret(req.new_password).await?;
    sqlx::query("UPDATE users SET password_hash = $2, password_changed_at = NOW(), updated_at = NOW() WHERE id = $1")
        .bind(auth.id)
        .bind(hash)
        .execute(&s.pool)
        .await?;
    revoke_sessions(&s.pool, auth.id, Some(auth.session_id)).await?;
    audit(&s.pool, auth.id, auth.id, "password_changed", json!({})).await?;
    ok(json!({ "message": "Password changed. Other devices were signed out" }))
}

pub async fn set_pin(State(s): State<AppState>, auth: AuthUser, Json(req): Json<SetPinRequest>) -> Reply {
    auth.require_verified()?;
    if req.pin.len() != 4 || !req.pin.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::Validation("PIN must be 4 digits".into()));
    }
    require_password(&s.pool, &s.redis, auth.id, &req.password).await?;
    let hash = security::hash_secret(req.pin).await?;
    sqlx::query("UPDATE users SET pin_hash = $2, pin_failed_count = 0, pin_locked_until = NULL, updated_at = NOW() WHERE id = $1")
        .bind(auth.id)
        .bind(hash)
        .execute(&s.pool)
        .await?;
    audit(&s.pool, auth.id, auth.id, "pin_set", json!({})).await?;
    ok(json!({ "message": "Transaction PIN set" }))
}

pub async fn sessions(State(s): State<AppState>, auth: AuthUser) -> Reply<Vec<Session>> {
    ok(sqlx::query_as::<_, Session>(
        "SELECT id, ip_address, user_agent, created_at, last_used_at, expires_at FROM sessions
         WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > NOW() ORDER BY last_used_at DESC",
    )
    .bind(auth.id)
    .fetch_all(&s.pool)
    .await?)
}

pub async fn revoke_session(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>) -> Reply {
    let res = sqlx::query("UPDATE sessions SET revoked_at = NOW() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL")
        .bind(id)
        .bind(auth.id)
        .execute(&s.pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("Session not found".into()));
    }
    ok(json!({ "message": "Session revoked" }))
}

pub async fn activity(State(s): State<AppState>, auth: AuthUser) -> Reply<Vec<AuditEntry>> {
    ok(sqlx::query_as::<_, AuditEntry>(
        "SELECT action, actor_id, new_values AS details, created_at FROM audit_logs
         WHERE entity_type = 'user' AND entity_id = $1 ORDER BY created_at DESC LIMIT 50",
    )
    .bind(auth.id)
    .fetch_all(&s.pool)
    .await?)
}

pub async fn close(State(s): State<AppState>, auth: AuthUser, Json(req): Json<PasswordConfirmation>) -> Reply {
    require_password(&s.pool, &s.redis, auth.id, &req.password).await?;
    close_account(&s.pool, auth.id, auth.id, "Closed by owner").await?;
    ok(json!({ "message": "Account closed" }))
}

// ---- Two-factor authentication ----

pub async fn totp_setup(State(s): State<AppState>, auth: AuthUser, Json(req): Json<PasswordConfirmation>) -> Reply {
    auth.require_verified()?;
    require_password(&s.pool, &s.redis, auth.id, &req.password).await?;
    let user = find_user(&s.pool, auth.id).await?;
    if user.totp_enabled {
        return Err(AppError::Conflict("2FA is already enabled".into()));
    }
    let secret: [u8; 20] = rand::random();
    let base32 = data_encoding::BASE32_NOPAD.encode(&secret);
    sqlx::query("UPDATE users SET totp_secret_enc = $2 WHERE id = $1")
        .bind(auth.id)
        .bind(security::encrypt(&s.config.app_encryption_key, &secret)?)
        .execute(&s.pool)
        .await?;
    ok(json!({
        "secret": base32,
        "otpauth_url": format!("otpauth://totp/PaymentInfra:{}?secret={}&issuer=PaymentInfra", user.email.replace('@', "%40"), base32),
    }))
}

async fn check_totp(s: &AppState, user_id: Uuid, code: &str) -> AppResult<()> {
    rate_limit(&s.redis, &format!("2fa:{user_id}"), 5, 300).await?;
    let enc: Option<String> = sqlx::query_scalar("SELECT totp_secret_enc FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&s.pool)
        .await?;
    let enc = enc.ok_or_else(|| AppError::Validation("Run 2FA setup first".into()))?;
    let secret = security::decrypt(&s.config.app_encryption_key, &enc)?;
    security::totp_match(&secret, code.trim()).map(|_| ()).ok_or(AppError::InvalidCode)
}

/// Turns 2FA on only after the app proves it has the secret. Recovery codes are shown once.
pub async fn totp_enable(State(s): State<AppState>, auth: AuthUser, Json(req): Json<CodeRequest>) -> Reply {
    if find_user(&s.pool, auth.id).await?.totp_enabled {
        return Err(AppError::Conflict("2FA is already enabled".into()));
    }
    check_totp(&s, auth.id, &req.code).await?;
    let codes: Vec<String> = (0..8).map(|_| security::random_token()[..12].to_string()).collect();
    let mut tx = s.pool.begin().await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1").bind(auth.id).execute(&mut *tx).await?;
    for code in &codes {
        sqlx::query("INSERT INTO recovery_codes (user_id, code_hash) VALUES ($1, $2)")
            .bind(auth.id)
            .bind(security::sha256_hex(code))
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE users SET totp_enabled = true, updated_at = NOW() WHERE id = $1").bind(auth.id).execute(&mut *tx).await?;
    revoke_sessions(&mut *tx, auth.id, Some(auth.session_id)).await?;
    audit(&mut *tx, auth.id, auth.id, "2fa_enabled", json!({})).await?;
    tx.commit().await?;
    ok(json!({ "recovery_codes": codes }))
}

pub async fn totp_disable(State(s): State<AppState>, auth: AuthUser, Json(req): Json<CodeRequest>) -> Reply {
    check_totp(&s, auth.id, &req.code).await?;
    sqlx::query("UPDATE users SET totp_enabled = false, totp_secret_enc = NULL, totp_last_step = NULL, updated_at = NOW() WHERE id = $1")
        .bind(auth.id)
        .execute(&s.pool)
        .await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1").bind(auth.id).execute(&s.pool).await?;
    audit(&s.pool, auth.id, auth.id, "2fa_disabled", json!({})).await?;
    ok(json!({ "message": "2FA disabled" }))
}

// ---- KYC ----

pub async fn submit_kyc(State(s): State<AppState>, auth: AuthUser, Json(req): Json<KycRequest>) -> Reply<KycSubmission> {
    auth.require_verified()?;
    let id_type = req.id_type.to_lowercase();
    if !["bvn", "nin"].contains(&id_type.as_str()) {
        return Err(AppError::Validation("id_type must be bvn or nin".into()));
    }
    if req.id_number.len() != 11 || !req.id_number.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::Validation("id_number must be 11 digits".into()));
    }
    if req.address.trim().len() < 5 {
        return Err(AppError::Validation("address is too short".into()));
    }
    if find_user(&s.pool, auth.id).await?.kyc_tier > 0 {
        return Err(AppError::Conflict("Identity already verified".into()));
    }
    let sub = sqlx::query_as::<_, KycSubmission>(
        "INSERT INTO kyc_submissions (user_id, id_type, id_hash, id_last4, date_of_birth, address)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
    )
    .bind(auth.id)
    .bind(&id_type)
    .bind(security::keyed_hash(&s.config.app_encryption_key, &req.id_number))
    .bind(&req.id_number[7..])
    .bind(req.date_of_birth)
    .bind(req.address.trim())
    .fetch_one(&s.pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.constraint() == Some("kyc_one_pending") => {
            AppError::Conflict("A submission is already under review".into())
        }
        _ => e.into(),
    })?;
    audit(&s.pool, auth.id, auth.id, "kyc_submitted", json!({ "id_type": id_type })).await?;
    ok(sub)
}

pub async fn my_kyc(State(s): State<AppState>, auth: AuthUser) -> Reply<Vec<KycSubmission>> {
    ok(sqlx::query_as::<_, KycSubmission>("SELECT * FROM kyc_submissions WHERE user_id = $1 ORDER BY created_at DESC")
        .bind(auth.id)
        .fetch_all(&s.pool)
        .await?)
}

// ---- Merchant API keys ----

pub async fn create_api_key(State(s): State<AppState>, auth: AuthUser, Json(req): Json<CreateApiKeyRequest>) -> Reply {
    auth.require_role(&["merchant"])?;
    auth.require_verified()?;
    require_password(&s.pool, &s.redis, auth.id, &req.password).await?;
    if !["test", "live"].contains(&req.mode.as_str()) {
        return Err(AppError::Validation("mode must be test or live".into()));
    }
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(AppError::Validation("name must be 1-60 characters".into()));
    }
    if req.mode == "live" && find_user(&s.pool, auth.id).await?.kyc_tier < 1 {
        return Err(AppError::Forbidden("Complete KYC before creating live keys".into()));
    }
    let secret = format!("sk_{}_{}", req.mode, security::random_token());
    let key = sqlx::query_as::<_, ApiKey>(
        "INSERT INTO api_keys (user_id, name, mode, key_hash, last4) VALUES ($1, $2, $3, $4, $5) RETURNING *",
    )
    .bind(auth.id)
    .bind(name)
    .bind(&req.mode)
    .bind(security::sha256_hex(&secret))
    .bind(&secret[secret.len() - 4..])
    .fetch_one(&s.pool)
    .await?;
    audit(&s.pool, auth.id, auth.id, "api_key_created", json!({ "key_id": key.id, "mode": key.mode })).await?;
    ok(json!({ "key": key, "secret_key": secret, "note": "Store it now. It cannot be shown again" }))
}

pub async fn list_api_keys(State(s): State<AppState>, auth: AuthUser) -> Reply<Vec<ApiKey>> {
    auth.require_role(&["merchant"])?;
    ok(sqlx::query_as::<_, ApiKey>("SELECT * FROM api_keys WHERE user_id = $1 ORDER BY created_at DESC")
        .bind(auth.id)
        .fetch_all(&s.pool)
        .await?)
}

pub async fn revoke_api_key(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>) -> Reply {
    auth.require_role(&["merchant"])?;
    let res = sqlx::query("UPDATE api_keys SET revoked_at = NOW() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL")
        .bind(id)
        .bind(auth.id)
        .execute(&s.pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound("API key not found".into()));
    }
    audit(&s.pool, auth.id, auth.id, "api_key_revoked", json!({ "key_id": id })).await?;
    ok(json!({ "message": "Key revoked" }))
}

/// Lets a merchant's server check its secret key.
pub async fn integration_me(State(s): State<AppState>, key: ApiKeyAuth) -> Reply {
    let user = find_user(&s.pool, key.user_id).await?;
    ok(json!({ "merchant_id": user.id, "name": user.full_name, "mode": key.mode }))
}

