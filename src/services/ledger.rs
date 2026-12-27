use crate::domain::LedgerEntry;
use crate::error::{AppError, AppResult};
use rust_decimal::Decimal;
use sqlx::{PgPool, Postgres, Transaction as DbTransaction};
use uuid::Uuid;

/// Double-entry ledger service.
/// Every financial movement MUST create balanced debit + credit entries.
pub struct LedgerService;

impl LedgerService {
    /// Post a pair of ledger entries inside an existing database transaction.
    /// This is the ONLY way money moves in the system.
    ///
    /// Convention used here:
    /// - Credit to a wallet = money arrives (balance increases)
    /// - Debit from a wallet = money leaves (balance decreases)
    pub async fn post_entry_pair(
        tx: &mut DbTransaction<'_, Postgres>,
        transaction_id: Uuid,
        debit_wallet_id: Uuid,
        credit_wallet_id: Uuid,
        amount: Decimal,
        currency: &str,
        description: Option<&str>,
    ) -> AppResult<(LedgerEntry, LedgerEntry)> {
        // Lock both wallets in consistent order to avoid deadlocks
        let (first, second) = if debit_wallet_id < credit_wallet_id {
            (debit_wallet_id, credit_wallet_id)
        } else {
            (credit_wallet_id, debit_wallet_id)
        };

        // Lock wallets FOR UPDATE
        let wallets = sqlx::query_as::<_, (Uuid, Decimal, String, i64)>(
            r#"
            SELECT id, available_balance, status, version
            FROM wallets
            WHERE id = ANY($1)
            ORDER BY id
            FOR UPDATE
            "#,
        )
        .bind(&[first, second])
        .fetch_all(&mut **tx)
        .await?;

        if wallets.len() != 2 {
            return Err(AppError::NotFound("One or both wallets not found".into()));
        }

        let debit_wallet = wallets
            .iter()
            .find(|w| w.0 == debit_wallet_id)
            .ok_or_else(|| AppError::NotFound("Debit wallet not found".into()))?;
        let credit_wallet = wallets
            .iter()
            .find(|w| w.0 == credit_wallet_id)
            .ok_or_else(|| AppError::NotFound("Credit wallet not found".into()))?;

        if debit_wallet.2 != "active" || credit_wallet.2 != "active" {
            return Err(AppError::WalletNotActive);
        }

        // Check sufficient funds on debit side
        if debit_wallet.1 < amount {
            return Err(AppError::InsufficientFunds);
        }

        let new_debit_balance = debit_wallet.1 - amount;
        let new_credit_balance = credit_wallet.1 + amount;

        // Update balances + optimistic version check
        let updated = sqlx::query(
            r#"
            UPDATE wallets
            SET available_balance = $1,
                ledger_balance = $1,
                version = version + 1,
                updated_at = NOW()
            WHERE id = $2 AND version = $3
            "#,
        )
        .bind(new_debit_balance)
        .bind(debit_wallet_id)
        .bind(debit_wallet.3)
        .execute(&mut **tx)
        .await?;

        if updated.rows_affected() != 1 {
            return Err(AppError::Internal(
                "Optimistic lock failed on debit wallet - concurrent modification".into(),
            ));
        }

        let updated = sqlx::query(
            r#"
            UPDATE wallets
            SET available_balance = $1,
                ledger_balance = $1,
                version = version + 1,
                updated_at = NOW()
            WHERE id = $2 AND version = $3
            "#,
        )
        .bind(new_credit_balance)
        .bind(credit_wallet_id)
        .bind(credit_wallet.3)
        .execute(&mut **tx)
        .await?;

        if updated.rows_affected() != 1 {
            return Err(AppError::Internal(
                "Optimistic lock failed on credit wallet - concurrent modification".into(),
            ));
        }

        // Insert ledger entries
        let debit_entry = sqlx::query_as::<_, LedgerEntry>(
            r#"
            INSERT INTO ledger_entries
                (transaction_id, wallet_id, entry_type, amount, currency_code, balance_after, description)
            VALUES ($1, $2, 'debit', $3, $4, $5, $6)
            RETURNING *
            "#,
        )
        .bind(transaction_id)
        .bind(debit_wallet_id)
        .bind(amount)
        .bind(currency)
        .bind(new_debit_balance)
        .bind(description)
        .fetch_one(&mut **tx)
        .await?;

        let credit_entry = sqlx::query_as::<_, LedgerEntry>(
            r#"
            INSERT INTO ledger_entries
                (transaction_id, wallet_id, entry_type, amount, currency_code, balance_after, description)
            VALUES ($1, $2, 'credit', $3, $4, $5, $6)
            RETURNING *
            "#,
        )
        .bind(transaction_id)
        .bind(credit_wallet_id)
        .bind(amount)
        .bind(currency)
        .bind(new_credit_balance)
        .bind(description)
        .fetch_one(&mut **tx)
        .await?;

        Ok((debit_entry, credit_entry))
    }

    /// Special case: system credit (deposit from external source).
    pub async fn post_system_credit(
        tx: &mut DbTransaction<'_, Postgres>,
        transaction_id: Uuid,
        wallet_id: Uuid,
        amount: Decimal,
        currency: &str,
        description: Option<&str>,
    ) -> AppResult<LedgerEntry> {
        let wallet = sqlx::query_as::<_, (Uuid, Decimal, String, i64)>(
            r#"
            SELECT id, available_balance, status, version
            FROM wallets
            WHERE id = $1
            FOR UPDATE
            "#,
        )
        .bind(wallet_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Wallet not found".into()))?;

        if wallet.2 != "active" {
            return Err(AppError::WalletNotActive);
        }

        let new_balance = wallet.1 + amount;

        let updated = sqlx::query(
            r#"
            UPDATE wallets
            SET available_balance = $1,
                ledger_balance = $1,
                version = version + 1,
                updated_at = NOW()
            WHERE id = $2 AND version = $3
            "#,
        )
        .bind(new_balance)
        .bind(wallet_id)
        .bind(wallet.3)
        .execute(&mut **tx)
        .await?;

        if updated.rows_affected() != 1 {
            return Err(AppError::Internal(
                "Optimistic lock failed - concurrent modification".into(),
            ));
        }

        let entry = sqlx::query_as::<_, LedgerEntry>(
            r#"
            INSERT INTO ledger_entries
                (transaction_id, wallet_id, entry_type, amount, currency_code, balance_after, description)
            VALUES ($1, $2, 'credit', $3, $4, $5, $6)
            RETURNING *
            "#,
        )
        .bind(transaction_id)
        .bind(wallet_id)
        .bind(amount)
        .bind(currency)
        .bind(new_balance)
        .bind(description)
        .fetch_one(&mut **tx)
        .await?;

        Ok(entry)
    }

    /// System debit (withdrawal to external).
    pub async fn post_system_debit(
        tx: &mut DbTransaction<'_, Postgres>,
        transaction_id: Uuid,
        wallet_id: Uuid,
        amount: Decimal,
        currency: &str,
        description: Option<&str>,
    ) -> AppResult<LedgerEntry> {
        let wallet = sqlx::query_as::<_, (Uuid, Decimal, String, i64)>(
            r#"
            SELECT id, available_balance, status, version
            FROM wallets
            WHERE id = $1
            FOR UPDATE
            "#,
        )
        .bind(wallet_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Wallet not found".into()))?;

        if wallet.2 != "active" {
            return Err(AppError::WalletNotActive);
        }

        if wallet.1 < amount {
            return Err(AppError::InsufficientFunds);
        }

        let new_balance = wallet.1 - amount;

        let updated = sqlx::query(
            r#"
            UPDATE wallets
            SET available_balance = $1,
                ledger_balance = $1,
                version = version + 1,
                updated_at = NOW()
            WHERE id = $2 AND version = $3
            "#,
        )
        .bind(new_balance)
        .bind(wallet_id)
        .bind(wallet.3)
        .execute(&mut **tx)
        .await?;

        if updated.rows_affected() != 1 {
            return Err(AppError::Internal(
                "Optimistic lock failed - concurrent modification".into(),
            ));
        }

        let entry = sqlx::query_as::<_, LedgerEntry>(
            r#"
            INSERT INTO ledger_entries
                (transaction_id, wallet_id, entry_type, amount, currency_code, balance_after, description)
            VALUES ($1, $2, 'debit', $3, $4, $5, $6)
            RETURNING *
            "#,
        )
        .bind(transaction_id)
        .bind(wallet_id)
        .bind(amount)
        .bind(currency)
        .bind(new_balance)
        .bind(description)
        .fetch_one(&mut **tx)
        .await?;

        Ok(entry)
    }

    /// Recompute balance from ledger for reconciliation.
    pub async fn compute_balance_from_ledger(
        pool: &PgPool,
        wallet_id: Uuid,
    ) -> AppResult<Decimal> {
        let result: (Option<Decimal>,) = sqlx::query_as(
            r#"
            SELECT
                COALESCE(SUM(
                    CASE WHEN entry_type = 'credit' THEN amount
                         WHEN entry_type = 'debit'  THEN -amount
                         ELSE 0 END
                ), 0)
            FROM ledger_entries
            WHERE wallet_id = $1
            "#,
        )
        .bind(wallet_id)
        .fetch_one(pool)
        .await?;

        Ok(result.0.unwrap_or(Decimal::ZERO))
    }
}
