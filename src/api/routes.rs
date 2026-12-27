use axum::{
    routing::{delete, get, post, put},
    Router,
};
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

use crate::api::{admin, auth, handlers, me};
use crate::AppState;

pub fn create_router(state: AppState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/health", get(handlers::health))
        // Public auth
        .route("/auth/register", post(auth::register))
        .route("/auth/verify-email", post(auth::verify_email))
        .route("/auth/resend-verification", post(auth::resend_verification))
        .route("/auth/login", post(auth::login))
        .route("/auth/login/2fa", post(auth::login_2fa))
        .route("/auth/refresh", post(auth::refresh))
        .route("/auth/forgot-password", post(auth::forgot_password))
        .route("/auth/reset-password", post(auth::reset_password))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/logout-all", post(auth::logout_all))
        // My account
        .route("/me", get(me::profile).patch(me::update_profile))
        .route("/me/password", post(me::change_password))
        .route("/me/pin", put(me::set_pin))
        .route("/me/sessions", get(me::sessions))
        .route("/me/sessions/:id", delete(me::revoke_session))
        .route("/me/activity", get(me::activity))
        .route("/me/close", post(me::close))
        .route("/me/2fa/setup", post(me::totp_setup))
        .route("/me/2fa/enable", post(me::totp_enable))
        .route("/me/2fa/disable", post(me::totp_disable))
        .route("/me/kyc", get(me::my_kyc).post(me::submit_kyc))
        .route("/me/api-keys", get(me::list_api_keys).post(me::create_api_key))
        .route("/me/api-keys/:id", delete(me::revoke_api_key))
        // Merchant server (secret key)
        .route("/integration/me", get(me::integration_me))
        // Money (always the signed-in user's own)
        .route("/me/wallets", get(handlers::list_wallets).post(handlers::create_wallet))
        .route("/wallets/:wallet_id", get(handlers::get_wallet))
        .route("/me/deposits", post(handlers::deposit))
        .route("/me/withdrawals", post(handlers::withdraw))
        .route("/me/transfers", post(handlers::transfer))
        .route("/me/transactions", get(handlers::list_transactions))
        // Staff
        .route("/admin/users", get(admin::list_users).post(admin::create_user))
        .route("/admin/users/:id", get(admin::get_user).patch(admin::update_user))
        .route("/admin/users/:id/activity", get(admin::user_activity))
        .route("/admin/users/:id/restrictions", put(admin::restrict))
        .route("/admin/users/:id/suspend", post(admin::suspend))
        .route("/admin/users/:id/reactivate", post(admin::reactivate))
        .route("/admin/users/:id/close", post(admin::close))
        .route("/admin/users/:id/unlock", post(admin::unlock))
        .route("/admin/users/:id/logout", post(admin::force_logout))
        .route("/admin/users/:id/role", put(admin::change_role))
        .route("/admin/kyc", get(admin::pending_kyc))
        .route("/admin/kyc/:id/review", post(admin::review_kyc))
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state)
}
