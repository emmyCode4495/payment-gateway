-- Auth, roles, restrictions, sessions, one-time codes, API keys and KYC.

ALTER TABLE users
    ADD COLUMN role                VARCHAR(20) NOT NULL DEFAULT 'user'
        CHECK (role IN ('user','merchant','support','admin','super_admin')),
    ADD COLUMN email_verified_at   TIMESTAMPTZ,
    -- Restrictions are finer than suspension: the user can still log in.
    ADD COLUMN post_no_debit       BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN post_no_credit      BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN status_reason       TEXT,
    ADD COLUMN failed_login_count  INT NOT NULL DEFAULT 0,
    ADD COLUMN locked_until        TIMESTAMPTZ,
    ADD COLUMN last_login_at       TIMESTAMPTZ,
    ADD COLUMN password_changed_at TIMESTAMPTZ,
    ADD COLUMN kyc_tier            SMALLINT NOT NULL DEFAULT 0,
    ADD COLUMN pin_hash            TEXT,
    ADD COLUMN pin_failed_count    INT NOT NULL DEFAULT 0,
    ADD COLUMN pin_locked_until    TIMESTAMPTZ,
    ADD COLUMN totp_secret_enc     TEXT,
    ADD COLUMN totp_enabled        BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN totp_last_step      BIGINT;

CREATE UNIQUE INDEX users_email_lower_key ON users (lower(email));

-- One row per logged-in device. Deleting access = setting revoked_at.
CREATE TABLE sessions (
    id                    UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id               UUID NOT NULL REFERENCES users(id),
    refresh_hash          TEXT NOT NULL UNIQUE,
    previous_refresh_hash TEXT,            -- detects a replayed (stolen) refresh token
    ip_address            TEXT,
    user_agent            TEXT,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_used_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at            TIMESTAMPTZ NOT NULL,
    revoked_at            TIMESTAMPTZ
);
CREATE INDEX idx_sessions_user ON sessions(user_id);
CREATE INDEX idx_sessions_previous ON sessions(previous_refresh_hash);

CREATE TABLE one_time_codes (
    id         UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id    UUID NOT NULL REFERENCES users(id),
    purpose    VARCHAR(30) NOT NULL CHECK (purpose IN ('verify_email','reset_password')),
    code_hash  TEXT NOT NULL,
    attempts   INT NOT NULL DEFAULT 0,
    expires_at TIMESTAMPTZ NOT NULL,
    used_at    TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_codes_user ON one_time_codes(user_id, purpose);

CREATE TABLE recovery_codes (
    user_id   UUID NOT NULL REFERENCES users(id),
    code_hash TEXT NOT NULL,
    used_at   TIMESTAMPTZ,
    PRIMARY KEY (user_id, code_hash)
);

CREATE TABLE api_keys (
    id           UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id      UUID NOT NULL REFERENCES users(id),
    name         VARCHAR(60) NOT NULL,
    mode         VARCHAR(4) NOT NULL CHECK (mode IN ('test','live')),
    key_hash     TEXT NOT NULL UNIQUE,
    last4        VARCHAR(4) NOT NULL,
    last_used_at TIMESTAMPTZ,
    revoked_at   TIMESTAMPTZ,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE kyc_submissions (
    id               UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id          UUID NOT NULL REFERENCES users(id),
    id_type          VARCHAR(10) NOT NULL CHECK (id_type IN ('bvn','nin')),
    id_hash          TEXT NOT NULL,          -- the raw number is never stored
    id_last4         VARCHAR(4) NOT NULL,
    date_of_birth    DATE NOT NULL,
    address          TEXT NOT NULL,
    status           VARCHAR(10) NOT NULL DEFAULT 'pending'
                       CHECK (status IN ('pending','approved','rejected')),
    rejection_reason TEXT,
    reviewed_by      UUID REFERENCES users(id),
    reviewed_at      TIMESTAMPTZ,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX kyc_one_pending ON kyc_submissions(user_id) WHERE status = 'pending';
