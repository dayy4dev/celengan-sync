ALTER TABLE piggy_banks
    ADD COLUMN IF NOT EXISTS currency TEXT NOT NULL DEFAULT 'IDR'
    CHECK (char_length(currency) = 3);
