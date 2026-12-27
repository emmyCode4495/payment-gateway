use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::str::FromStr;
use uuid::Uuid;

use crate::domain::*;
use crate::error::{AppError, AppResult};
use crate::services::{hash_request, IdempotencyService, TransferService, WalletService};
use crate::AppState;

// ---------- Users ----------

pub async fn create_user(
    State(state): State<AppState>,
    Json(req): Json<CreateUserRequest>,
) -> AppResult<Json<ApiResponse<User>>> {
    let svc = WalletService::new(state.pool.clone());
    let user = svc.create_user(req).await?;
    Ok(Json(ApiResponse::ok(user)))
}

pub async fn get_user(
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
) -> AppResult<Json<ApiResponse<User>>> {
    let svc = WalletService::new(state.pool.clone());
    let user = svc.get_user(user_id).await?;
    Ok(Json(ApiResponse::ok(user)))
}

// ---------- Wallets ----------

pub async fn create_wallet(
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
    Json(req): Json<CreateWalletRequest>,
) -> AppResult<Json<ApiResponse<Wallet>>> {
    let svc = WalletService::new(state.pool.clone());
    let wallet = svc.create_wallet(user_id, req).await?;
    Ok(Json(ApiResponse::ok(wallet)))
}

pub async fn list_wallets(
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
) -> AppResult<Json<ApiResponse<Vec<Wallet>>>> {
    let svc = WalletService::new(state.pool.clone());
    let wallets = svc.get_user_wallets(user_id).await?;
    Ok(Json(ApiResponse::ok(wallets)))
}

pub async fn get_wallet(
    State(state): State<AppState>,
    Path(wallet_id): Path<Uuid>,
) -> AppResult<Json<ApiResponse<Wallet>>> {
    let svc = WalletService::new(state.pool.clone());
    let wallet = svc.get_wallet(wallet_id).await?;
    Ok(Json(ApiResponse::ok(wallet)))
}

// ---------- Deposits ----------

pub async fn deposit(
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<DepositRequest>,
) -> AppResult<Json<ApiResponse<TransactionResponse>>> {
    let amount = Decimal::from_str(&req.amount)
        .map_err(|_| AppError::InvalidAmount("Invalid amount format".into()))?;

    let idem_key = req
        .idempotency_key
        .clone()
        .or_else(|| {
            headers
                .get("Idempotency-Key")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        });

    // Idempotency check
    if let Some(ref key) = idem_key {
        let body_hash = hash_request(&serde_json::to_string(&req).unwrap_or_default());
        let idem = IdempotencyService::new(state.redis.clone(), state.pool.clone());

        if let Some(cached) = idem
            .begin::<TransactionResponse>(key, &body_hash)
            .await?
        {
            return Ok(Json(ApiResponse::ok(cached)));
        }

        let svc = WalletService::new(state.pool.clone());
        let tx = svc
            .deposit(
                user_id,
                amount,
                &req.currency_code.to_uppercase(),
                req.description.as_deref(),
                Some(key),
            )
            .await?;

        let response = TransactionResponse::from(tx);
        let _ = idem.complete(key, &body_hash, 200, &response).await;
        return Ok(Json(ApiResponse::ok(response)));
    }

    // No idempotency key - just process
    let svc = WalletService::new(state.pool.clone());
    let tx = svc
        .deposit(
            user_id,
            amount,
            &req.currency_code.to_uppercase(),
            req.description.as_deref(),
            None,
        )
        .await?;

    Ok(Json(ApiResponse::ok(TransactionResponse::from(tx))))
}

// ---------- Withdrawals ----------

pub async fn withdraw(
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<WithdrawRequest>,
) -> AppResult<Json<ApiResponse<TransactionResponse>>> {
    let amount = Decimal::from_str(&req.amount)
        .map_err(|_| AppError::InvalidAmount("Invalid amount format".into()))?;

    let idem_key = req
        .idempotency_key
        .clone()
        .or_else(|| {
            headers
                .get("Idempotency-Key")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        });

    if let Some(ref key) = idem_key {
        let body_hash = hash_request(&serde_json::to_string(&req).unwrap_or_default());
        let idem = IdempotencyService::new(state.redis.clone(), state.pool.clone());

        if let Some(cached) = idem
            .begin::<TransactionResponse>(key, &body_hash)
            .await?
        {
            return Ok(Json(ApiResponse::ok(cached)));
        }

        let svc = WalletService::new(state.pool.clone());
        let tx = svc
            .withdraw(
                user_id,
                amount,
                &req.currency_code.to_uppercase(),
                req.description.as_deref(),
                Some(key),
            )
            .await?;

        let response = TransactionResponse::from(tx);
        let _ = idem.complete(key, &body_hash, 200, &response).await;
        return Ok(Json(ApiResponse::ok(response)));
    }

    let svc = WalletService::new(state.pool.clone());
    let tx = svc
        .withdraw(
            user_id,
            amount,
            &req.currency_code.to_uppercase(),
            req.description.as_deref(),
            None,
        )
        .await?;

    Ok(Json(ApiResponse::ok(TransactionResponse::from(tx))))
}

// ---------- Transfers ----------

pub async fn transfer(
    State(state): State<AppState>,
    Path(source_user_id): Path<Uuid>,
    headers: HeaderMap,
    Json(req): Json<TransferRequest>,
) -> AppResult<Json<ApiResponse<TransactionResponse>>> {
    let amount = Decimal::from_str(&req.amount)
        .map_err(|_| AppError::InvalidAmount("Invalid amount format".into()))?;

    let idem_key = req
        .idempotency_key
        .clone()
        .or_else(|| {
            headers
                .get("Idempotency-Key")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        });

    if let Some(ref key) = idem_key {
        let body_hash = hash_request(&serde_json::to_string(&req).unwrap_or_default());
        let idem = IdempotencyService::new(state.redis.clone(), state.pool.clone());

        if let Some(cached) = idem
            .begin::<TransactionResponse>(key, &body_hash)
            .await?
        {
            return Ok(Json(ApiResponse::ok(cached)));
        }

        let svc = TransferService::new(state.pool.clone());
        let tx = svc
            .transfer(
                source_user_id,
                req.dest_user_id,
                amount,
                &req.currency_code.to_uppercase(),
                req.description.as_deref(),
                Some(key),
            )
            .await?;

        let response = TransactionResponse::from(tx);
        let _ = idem.complete(key, &body_hash, 200, &response).await;
        return Ok(Json(ApiResponse::ok(response)));
    }

    let svc = TransferService::new(state.pool.clone());
    let tx = svc
        .transfer(
            source_user_id,
            req.dest_user_id,
            amount,
            &req.currency_code.to_uppercase(),
            req.description.as_deref(),
            None,
        )
        .await?;

    Ok(Json(ApiResponse::ok(TransactionResponse::from(tx))))
}

// ---------- Transaction history ----------

#[derive(Debug, Deserialize)]
pub struct ListTxQuery {
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

fn default_limit() -> i64 {
    20
}

pub async fn list_transactions(
    State(state): State<AppState>,
    Path(user_id): Path<Uuid>,
    Query(query): Query<ListTxQuery>,
) -> AppResult<Json<ApiResponse<Vec<TransactionResponse>>>> {
    let limit = query.limit.clamp(1, 100);
    let svc = WalletService::new(state.pool.clone());
    let txs = svc.list_transactions(user_id, limit, query.offset).await?;
    let responses: Vec<_> = txs.into_iter().map(TransactionResponse::from).collect();
    Ok(Json(ApiResponse::ok(responses)))
}

// ---------- Health ----------

pub async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "ok",
        "service": "payment_infra",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}
