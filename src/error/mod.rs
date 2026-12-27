use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum AppError {
    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Insufficient funds")]
    InsufficientFunds,

    #[error("Invalid amount: {0}")]
    InvalidAmount(String),

    #[error("Currency mismatch")]
    CurrencyMismatch,

    #[error("Wallet is frozen or closed")]
    WalletNotActive,

    #[error("Duplicate request (idempotency key already used)")]
    DuplicateRequest,

    #[error("Idempotency conflict: same key, different payload")]
    IdempotencyConflict,

    #[error("Transaction already processed")]
    AlreadyProcessed,

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("Unauthorized")]
    Unauthorized,

    #[error("Internal error: {0}")]
    Internal(String),

    #[error(transparent)]
    Database(#[from] sqlx::Error),

    #[error(transparent)]
    Redis(#[from] redis::RedisError),

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", self.to_string()),
            AppError::InsufficientFunds => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "insufficient_funds",
                self.to_string(),
            ),
            AppError::InvalidAmount(_) => (
                StatusCode::BAD_REQUEST,
                "invalid_amount",
                self.to_string(),
            ),
            AppError::CurrencyMismatch => (
                StatusCode::BAD_REQUEST,
                "currency_mismatch",
                self.to_string(),
            ),
            AppError::WalletNotActive => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "wallet_not_active",
                self.to_string(),
            ),
            AppError::DuplicateRequest => (
                StatusCode::CONFLICT,
                "duplicate_request",
                self.to_string(),
            ),
            AppError::IdempotencyConflict => (
                StatusCode::CONFLICT,
                "idempotency_conflict",
                self.to_string(),
            ),
            AppError::AlreadyProcessed => (
                StatusCode::CONFLICT,
                "already_processed",
                self.to_string(),
            ),
            AppError::Validation(_) => (StatusCode::BAD_REQUEST, "validation_error", self.to_string()),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized", self.to_string()),
            AppError::Database(e) => {
                tracing::error!("Database error: {:?}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database_error",
                    "A database error occurred".to_string(),
                )
            }
            AppError::Redis(e) => {
                tracing::error!("Redis error: {:?}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "cache_error",
                    "A cache error occurred".to_string(),
                )
            }
            AppError::Internal(_) | AppError::Other(_) => {
                tracing::error!("Internal error: {:?}", self);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error",
                    "An internal error occurred".to_string(),
                )
            }
        };

        let body = Json(json!({
            "success": false,
            "error": {
                "code": code,
                "message": message,
            }
        }));

        (status, body).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;
