//! Request guards. Adding one of these types to a handler's arguments protects it.

use axum::{async_trait, extract::{ConnectInfo, FromRequestParts}, http::{header, request::Parts}};
use std::net::SocketAddr;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::{security, AppState};

/// Caller's IP and device, for sessions and rate limits.
pub struct Client {
    pub ip: String,
    pub user_agent: String,
}

#[async_trait]
impl FromRequestParts<AppState> for Client {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _: &AppState) -> AppResult<Self> {
        // Behind a reverse proxy, replace this with the proxy's trusted forwarded header.
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip().to_string())
            .unwrap_or_default();
        let user_agent = parts
            .headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .chars()
            .take(255)
            .collect();
        Ok(Self { ip, user_agent })
    }
}

fn bearer(parts: &Parts) -> AppResult<&str> {
    parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(AppError::Unauthorized)
}

/// A signed-in person.
pub struct AuthUser {
    pub id: Uuid,
    pub session_id: Uuid,
    pub role: String,
    pub email_verified: bool,
}

#[async_trait]
impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> AppResult<Self> {
        let claims = security::read_jwt(&state.config.jwt_secret, bearer(parts)?, "access")?;
        // Checked on every request so logout and suspension take effect immediately,
        // not when the 15-minute token runs out.
        let (role, verified): (String, bool) = sqlx::query_as(
            "SELECT u.role, u.email_verified_at IS NOT NULL
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.id = $1 AND u.id = $2 AND s.revoked_at IS NULL
               AND s.expires_at > NOW() AND u.status = 'active'",
        )
        .bind(claims.sid)
        .bind(claims.sub)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(AppError::Unauthorized)?;

        Ok(Self { id: claims.sub, session_id: claims.sid, role, email_verified: verified })
    }
}

impl AuthUser {
    pub fn require_role(&self, allowed: &[&str]) -> AppResult<()> {
        if allowed.contains(&self.role.as_str()) {
            Ok(())
        } else {
            Err(AppError::Forbidden("You do not have permission to do this".into()))
        }
    }

    pub fn require_verified(&self) -> AppResult<()> {
        if self.email_verified {
            Ok(())
        } else {
            Err(AppError::Forbidden("Verify your email first".into()))
        }
    }
}

/// A merchant's server calling with a secret key (sk_test_... / sk_live_...).
pub struct ApiKeyAuth {
    pub user_id: Uuid,
    pub mode: String,
}

#[async_trait]
impl FromRequestParts<AppState> for ApiKeyAuth {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> AppResult<Self> {
        let hash = security::sha256_hex(bearer(parts)?);
        let (user_id, mode): (Uuid, String) = sqlx::query_as(
            "UPDATE api_keys k SET last_used_at = NOW() FROM users u
             WHERE k.key_hash = $1 AND k.revoked_at IS NULL
               AND u.id = k.user_id AND u.status = 'active' AND u.role = 'merchant'
             RETURNING k.user_id, k.mode",
        )
        .bind(hash)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(AppError::Unauthorized)?;
        Ok(Self { user_id, mode })
    }
}
