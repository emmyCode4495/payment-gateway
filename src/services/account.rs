use rust_decimal::Decimal;
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::services::identity::{audit, revoke_sessions};

pub enum Direction {
    Debit,
    Credit,
}

/// Call inside the money transaction. The row lock makes a concurrent restriction or
/// closure wait, so it cannot slip in between this check and the commit.
pub async fn assert_can_move_money(tx: &mut Transaction<'_, Postgres>, user_id: Uuid, dir: Direction) -> AppResult<()> {
    let (status, no_debit, no_credit): (String, bool, bool) =
        sqlx::query_as("SELECT status, post_no_debit, post_no_credit FROM users WHERE id = $1 FOR SHARE")
            .bind(user_id)
            .fetch_one(&mut **tx)
            .await?;
    let (blocked, message) = match dir {
        Direction::Debit => (no_debit, "This account is restricted from sending money"),
        Direction::Credit => (no_credit, "This account is restricted from receiving money"),
    };
    if status != "active" {
        return Err(AppError::Forbidden("Account is not active".into()));
    }
    if blocked {
        return Err(AppError::Forbidden(message.into()));
    }
    Ok(())
}

/// Accounts are never deleted: financial records must be kept.
pub async fn close_account(pool: &PgPool, user_id: Uuid, actor: Uuid, reason: &str) -> AppResult<()> {
    let mut tx = pool.begin().await?;
    let (status,): (String,) = sqlx::query_as("SELECT status FROM users WHERE id = $1 FOR UPDATE")
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found".into()))?;
    if status == "closed" {
        return Err(AppError::Conflict("Account is already closed".into()));
    }
    let funded: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM wallets WHERE user_id = $1 AND ledger_balance <> $2")
        .bind(user_id)
        .bind(Decimal::ZERO)
        .fetch_one(&mut *tx)
        .await?;
    if funded > 0 {
        return Err(AppError::Conflict("Wallet balances must be zero before closing".into()));
    }
    sqlx::query("UPDATE users SET status = 'closed', status_reason = $2, updated_at = NOW() WHERE id = $1")
        .bind(user_id)
        .bind(reason)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE wallets SET status = 'closed', updated_at = NOW() WHERE user_id = $1").bind(user_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE api_keys SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL").bind(user_id).execute(&mut *tx).await?;
    revoke_sessions(&mut *tx, user_id, None).await?;
    audit(&mut *tx, user_id, actor, "account_closed", json!({ "reason": reason })).await?;
    tx.commit().await?;
    Ok(())
}
