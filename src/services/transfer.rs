use crate::domain::Transaction;
use crate::services::account::{assert_can_move_money, Direction};
use crate::error::{AppError, AppResult};
use crate::services::ledger::LedgerService;
use crate::services::wallet::WalletService;
use rust_decimal::Decimal;
use sqlx::PgPool;
use uuid::Uuid;

pub struct TransferService {
    pool: PgPool,
    wallet_service: WalletService,
}

impl TransferService {
    pub fn new(pool: PgPool) -> Self {
        let wallet_service = WalletService::new(pool.clone());
        Self {
            pool,
            wallet_service,
        }
    }

    /// Peer-to-peer transfer between two users in the same currency.
    pub async fn transfer(
        &self,
        source_user_id: Uuid,
        dest_user_id: Uuid,
        amount: Decimal,
        currency: &str,
        description: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> AppResult<Transaction> {
        if amount <= Decimal::ZERO {
            return Err(AppError::InvalidAmount("Amount must be positive".into()));
        }

        if source_user_id == dest_user_id {
            return Err(AppError::Validation(
                "Cannot transfer to yourself".into(),
            ));
        }

        let source_wallet = self
            .wallet_service
            .get_wallet_by_user_currency(source_user_id, currency)
            .await?;

        let dest_wallet = self
            .wallet_service
            .get_wallet_by_user_currency(dest_user_id, currency)
            .await?;

        // Start database transaction - everything succeeds or everything rolls back
        let mut db_tx = self.pool.begin().await?;
        assert_can_move_money(&mut db_tx, source_user_id, Direction::Debit).await?;
        assert_can_move_money(&mut db_tx, dest_user_id, Direction::Credit).await?;

        let reference = generate_reference("TRF");

        let transaction = sqlx::query_as::<_, Transaction>(
            r#"
            INSERT INTO transactions
                (reference, idempotency_key, type, status, amount, currency_code,
                 fee, description, source_wallet_id, dest_wallet_id, provider)
            VALUES ($1, $2, 'transfer', 'processing', $3, $4, 0, $5, $6, $7, 'internal')
            RETURNING *
            "#,
        )
        .bind(&reference)
        .bind(idempotency_key)
        .bind(amount)
        .bind(currency)
        .bind(description)
        .bind(source_wallet.id)
        .bind(dest_wallet.id)
        .fetch_one(&mut *db_tx)
        .await?;

        // Double-entry: debit source, credit destination
        LedgerService::post_entry_pair(
            &mut db_tx,
            transaction.id,
            source_wallet.id,
            dest_wallet.id,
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
        .fetch_one(&mut *db_tx)
        .await?;

        // Audit log
        sqlx::query(
            r#"
            INSERT INTO audit_logs (entity_type, entity_id, action, new_values)
            VALUES ('transaction', $1, 'transfer_completed', $2)
            "#,
        )
        .bind(transaction.id)
        .bind(serde_json::json!({
            "amount": amount.to_string(),
            "currency": currency,
            "from_wallet": source_wallet.id,
            "to_wallet": dest_wallet.id,
            "from_user": source_user_id,
            "to_user": dest_user_id,
        }))
        .execute(&mut *db_tx)
        .await?;

        db_tx.commit().await?;

        tracing::info!(
            reference = %reference,
            amount = %amount,
            currency = %currency,
            "P2P transfer completed"
        );

        Ok(transaction)
    }
}

fn generate_reference(prefix: &str) -> String {
    let now = chrono::Utc::now().format("%Y%m%d%H%M%S");
    let rand: u32 = {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
    };
    format!("{}_{}_{:06}", prefix, now, rand % 1_000_000)
}
