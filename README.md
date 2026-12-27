# Payment Infrastructure Backend (Rust)

A learning-oriented payment system inspired by **Paystack**, **Flutterwave** and digital banking platforms.

Built with:

- **Rust** + **Axum** (HTTP)
- **PostgreSQL** + **SQLx** (persistence & transactions)
- **Redis** (idempotency cache)
- **Tokio** (async runtime)
- **Docker Compose** (local Postgres + Redis)

## Features implemented

| Feature                    | Status |
|---------------------------|--------|
| Digital wallets           | ✅     |
| Multi-currency            | ✅     |
| Deposits (simulated)      | ✅     |
| Withdrawals (simulated)   | ✅     |
| Peer-to-peer transfers    | ✅     |
| Double-entry ledger       | ✅     |
| Idempotency keys          | ✅     |
| Transaction history       | ✅     |
| Audit logs                | ✅     |
| Payment status tracking   | ✅     |
| Webhook event queue       | ✅ (simulated delivery) |
| Optimistic locking        | ✅     |
| Database transactions     | ✅     |

## Architecture highlights (what you will master)

### 1. Double-entry ledger
Every money movement creates balanced debit + credit entries.  
Wallet balances are updated only through the ledger service, never directly.

### 2. Idempotency
`Idempotency-Key` header (or body field) prevents duplicate charges.  
Redis is the fast path; Postgres is the source of truth.

### 3. Concurrent safety
- `SELECT … FOR UPDATE` locks wallets in a consistent order
- Optimistic version column on wallets
- All critical work happens inside a single Postgres transaction

### 4. Money handling
Uses `rust_decimal` — never floating point for financial amounts.

## Quick start

### 1. Start infrastructure

```bash
docker compose up -d
```

### 2. Run the API

```bash
cp .env.example .env
cargo run
```

The server listens on `http://localhost:3000`.

### 3. Try the flow

```bash
# Create two users
curl -s -X POST http://localhost:3000/users \
  -H 'Content-Type: application/json' \
  -d '{"email":"alice@example.com","full_name":"Alice"}' | jq

curl -s -X POST http://localhost:3000/users \
  -H 'Content-Type: application/json' \
  -d '{"email":"bob@example.com","full_name":"Bob"}' | jq

# Create NGN wallets (replace USER_ID)
curl -s -X POST http://localhost:3000/users/USER_ID/wallets \
  -H 'Content-Type: application/json' \
  -d '{"currency_code":"NGN"}' | jq

# Deposit 50,000 NGN
curl -s -X POST http://localhost:3000/users/USER_ID/deposits \
  -H 'Content-Type: application/json' \
  -H 'Idempotency-Key: dep-001' \
  -d '{"amount":"50000.00","currency_code":"NGN","description":"Initial funding"}' | jq

# Transfer 10,000 to Bob
curl -s -X POST http://localhost:3000/users/ALICE_ID/transfers \
  -H 'Content-Type: application/json' \
  -H 'Idempotency-Key: trf-001' \
  -d '{"amount":"10000.00","currency_code":"NGN","dest_user_id":"BOB_ID"}' | jq

# History
curl -s http://localhost:3000/users/USER_ID/transactions | jq
```

## Project layout

```
src/
├── main.rs              # Entry point, AppState
├── api/                 # Axum handlers & routes
├── domain/              # Models, Money type, DTOs
├── services/            # Business logic
│   ├── wallet.rs        # Users, wallets, deposit, withdraw
│   ├── transfer.rs      # P2P transfers
│   ├── ledger.rs        # Double-entry posting
│   ├── idempotency.rs   # Redis + Postgres idempotency
│   └── webhook.rs       # Outgoing webhook queue
├── infra/               # DB, Redis, Config
└── error/               # Typed errors → HTTP responses
migrations/
└── 001_init.sql         # Full schema
```

## Next steps for you

1. Add authentication (JWT / API keys)
2. Real provider adapters (Paystack, Flutterwave) behind a trait
3. Background worker for webhooks with exponential backoff
4. Reconciliation job that compares ledger vs wallet balances
5. Fee engine
6. Multi-currency FX transfers
7. Proper `sqlx migrate` instead of include_str
8. Integration tests with `testcontainers`

## Learning path

You are starting with Rust — this project deliberately shows:

- Ownership & borrowing in service methods
- `async` / `await` with Tokio
- Error handling with `thiserror` + `IntoResponse`
- Database transactions (`pool.begin()`)
- Strong typing for money and statuses
- Layered architecture (api → services → infra)

Read the code in this order:

1. `domain/models.rs` + `domain/money.rs`
2. `services/ledger.rs` (most important)
3. `services/wallet.rs` / `transfer.rs`
4. `services/idempotency.rs`
5. `api/handlers.rs`

Happy building! 🦀
