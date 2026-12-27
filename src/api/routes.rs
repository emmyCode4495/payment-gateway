use axum::{
    routing::{get, post},
    Router,
};
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::api::handlers;
use crate::AppState;

pub fn create_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/health", get(handlers::health))
        // Users
        .route("/users", post(handlers::create_user))
        .route("/users/:user_id", get(handlers::get_user))
        // Wallets
        .route("/users/:user_id/wallets", post(handlers::create_wallet))
        .route("/users/:user_id/wallets", get(handlers::list_wallets))
        .route("/wallets/:wallet_id", get(handlers::get_wallet))
        // Money movement
        .route("/users/:user_id/deposits", post(handlers::deposit))
        .route("/users/:user_id/withdrawals", post(handlers::withdraw))
        .route("/users/:user_id/transfers", post(handlers::transfer))
        // History
        .route(
            "/users/:user_id/transactions",
            get(handlers::list_transactions),
        )
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state)
}
