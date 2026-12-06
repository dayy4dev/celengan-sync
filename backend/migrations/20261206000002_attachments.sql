ALTER TABLE transactions
    ADD COLUMN IF NOT EXISTS attachment_key TEXT NULL;
