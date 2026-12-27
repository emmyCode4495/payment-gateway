//! Public authentication endpoints.

use axum::{extract::State, Json};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::api::extract::{AuthUser, Client};
use crate::domain::*;
use crate::error::{AppError, AppResult};
use crate::security::{self, ACCESS_TTL_SECS};
use crate::services::identity::*;
use crate::AppState;

type Reply = AppResult<Json<ApiResponse<Value>>>;
const SESSION_DAYS: i32 = 30;

fn ok(data: Value) -> Reply {
    Ok(Json(ApiResponse::ok(data)))
}

/// Stands in for the email/SMS provider.
pub fn deliver_code(state: &AppState, email: &str, purpose: &str, code: &str, data: &mut Value) {
    if state.config.expose_dev_otps {
        tracing::info!("DEV {} code for {}: {}", purpose, email, code);
        data["dev_code"] = json!(code);
    }
}

async fn start_session(state: &AppState, user_id: Uuid, client: &Client) -> AppResult<Value> {
    let refresh = security::random_token();
    let session_id: Uuid = sqlx::query_scalar(
        "INSERT INTO sessions (user_id, refresh_hash, ip_address, user_agent, expires_at)
         VALUES ($1, $2, $3, $4, NOW() + make_interval(days => $5)) RETURNING id",
    )
    .bind(user_id)
    .bind(security::sha256_hex(&refresh))
    .bind(&client.ip)
    .bind(&client.user_agent)
    .bind(SESSION_DAYS)
    .fetch_one(&state.pool)
    .await?;
    sqlx::query("UPDATE users SET last_login_at = NOW(), failed_login_count = 0, locked_until = NULL WHERE id = $1")
        .bind(user_id)
        .execute(&state.pool)
        .await?;
    audit(&state.pool, user_id, user_id, "logged_in", json!({ "ip": client.ip })).await?;
    tokens(state, user_id, session_id, refresh).await
}

async fn tokens(state: &AppState, user_id: Uuid, session_id: Uuid, refresh: String) -> AppResult<Value> {
    let access = security::sign_jwt(&state.config.jwt_secret, user_id, session_id, "access", ACCESS_TTL_SECS)?;
    Ok(json!({
        "access_token": access,
        "refresh_token": refresh,
        "token_type": "Bearer",
        "expires_in": ACCESS_TTL_SECS,
        "user": find_user(&state.pool, user_id).await?,
    }))
}

pub async fn register(State(state): State<AppState>, client: Client, Json(req): Json<RegisterRequest>) -> Reply {
    rate_limit(&state.redis, &format!("register:{}", client.ip), 20, 3600).await?;
    let email = normalize_email(&req.email)?;
    let name = clean_name(&req.full_name)?;
    let phone = clean_phone(req.phone.as_deref())?;
    security::validate_password(&req.password)?;
    let role = match req.account_type.as_deref() {
        None | Some("user") => "user",
        Some("merchant") => "merchant",
        Some(_) => return Err(AppError::Validation("account_type must be user or merchant".into())),
    };
    let hash = security::hash_secret(req.password).await?;

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (email, full_name, phone, password_hash, role, password_changed_at)
         VALUES ($1, $2, $3, $4, $5, NOW()) RETURNING id",
    )
    .bind(&email)
    .bind(name)
    .bind(phone)
    .bind(hash)
    .bind(role)
    .fetch_one(&state.pool)
    .await
    .map_err(map_email_taken)?;
    audit(&state.pool, id, id, "registered", json!({ "role": role })).await?;

    let code = issue_code(&state.pool, &state.config.app_encryption_key, id, "verify_email", 15).await?;
    let mut data = json!({ "user": find_user(&state.pool, id).await? });
    deliver_code(&state, &email, "verify_email", &code, &mut data);
    ok(data)
}

async fn id_by_email(state: &AppState, email: &str) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar("SELECT id FROM users WHERE lower(email) = $1 AND status <> 'closed'")
        .bind(email.trim().to_lowercase())
        .fetch_optional(&state.pool)
        .await?)
}

pub async fn verify_email(State(state): State<AppState>, Json(req): Json<VerifyEmailRequest>) -> Reply {
    let id = id_by_email(&state, &req.email).await?.ok_or(AppError::InvalidCode)?;
    consume_code(&state.pool, &state.config.app_encryption_key, id, "verify_email", &req.code).await?;
    sqlx::query("UPDATE users SET email_verified_at = COALESCE(email_verified_at, NOW()), updated_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    audit(&state.pool, id, id, "email_verified", json!({})).await?;
    ok(json!({ "message": "Email verified" }))
}

/// Same answer whether or not the address exists, so it cannot be used to find accounts.
async fn send_code(state: &AppState, email: &str, purpose: &str) -> Reply {
    let email = normalize_email(email)?;
    rate_limit(&state.redis, &format!("{purpose}:{email}"), 3, 900).await?;
    let mut data = json!({ "message": "If the account exists, a code has been sent" });
    if let Some(id) = id_by_email(state, &email).await? {
        let code = issue_code(&state.pool, &state.config.app_encryption_key, id, purpose, 15).await?;
        deliver_code(state, &email, purpose, &code, &mut data);
    }
    ok(data)
}

pub async fn resend_verification(State(state): State<AppState>, Json(req): Json<EmailRequest>) -> Reply {
    send_code(&state, &req.email, "verify_email").await
}

pub async fn forgot_password(State(state): State<AppState>, Json(req): Json<EmailRequest>) -> Reply {
    send_code(&state, &req.email, "reset_password").await
}

pub async fn reset_password(State(state): State<AppState>, Json(req): Json<ResetPasswordRequest>) -> Reply {
    security::validate_password(&req.new_password)?;
    let id = id_by_email(&state, &req.email).await?.ok_or(AppError::InvalidCode)?;
    consume_code(&state.pool, &state.config.app_encryption_key, id, "reset_password", &req.code).await?;
    let hash = security::hash_secret(req.new_password).await?;
    let mut tx = state.pool.begin().await?;
    // Receiving the code also proves the user owns the mailbox.
    sqlx::query(
        "UPDATE users SET password_hash = $2, password_changed_at = NOW(), failed_login_count = 0,
         locked_until = NULL, email_verified_at = COALESCE(email_verified_at, NOW()), updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    revoke_sessions(&mut *tx, id, None).await?;
    audit(&mut *tx, id, id, "password_reset", json!({})).await?;
    tx.commit().await?;
    ok(json!({ "message": "Password changed. Sign in again" }))
}

pub async fn login(State(state): State<AppState>, client: Client, Json(req): Json<LoginRequest>) -> Reply {
    let email = req.email.trim().to_lowercase();
    rate_limit(&state.redis, &format!("login_ip:{}", client.ip), 60, 900).await?;
    rate_limit(&state.redis, &format!("login:{}:{}", email, client.ip), 10, 900).await?;

    let row: Option<(Uuid, Option<String>, String, bool, bool)> = sqlx::query_as(
        "SELECT id, password_hash, status, totp_enabled, COALESCE(locked_until > NOW(), false)
         FROM users WHERE lower(email) = $1",
    )
    .bind(&email)
    .fetch_optional(&state.pool)
    .await?;

    let Some((id, Some(hash), status, totp, locked)) = row else {
        // Spend the same time as a real check, so timing does not reveal accounts.
        let _ = security::hash_secret(req.password).await?;
        return Err(AppError::InvalidCredentials);
    };
    let correct = security::verify_secret(req.password, hash).await?;
    if locked {
        return Err(AppError::InvalidCredentials);
    }
    if !correct {
        sqlx::query(
            "UPDATE users SET
               failed_login_count = CASE WHEN failed_login_count >= 4 THEN 0 ELSE failed_login_count + 1 END,
               locked_until = CASE WHEN failed_login_count >= 4 THEN NOW() + INTERVAL '15 minutes' ELSE locked_until END
             WHERE id = $1",
        )
        .bind(id)
        .execute(&state.pool)
        .await?;
        audit(&state.pool, id, id, "login_failed", json!({ "ip": client.ip })).await?;
        return Err(AppError::InvalidCredentials);
    }
    // Only someone who knows the password learns the account state.
    if status != "active" {
        return Err(AppError::Forbidden(format!("Account is {status}. Contact support")));
    }
    if totp {
        let challenge = security::sign_jwt(&state.config.jwt_secret, id, Uuid::nil(), "2fa", 300)?;
        return ok(json!({ "two_factor_required": true, "challenge_token": challenge }));
    }
    ok(start_session(&state, id, &client).await?)
}

pub async fn login_2fa(State(state): State<AppState>, client: Client, Json(req): Json<TwoFactorLoginRequest>) -> Reply {
    let claims = security::read_jwt(&state.config.jwt_secret, &req.challenge_token, "2fa")?;
    let id = claims.sub;
    rate_limit(&state.redis, &format!("2fa:{id}"), 5, 300).await?;
    let secret: String = sqlx::query_scalar(
        "SELECT totp_secret_enc FROM users WHERE id = $1 AND status = 'active' AND totp_enabled",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::Unauthorized)?;

    let secret = security::decrypt(&state.config.app_encryption_key, &secret)?;
    let used = if let Some(step) = security::totp_match(&secret, req.code.trim()) {
        // Each authenticator code works once.
        sqlx::query("UPDATE users SET totp_last_step = $2 WHERE id = $1 AND COALESCE(totp_last_step, 0) < $2")
            .bind(id)
            .bind(step)
            .execute(&state.pool)
            .await?
    } else {
        sqlx::query("UPDATE recovery_codes SET used_at = NOW() WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL")
            .bind(id)
            .bind(security::sha256_hex(req.code.trim()))
            .execute(&state.pool)
            .await?
    };
    if used.rows_affected() != 1 {
        return Err(AppError::InvalidCode);
    }
    ok(start_session(&state, id, &client).await?)
}

/// Every refresh replaces the token. Presenting an old one means a copy exists, so kill the session.
pub async fn refresh(State(state): State<AppState>, Json(req): Json<RefreshRequest>) -> Reply {
    let old = security::sha256_hex(&req.refresh_token);
    let new_token = security::random_token();
    let row: Option<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE sessions s SET previous_refresh_hash = s.refresh_hash, refresh_hash = $2, last_used_at = NOW()
         FROM users u
         WHERE s.refresh_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > NOW()
           AND u.id = s.user_id AND u.status = 'active'
         RETURNING s.id, s.user_id",
    )
    .bind(&old)
    .bind(security::sha256_hex(&new_token))
    .fetch_optional(&state.pool)
    .await?;

    let Some((session_id, user_id)) = row else {
        sqlx::query("UPDATE sessions SET revoked_at = NOW() WHERE previous_refresh_hash = $1 AND revoked_at IS NULL")
            .bind(&old)
            .execute(&state.pool)
            .await?;
        return Err(AppError::Unauthorized);
    };
    ok(tokens(&state, user_id, session_id, new_token).await?)
}

pub async fn logout(State(state): State<AppState>, auth: AuthUser) -> Reply {
    sqlx::query("UPDATE sessions SET revoked_at = NOW() WHERE id = $1")
        .bind(auth.session_id)
        .execute(&state.pool)
        .await?;
    ok(json!({ "message": "Logged out" }))
}

pub async fn logout_all(State(state): State<AppState>, auth: AuthUser) -> Reply {
    revoke_sessions(&state.pool, auth.id, None).await?;
    audit(&state.pool, auth.id, auth.id, "logged_out_everywhere", json!({})).await?;
    ok(json!({ "message": "Logged out on all devices" }))
}
