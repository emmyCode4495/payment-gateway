use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::str::FromStr;
use uuid::Uuid;

use crate::api::extract::AuthUser;
use crate::domain::*;
use crate::services::identity::require_pin;
use crate::error::{AppError, AppResult};
use crate::services::{hash_request, IdempotencyService, TransferService, WalletService};
use crate::AppState;

fn scoped_key(user_id: Uuid, body_key: Option<&str>, headers: &HeaderMap) -> AppResult<Option<String>> {
    let key = body_key.or_else(|| headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()));
    match key {
        None => Ok(None),
        Some(k) if (1..=80).contains(&k.len()) => Ok(Some(format!("{user_id}:{k}"))),
        Some(_) => Err(AppError::Validation("Idempotency key must be 1-80 characters".into())),
    }
}

// ---------- Wallets ----------

pub async fn create_wallet(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateWalletRequest>,
) -> AppResult<Json<ApiResponse<Wallet>>> {
    let svc = WalletService::new(state.pool.clone());
    auth.require_verified()?;
    let wallet = svc.create_wallet(auth.id, req).await?;
    Ok(Json(ApiResponse::ok(wallet)))
}

pub async fn list_wallets(
    State(state): State<AppState>,
    auth: AuthUser,
) -> AppResult<Json<ApiResponse<Vec<Wallet>>>> {
    let svc = WalletService::new(state.pool.clone());
    let wallets = svc.get_user_wallets(auth.id).await?;
    Ok(Json(ApiResponse::ok(wallets)))
}

pub async fn get_wallet(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(wallet_id): Path<Uuid>,
) -> AppResult<Json<ApiResponse<Wallet>>> {
    let svc = WalletService::new(state.pool.clone());
    let wallet = svc.get_wallet(wallet_id).await?;
    // 404 rather than 403: do not confirm that someone else's wallet exists.
    if wallet.user_id != auth.id {
        return Err(AppError::NotFound("Wallet not found".into()));
    }
    Ok(Json(ApiResponse::ok(wallet)))
}

// ---------- Deposits ----------

pub async fn deposit(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<DepositRequest>,
) -> AppResult<Json<ApiResponse<TransactionResponse>>> {
    if !state.config.allow_simulated_deposits {
        return Err(AppError::Forbidden("Simulated deposits are disabled".into()));
    }
    auth.require_verified()?;

    let amount = Decimal::from_str(&req.amount)
        .map_err(|_| AppError::InvalidAmount("Invalid amount format".into()))?;

    // Keys are scoped to the caller, so one user can never replay another's response.
    let idem_key = scoped_key(auth.id, req.idempotency_key.as_deref(), &headers)?;

    // Idempotency check
    if let Some(ref key) = idem_key {
        let body_hash = hash_request(&format!("deposit:{}", serde_json::to_string(&req).unwrap_or_default()));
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
                auth.id,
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
            auth.id,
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
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<WithdrawRequest>,
) -> AppResult<Json<ApiResponse<TransactionResponse>>> {
    auth.require_verified()?;
    let pin = headers
        .get("X-Transaction-Pin")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::Validation("X-Transaction-Pin header is required".into()))?;
    require_pin(&state.pool, auth.id, pin).await?;

    let amount = Decimal::from_str(&req.amount)
        .map_err(|_| AppError::InvalidAmount("Invalid amount format".into()))?;

    // Keys are scoped to the caller, so one user can never replay another's response.
    let idem_key = scoped_key(auth.id, req.idempotency_key.as_deref(), &headers)?;

    if let Some(ref key) = idem_key {
        let body_hash = hash_request(&format!("withdraw:{}", serde_json::to_string(&req).unwrap_or_default()));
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
                auth.id,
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
            auth.id,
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
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<TransferRequest>,
) -> AppResult<Json<ApiResponse<TransactionResponse>>> {
    auth.require_verified()?;
    let pin = headers
        .get("X-Transaction-Pin")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::Validation("X-Transaction-Pin header is required".into()))?;
    require_pin(&state.pool, auth.id, pin).await?;

    let amount = Decimal::from_str(&req.amount)
        .map_err(|_| AppError::InvalidAmount("Invalid amount format".into()))?;

    // Keys are scoped to the caller, so one user can never replay another's response.
    let idem_key = scoped_key(auth.id, req.idempotency_key.as_deref(), &headers)?;

    if let Some(ref key) = idem_key {
        let body_hash = hash_request(&format!("transfer:{}", serde_json::to_string(&req).unwrap_or_default()));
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
                auth.id,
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
            auth.id,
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
    auth: AuthUser,
    Query(query): Query<ListTxQuery>,
) -> AppResult<Json<ApiResponse<Vec<TransactionResponse>>>> {
    let limit = query.limit.clamp(1, 100);
    let svc = WalletService::new(state.pool.clone());
    let txs = svc.list_transactions(auth.id, limit, query.offset.max(0)).await?;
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
