-- Single shared sequence ensures a monotonic sync cursor across piggy_banks and transactions.
CREATE SEQUENCE IF NOT EXISTS sync_seq START 1;

CREATE TABLE IF NOT EXISTS users (
    id UUID PRIMARY KEY,
    email TEXT UNIQUE NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS piggy_banks (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    target_amount BIGINT NOT NULL CHECK (target_amount >= 0),
    initial_balance BIGINT NOT NULL DEFAULT 0 CHECK (initial_balance >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ NULL,
    server_seq BIGINT NOT NULL DEFAULT nextval('sync_seq')
);

CREATE INDEX IF NOT EXISTS idx_piggy_banks_user_seq
    ON piggy_banks(user_id, server_seq);

CREATE TABLE IF NOT EXISTS transactions (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    piggy_bank_id UUID NOT NULL REFERENCES piggy_banks(id) ON DELETE CASCADE,
    tx_type SMALLINT NOT NULL CHECK (tx_type IN (1, -1)),
    amount BIGINT NOT NULL CHECK (amount > 0),
    note TEXT NULL,
    occurred_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at TIMESTAMPTZ NULL,
    server_seq BIGINT NOT NULL DEFAULT nextval('sync_seq')
);

CREATE INDEX IF NOT EXISTS idx_transactions_user_seq
    ON transactions(user_id, server_seq);

CREATE INDEX IF NOT EXISTS idx_transactions_active_bank
    ON transactions(piggy_bank_id)
    WHERE deleted_at IS NULL;
