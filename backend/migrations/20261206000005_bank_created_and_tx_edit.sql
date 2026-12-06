ALTER TABLE piggy_banks
    ADD COLUMN IF NOT EXISTS created_at TIMESTAMPTZ NOT NULL DEFAULT NOW();

UPDATE piggy_banks
SET created_at = updated_at
WHERE created_at > updated_at;

ALTER TABLE transactions
    ADD COLUMN IF NOT EXISTS updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW();

UPDATE transactions
SET updated_at = created_at
WHERE updated_at < created_at;
