//! Staff endpoints.
//! support: read only. admin: manage customers. super_admin: also manage staff and roles.

use axum::{extract::{Path, Query, State}, Json};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::api::auth::deliver_code;
use crate::api::extract::AuthUser;
use crate::domain::*;
use crate::error::{AppError, AppResult};
use crate::services::account::close_account;
use crate::services::identity::*;
use crate::services::WalletService;
use crate::AppState;

type Reply<T = Value> = AppResult<Json<ApiResponse<T>>>;

const READERS: &[&str] = &["support", "admin", "super_admin"];
const WRITERS: &[&str] = &["admin", "super_admin"];
const PRIVILEGED: &[&str] = &["admin", "super_admin"];

fn ok<T: serde::Serialize>(data: T) -> Reply<T> {
    Ok(Json(ApiResponse::ok(data)))
}

/// The rules every admin write goes through.
async fn manageable(s: &AppState, actor: &AuthUser, target: Uuid) -> AppResult<User> {
    actor.require_role(WRITERS)?;
    if actor.id == target {
        return Err(AppError::Forbidden("You cannot do this to your own account".into()));
    }
    let user = find_user(&s.pool, target).await?;
    if PRIVILEGED.contains(&user.role.as_str()) {
        actor.require_role(&["super_admin"])?;
    }
    if user.status == "closed" {
        return Err(AppError::Conflict("Account is closed".into()));
    }
    Ok(user)
}

fn reason(r: &str) -> AppResult<&str> {
    let r = r.trim();
    if r.len() < 3 {
        Err(AppError::Validation("A reason is required".into()))
    } else {
        Ok(r)
    }
}

pub async fn create_user(State(s): State<AppState>, auth: AuthUser, Json(req): Json<AdminCreateUserRequest>) -> Reply {
    auth.require_role(WRITERS)?;
    let role = req.role.as_deref().unwrap_or("user");
    if !["user", "merchant", "support", "admin", "super_admin"].contains(&role) {
        return Err(AppError::Validation("Unknown role".into()));
    }
    if PRIVILEGED.contains(&role) {
        auth.require_role(&["super_admin"])?;
    }
    let email = normalize_email(&req.email)?;
    let id: Uuid = sqlx::query_scalar("INSERT INTO users (email, full_name, phone, role) VALUES ($1, $2, $3, $4) RETURNING id")
        .bind(&email)
        .bind(clean_name(&req.full_name)?)
        .bind(clean_phone(req.phone.as_deref())?)
        .bind(role)
        .fetch_one(&s.pool)
        .await
        .map_err(map_email_taken)?;
    audit(&s.pool, id, auth.id, "created_by_admin", json!({ "role": role })).await?;
    // No admin ever knows a user's password: the user sets it with this code.
    let code = issue_code(&s.pool, &s.config.app_encryption_key, id, "reset_password", 24 * 60).await?;
    let mut data = json!({ "user": find_user(&s.pool, id).await? });
    deliver_code(&s, &email, "reset_password", &code, &mut data);
    ok(data)
}

pub async fn list_users(State(s): State<AppState>, auth: AuthUser, Query(q): Query<ListUsersQuery>) -> Reply<Page<User>> {
    auth.require_role(READERS)?;
    let page = q.page.unwrap_or(1).clamp(1, 1_000_000);
    let per_page = q.per_page.unwrap_or(20).clamp(1, 100);
    // Escape LIKE wildcards so a search for "%" means a literal percent sign.
    let search = q.search.map(|t| format!("%{}%", t.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
    const FILTER: &str = "($1::text IS NULL OR email ILIKE $1 OR full_name ILIKE $1 OR phone ILIKE $1)
        AND ($2::text IS NULL OR status = $2) AND ($3::text IS NULL OR role = $3)";

    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM users WHERE {FILTER}"))
        .bind(&search).bind(&q.status).bind(&q.role)
        .fetch_one(&s.pool)
        .await?;
    let items = sqlx::query_as::<_, User>(&format!(
        "SELECT {USER_COLUMNS} FROM users WHERE {FILTER} ORDER BY created_at DESC, id LIMIT $4 OFFSET $5"
    ))
    .bind(&search).bind(&q.status).bind(&q.role)
    .bind(per_page)
    .bind((page - 1) * per_page)
    .fetch_all(&s.pool)
    .await?;
    ok(Page { items, page, per_page, total })
}

pub async fn get_user(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>) -> Reply {
    auth.require_role(READERS)?;
    let user = find_user(&s.pool, id).await?;
    let wallets = WalletService::new(s.pool.clone()).get_user_wallets(id).await?;
    let kyc = sqlx::query_as::<_, KycSubmission>("SELECT * FROM kyc_submissions WHERE user_id = $1 ORDER BY created_at DESC")
        .bind(id)
        .fetch_all(&s.pool)
        .await?;
    ok(json!({ "user": user, "wallets": wallets, "kyc": kyc }))
}

pub async fn user_activity(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>) -> Reply<Vec<AuditEntry>> {
    auth.require_role(READERS)?;
    ok(sqlx::query_as::<_, AuditEntry>(
        "SELECT action, actor_id, new_values AS details, created_at FROM audit_logs
         WHERE entity_type = 'user' AND entity_id = $1 ORDER BY created_at DESC LIMIT 100",
    )
    .bind(id)
    .fetch_all(&s.pool)
    .await?)
}

pub async fn update_user(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>, Json(req): Json<AdminUpdateUserRequest>) -> Reply<User> {
    let before = manageable(&s, &auth, id).await?;
    let name = req.full_name.as_deref().map(clean_name).transpose()?;
    let phone = clean_phone(req.phone.as_deref())?;
    let email = req.email.as_deref().map(normalize_email).transpose()?.filter(|e| *e != before.email);
    sqlx::query(
        "UPDATE users SET full_name = COALESCE($2, full_name), phone = COALESCE($3, phone),
           email = COALESCE($4, email),
           email_verified_at = CASE WHEN $4::text IS NULL THEN email_verified_at ELSE NULL END,
           updated_at = NOW() WHERE id = $1",
    )
    .bind(id).bind(&name).bind(&phone).bind(&email)
    .execute(&s.pool)
    .await
    .map_err(map_email_taken)?;
    if email.is_some() {
        revoke_sessions(&s.pool, id, None).await?;
        sqlx::query("UPDATE one_time_codes SET used_at = NOW() WHERE user_id = $1 AND used_at IS NULL")
            .bind(id)
            .execute(&s.pool)
            .await?;
    }
    audit(&s.pool, id, auth.id, "updated_by_admin", json!({
        "before": { "full_name": before.full_name, "phone": before.phone, "email": before.email },
        "changes": { "full_name": name, "phone": phone, "email": email },
    })).await?;
    ok(find_user(&s.pool, id).await?)
}

/// Sets both flags; send false/false to lift all restrictions.
pub async fn restrict(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>, Json(req): Json<RestrictRequest>) -> Reply<User> {
    manageable(&s, &auth, id).await?;
    let why = reason(&req.reason)?;
    sqlx::query("UPDATE users SET post_no_debit = $2, post_no_credit = $3, updated_at = NOW() WHERE id = $1")
        .bind(id).bind(req.post_no_debit).bind(req.post_no_credit)
        .execute(&s.pool)
        .await?;
    audit(&s.pool, id, auth.id, "restrictions_changed", json!({
        "post_no_debit": req.post_no_debit, "post_no_credit": req.post_no_credit, "reason": why,
    })).await?;
    ok(find_user(&s.pool, id).await?)
}

async fn set_status(s: &AppState, auth: &AuthUser, id: Uuid, from: &str, to: &str, why: &str) -> Reply<User> {
    manageable(s, auth, id).await?;
    let why = reason(why)?;
    let mut tx = s.pool.begin().await?;
    let res = sqlx::query("UPDATE users SET status = $3, status_reason = $4, updated_at = NOW() WHERE id = $1 AND status = $2")
        .bind(id).bind(from).bind(to).bind(why)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() != 1 {
        return Err(AppError::Conflict(format!("Account is not {from}")));
    }
    if to == "suspended" {
        revoke_sessions(&mut *tx, id, None).await?;
    }
    audit(&mut *tx, id, auth.id, &format!("status_{to}"), json!({ "reason": why })).await?;
    tx.commit().await?;
    ok(find_user(&s.pool, id).await?)
}

pub async fn suspend(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>, Json(req): Json<ReasonRequest>) -> Reply<User> {
    set_status(&s, &auth, id, "active", "suspended", &req.reason).await
}

pub async fn reactivate(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>, Json(req): Json<ReasonRequest>) -> Reply<User> {
    set_status(&s, &auth, id, "suspended", "active", &req.reason).await
}

pub async fn close(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>, Json(req): Json<ReasonRequest>) -> Reply<User> {
    manageable(&s, &auth, id).await?;
    close_account(&s.pool, id, auth.id, reason(&req.reason)?).await?;
    ok(find_user(&s.pool, id).await?)
}

/// Clears password and PIN lockouts.
pub async fn unlock(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>) -> Reply<User> {
    manageable(&s, &auth, id).await?;
    sqlx::query("UPDATE users SET failed_login_count = 0, locked_until = NULL, pin_failed_count = 0, pin_locked_until = NULL WHERE id = $1")
        .bind(id)
        .execute(&s.pool)
        .await?;
    audit(&s.pool, id, auth.id, "unlocked", json!({})).await?;
    ok(find_user(&s.pool, id).await?)
}

pub async fn force_logout(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>) -> Reply {
    manageable(&s, &auth, id).await?;
    revoke_sessions(&s.pool, id, None).await?;
    audit(&s.pool, id, auth.id, "sessions_revoked_by_admin", json!({})).await?;
    ok(json!({ "message": "All sessions revoked" }))
}

pub async fn change_role(State(s): State<AppState>, auth: AuthUser, Path(id): Path<Uuid>, Json(req): Json<RoleRequest>) -> Reply<User> {
    auth.require_role(&["super_admin"])?;
    let before = manageable(&s, &auth, id).await?;
    if !["user", "merchant", "support", "admin", "super_admin"].contains(&req.role.as_str()) {
        return Err(AppError::Validation("Unknown role".into()));
    }
    sqlx::query("UPDATE users SET role = $2, updated_at = NOW() WHERE id = $1").bind(id).bind(&req.role).execute(&s.pool).await?;
    if req.role != "merchant" {
        sqlx::query("UPDATE api_keys SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL").bind(id).execute(&s.pool).await?;
    }
    revoke_sessions(&s.pool, id, None).await?;
    audit(&s.pool, id, auth.id, "role_changed", json!({ "from": before.role, "to": req.role })).await?;
    ok(find_user(&s.pool, id).await?)
}

pub async fn pending_kyc(State(s): State<AppState>, auth: AuthUser) -> Reply<Vec<KycSubmission>> {
    auth.require_role(READERS)?;
    ok(sqlx::query_as::<_, KycSubmission>("SELECT * FROM kyc_submissions WHERE status = 'pending' ORDER BY created_at LIMIT 100")
        .fetch_all(&s.pool)
        .await?)
}

pub async fn review_kyc(State(s): State<AppState>, auth: AuthUser, Path(kyc_id): Path<Uuid>, Json(req): Json<KycReviewRequest>) -> Reply<KycSubmission> {
    auth.require_role(WRITERS)?;
    let owner: Uuid = sqlx::query_scalar("SELECT user_id FROM kyc_submissions WHERE id = $1")
        .bind(kyc_id)
        .fetch_optional(&s.pool)
        .await?
        .ok_or_else(|| AppError::NotFound("Submission not found".into()))?;
    manageable(&s, &auth, owner).await?;
    let why = if req.approve { None } else { Some(reason(req.reason.as_deref().unwrap_or(""))?) };
    let status = if req.approve { "approved" } else { "rejected" };

    let mut tx = s.pool.begin().await?;
    let sub = sqlx::query_as::<_, KycSubmission>(
        "UPDATE kyc_submissions SET status = $2, rejection_reason = $3, reviewed_by = $4, reviewed_at = NOW()
         WHERE id = $1 AND status = 'pending' RETURNING *",
    )
    .bind(kyc_id).bind(status).bind(why).bind(auth.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::Conflict("Already reviewed".into()))?;
    if req.approve {
        sqlx::query("UPDATE users SET kyc_tier = 1, updated_at = NOW() WHERE id = $1").bind(owner).execute(&mut *tx).await?;
    }
    audit(&mut *tx, owner, auth.id, &format!("kyc_{status}"), json!({ "reason": why })).await?;
    tx.commit().await?;
    ok(sub)
}
