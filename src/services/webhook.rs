use crate::error::AppResult;
use sqlx::PgPool;
use uuid::Uuid;

/// Outgoing webhook dispatcher (simulated for now).
/// In production this would be a background worker that retries with exponential backoff.
pub struct WebhookService {
    pool: PgPool,
}

impl WebhookService {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn enqueue(
        &self,
        event_type: &str,
        transaction_id: Uuid,
        target_url: &str,
        payload: serde_json::Value,
    ) -> AppResult<Uuid> {
        let id: Uuid = sqlx::query_scalar(
            r#"
            INSERT INTO webhook_events (event_type, transaction_id, payload, target_url)
            VALUES ($1, $2, $3, $4)
            RETURNING id
            "#,
        )
        .bind(event_type)
        .bind(transaction_id)
        .bind(&payload)
        .bind(target_url)
        .fetch_one(&self.pool)
        .await?;

        tracing::info!(event_type = %event_type, webhook_id = %id, "Webhook enqueued");
        Ok(id)
    }

    /// Simulate delivery (in real system this runs in a background task).
    pub async fn process_pending(&self) -> AppResult<u64> {
        let pending = sqlx::query_as::<_, (Uuid, String, serde_json::Value, String)>(
            r#"
            SELECT id, event_type, payload, target_url
            FROM webhook_events
            WHERE status = 'pending' OR (status = 'failed' AND next_retry_at <= NOW())
            ORDER BY created_at
            LIMIT 20
            FOR UPDATE SKIP LOCKED
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        let mut delivered = 0u64;

        for (id, event_type, _payload, target_url) in pending {
            // Simulate HTTP call
            tracing::info!(
                webhook_id = %id,
                event = %event_type,
                url = %target_url,
                "Delivering webhook (simulated)"
            );

            // In real code:
            // let client = reqwest::Client::new();
            // let res = client.post(&target_url).json(&payload).send().await;

            // For now mark as delivered
            sqlx::query(
                r#"
                UPDATE webhook_events
                SET status = 'delivered',
                    attempts = attempts + 1,
                    last_attempt_at = NOW(),
                    response_code = 200
                WHERE id = $1
                "#,
            )
            .bind(id)
            .execute(&self.pool)
            .await?;

            delivered += 1;
        }

        Ok(delivered)
    }
}
