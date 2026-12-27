-- Payment Infrastructure Schema
-- Double-entry ledger design inspired by real banking systems

-- Enable UUID extension
CREATE EXTENSION IF NOT EXISTS "uuid-ossp";

-- Currencies we support (multi-currency)
CREATE TABLE currencies (
    code        CHAR(3) PRIMARY KEY,          -- ISO 4217 e.g. NGN, USD, GHS
    name        VARCHAR(50) NOT NULL,
    decimal_places SMALLINT NOT NULL DEFAULT 2,
    is_active   BOOLEAN NOT NULL DEFAULT true,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO currencies (code, name, decimal_places) VALUES
    ('NGN', 'Nigerian Naira', 2),
    ('USD', 'US Dollar', 2),
    ('GHS', 'Ghanaian Cedi', 2),
    ('KES', 'Kenyan Shilling', 2),
    ('ZAR', 'South African Rand', 2);

-- Users (simplified for now)
CREATE TABLE users (
    id          UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    email       VARCHAR(255) NOT NULL UNIQUE,
    full_name   VARCHAR(255) NOT NULL,
    phone       VARCHAR(20),
    password_hash TEXT,
    status      VARCHAR(20) NOT NULL DEFAULT 'active'
                    CHECK (status IN ('active', 'suspended', 'closed')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Wallets (one per currency per user)
CREATE TABLE wallets (
    id              UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id         UUID NOT NULL REFERENCES users(id),
    currency_code   CHAR(3) NOT NULL REFERENCES currencies(code),
    -- Balance is NEVER updated directly. Only via ledger entries.
    -- We keep a denormalized balance for fast reads, but it is always
    -- derived from the ledger for critical operations.
    available_balance NUMERIC(20, 4) NOT NULL DEFAULT 0
                      CHECK (available_balance >= 0),
    ledger_balance    NUMERIC(20, 4) NOT NULL DEFAULT 0, -- includes pending
    status          VARCHAR(20) NOT NULL DEFAULT 'active'
                      CHECK (status IN ('active', 'frozen', 'closed')),
    version         BIGINT NOT NULL DEFAULT 0, -- optimistic locking
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (user_id, currency_code)
);

CREATE INDEX idx_wallets_user ON wallets(user_id);

-- Transaction types
-- deposit, withdrawal, transfer, fee, reversal, adjustment

-- Main transactions table (business intent)
CREATE TABLE transactions (
    id              UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    reference       VARCHAR(64) NOT NULL UNIQUE, -- human / external reference
    idempotency_key VARCHAR(128) UNIQUE,         -- prevents duplicate processing
    type            VARCHAR(30) NOT NULL
                      CHECK (type IN (
                        'deposit', 'withdrawal', 'transfer',
                        'fee', 'reversal', 'adjustment', 'refund'
                      )),
    status          VARCHAR(20) NOT NULL DEFAULT 'pending'
                      CHECK (status IN (
                        'pending', 'processing', 'successful',
                        'failed', 'reversed', 'cancelled'
                      )),
    amount          NUMERIC(20, 4) NOT NULL CHECK (amount > 0),
    currency_code   CHAR(3) NOT NULL REFERENCES currencies(code),
    fee             NUMERIC(20, 4) NOT NULL DEFAULT 0,
    description     TEXT,
    -- Parties
    source_wallet_id UUID REFERENCES wallets(id),
    dest_wallet_id   UUID REFERENCES wallets(id),
    -- External provider info (simulated for now)
    provider        VARCHAR(50),          -- e.g. 'simulated', 'paystack', 'flutterwave'
    provider_ref    VARCHAR(128),
    -- Metadata
    metadata        JSONB DEFAULT '{}',
    failure_reason  TEXT,
    processed_at    TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_transactions_reference ON transactions(reference);
CREATE INDEX idx_transactions_idempotency ON transactions(idempotency_key);
CREATE INDEX idx_transactions_status ON transactions(status);
CREATE INDEX idx_transactions_source ON transactions(source_wallet_id);
CREATE INDEX idx_transactions_dest ON transactions(dest_wallet_id);
CREATE INDEX idx_transactions_created ON transactions(created_at DESC);

-- Double-entry ledger (the source of truth for balances)
-- Every money movement creates TWO entries: debit + credit
CREATE TABLE ledger_entries (
    id              UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    transaction_id  UUID NOT NULL REFERENCES transactions(id),
    wallet_id       UUID NOT NULL REFERENCES wallets(id),
    -- DEBIT increases liability (money leaving the wallet from system view?
    -- Convention in this system:
    --   Credit to a user wallet = money into the wallet (increases balance)
    --   Debit  to a user wallet = money out of the wallet (decreases balance)
    entry_type      VARCHAR(10) NOT NULL CHECK (entry_type IN ('debit', 'credit')),
    amount          NUMERIC(20, 4) NOT NULL CHECK (amount > 0),
    currency_code   CHAR(3) NOT NULL REFERENCES currencies(code),
    balance_after   NUMERIC(20, 4) NOT NULL, -- running balance after this entry
    description     TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_ledger_wallet ON ledger_entries(wallet_id);
CREATE INDEX idx_ledger_tx ON ledger_entries(transaction_id);
CREATE INDEX idx_ledger_created ON ledger_entries(created_at);

-- Audit log (immutable)
CREATE TABLE audit_logs (
    id              UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    entity_type     VARCHAR(50) NOT NULL,   -- 'transaction', 'wallet', 'user'
    entity_id       UUID NOT NULL,
    action          VARCHAR(50) NOT NULL,   -- 'created', 'status_changed', 'balance_updated'
    actor_id        UUID,                   -- who triggered it (user or system)
    old_values      JSONB,
    new_values      JSONB,
    ip_address      INET,
    user_agent      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_audit_entity ON audit_logs(entity_type, entity_id);
CREATE INDEX idx_audit_created ON audit_logs(created_at DESC);

-- Webhook events (outgoing)
CREATE TABLE webhook_events (
    id              UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    event_type      VARCHAR(50) NOT NULL,   -- 'transaction.successful', 'transfer.failed'
    transaction_id  UUID REFERENCES transactions(id),
    payload         JSONB NOT NULL,
    target_url      TEXT NOT NULL,
    status          VARCHAR(20) NOT NULL DEFAULT 'pending'
                      CHECK (status IN ('pending', 'delivered', 'failed', 'abandoned')),
    attempts        INT NOT NULL DEFAULT 0,
    last_attempt_at TIMESTAMPTZ,
    next_retry_at   TIMESTAMPTZ,
    response_code   INT,
    response_body   TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_webhook_status ON webhook_events(status, next_retry_at);

-- Idempotency store (also mirrored in Redis for speed)
CREATE TABLE idempotency_keys (
    key             VARCHAR(128) PRIMARY KEY,
    request_hash    VARCHAR(64),            -- hash of the request body
    response_code   INT,
    response_body   JSONB,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at      TIMESTAMPTZ NOT NULL
);

CREATE INDEX idx_idempotency_expires ON idempotency_keys(expires_at);

-- Reconciliation runs
CREATE TABLE reconciliation_runs (
    id              UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    started_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at    TIMESTAMPTZ,
    status          VARCHAR(20) NOT NULL DEFAULT 'running',
    wallets_checked INT DEFAULT 0,
    mismatches_found INT DEFAULT 0,
    details         JSONB
);
