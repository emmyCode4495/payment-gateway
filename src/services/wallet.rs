use crate::domain::{CreateUserRequest, CreateWalletRequest, Transaction, User, Wallet};
use crate::error::{AppError, AppResult};
use crate::services::ledger::LedgerService;
use rust_decimal::Decimal;
use sqlx::PgPool;
use uuid::Uuid;

pub struct WalletService {
    pool: PgPool,
}

impl WalletService {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn create_user(&self, req: CreateUserRequest) -> AppResult<User> {
        let user = sqlx::query_as::<_, User>(
            r#"
            INSERT INTO users (email, full_name, phone)
            VALUES ($1, $2, $3)
            RETURNING id, email, full_name, phone, status, created_at, updated_at
            "#,
        )
        .bind(&req.email)
        .bind(&req.full_name)
        .bind(&req.phone)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            if let sqlx::Error::Database(db) = &e {
                if db.constraint() == Some("users_email_key") {
                    return AppError::Validation("Email already registered".into());
                }
            }
            AppError::from(e)
        })?;

        Ok(user)
    }

    pub async fn get_user(&self, user_id: Uuid) -> AppResult<User> {
        sqlx::query_as::<_, User>(
            r#"
            SELECT id, email, full_name, phone, status, created_at, updated_at
            FROM users WHERE id = $1
            "#,
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound("User not found".into()))
    }

    pub async fn create_wallet(
        &self,
        user_id: Uuid,
        req: CreateWalletRequest,
    ) -> AppResult<Wallet> {
        // Verify user exists
        self.get_user(user_id).await?;

        // Verify currency
        let currency_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM currencies WHERE code = $1 AND is_active = true)",
        )
        .bind(&req.currency_code)
        .fetch_one(&self.pool)
        .await?;

        if !currency_exists {
            return Err(AppError::Validation(format!(
                "Unsupported currency: {}",
                req.currency_code
            )));
        }

        let wallet = sqlx::query_as::<_, Wallet>(
            r#"
            INSERT INTO wallets (user_id, currency_code)
            VALUES ($1, $2)
            RETURNING *
            "#,
        )
        .bind(user_id)
        .bind(&req.currency_code.to_uppercase())
        .fetch_one(&self.pool)
        .await
        .map_err(|e| {
            if let sqlx::Error::Database(db) = &e {
                if db.constraint() == Some("wallets_user_id_currency_code_key") {
                    return AppError::Validation("Wallet for this currency already exists".into());
                }
            }
            AppError::from(e)
        })?;

        Ok(wallet)
    }

    pub async fn get_wallet(&self, wallet_id: Uuid) -> AppResult<Wallet> {
        sqlx::query_as::<_, Wallet>("SELECT * FROM wallets WHERE id = $1")
            .bind(wallet_id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| AppError::NotFound("Wallet not found".into()))
    }

    pub async fn get_user_wallets(&self, user_id: Uuid) -> AppResult<Vec<Wallet>> {
        let wallets = sqlx::query_as::<_, Wallet>(
            "SELECT * FROM wallets WHERE user_id = $1 ORDER BY currency_code",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(wallets)
    }

    pub async fn get_wallet_by_user_currency(
        &self,
        user_id: Uuid,
        currency: &str,
    ) -> AppResult<Wallet> {
        sqlx::query_as::<_, Wallet>(
            "SELECT * FROM wallets WHERE user_id = $1 AND currency_code = $2",
        )
        .bind(user_id)
        .bind(currency)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| {
            AppError::NotFound(format!(
                "No {} wallet found for user",
                currency
            ))
        })
    }

    /// Simulated deposit - money appears from external source.
    pub async fn deposit(
        &self,
        user_id: Uuid,
        amount: Decimal,
        currency: &str,
        description: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> AppResult<Transaction> {
        if amount <= Decimal::ZERO {
            return Err(AppError::InvalidAmount("Amount must be positive".into()));
        }

        let wallet = self
            .get_wallet_by_user_currency(user_id, currency)
            .await?;

        let mut tx = self.pool.begin().await?;

        let reference = generate_reference("DEP");

        let transaction = sqlx::query_as::<_, Transaction>(
            r#"
            INSERT INTO transactions
                (reference, idempotency_key, type, status, amount, currency_code,
                 fee, description, dest_wallet_id, provider)
            VALUES ($1, $2, 'deposit', 'processing', $3, $4, 0, $5, $6, 'simulated')
            RETURNING *
            "#,
        )
        .bind(&reference)
        .bind(idempotency_key)
        .bind(amount)
        .bind(currency)
        .bind(description)
        .bind(wallet.id)
        .fetch_one(&mut *tx)
        .await?;

        // Credit the wallet via ledger
        LedgerService::post_system_credit(
            &mut tx,
            transaction.id,
            wallet.id,
            amount,
            currency,
            description,
        )
        .await?;

        // Mark successful
        let transaction = sqlx::query_as::<_, Transaction>(
            r#"
            UPDATE transactions
            SET status = 'successful', processed_at = NOW(), updated_at = NOW()
            WHERE id = $1
            RETURNING *
            "#,
        )
        .bind(transaction.id)
        .fetch_one(&mut *tx)
        .await?;

        // Audit
        sqlx::query(
            r#"
            INSERT INTO audit_logs (entity_type, entity_id, action, new_values)
            VALUES ('transaction', $1, 'deposit_completed', $2)
            "#,
        )
        .bind(transaction.id)
        .bind(serde_json::json!({
            "amount": amount.to_string(),
            "currency": currency,
            "wallet_id": wallet.id,
        }))
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(transaction)
    }

    /// Simulated withdrawal.
    pub async fn withdraw(
        &self,
        user_id: Uuid,
        amount: Decimal,
        currency: &str,
        description: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> AppResult<Transaction> {
        if amount <= Decimal::ZERO {
            return Err(AppError::InvalidAmount("Amount must be positive".into()));
        }

        let wallet = self
            .get_wallet_by_user_currency(user_id, currency)
            .await?;

        let mut tx = self.pool.begin().await?;

        let reference = generate_reference("WTH");

        let transaction = sqlx::query_as::<_, Transaction>(
            r#"
            INSERT INTO transactions
                (reference, idempotency_key, type, status, amount, currency_code,
                 fee, description, source_wallet_id, provider)
            VALUES ($1, $2, 'withdrawal', 'processing', $3, $4, 0, $5, $6, 'simulated')
            RETURNING *
            "#,
        )
        .bind(&reference)
        .bind(idempotency_key)
        .bind(amount)
        .bind(currency)
        .bind(description)
        .bind(wallet.id)
        .fetch_one(&mut *tx)
        .await?;

        LedgerService::post_system_debit(
            &mut tx,
            transaction.id,
            wallet.id,
            amount,
            currency,
            description,
        )
        .await?;

        let transaction = sqlx::query_as::<_, Transaction>(
            r#"
            UPDATE transactions
            SET status = 'successful', processed_at = NOW(), updated_at = NOW()
            WHERE id = $1
            RETURNING *
            "#,
        )
        .bind(transaction.id)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query(
            r#"
            INSERT INTO audit_logs (entity_type, entity_id, action, new_values)
            VALUES ('transaction', $1, 'withdrawal_completed', $2)
            "#,
        )
        .bind(transaction.id)
        .bind(serde_json::json!({
            "amount": amount.to_string(),
            "currency": currency,
            "wallet_id": wallet.id,
        }))
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(transaction)
    }

    pub async fn list_transactions(
        &self,
        user_id: Uuid,
        limit: i64,
        offset: i64,
    ) -> AppResult<Vec<Transaction>> {
        let wallets = self.get_user_wallets(user_id).await?;
        let wallet_ids: Vec<Uuid> = wallets.iter().map(|w| w.id).collect();

        if wallet_ids.is_empty() {
            return Ok(vec![]);
        }

        let txs = sqlx::query_as::<_, Transaction>(
            r#"
            SELECT * FROM transactions
            WHERE source_wallet_id = ANY($1) OR dest_wallet_id = ANY($1)
            ORDER BY created_at DESC
            LIMIT $2 OFFSET $3
            "#,
        )
        .bind(&wallet_ids)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;

        Ok(txs)
    }
}

fn generate_reference(prefix: &str) -> String {
    let now = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let rand: u32 = rand_simple();
    format!("{}_{}_{:06}", prefix, now, rand % 1_000_000)
}

fn rand_simple() -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
}
