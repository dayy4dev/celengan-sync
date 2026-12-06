ALTER TABLE piggy_banks
    ADD COLUMN IF NOT EXISTS plan_amount BIGINT NOT NULL DEFAULT 0 CHECK (plan_amount >= 0),
    ADD COLUMN IF NOT EXISTS plan_frequency TEXT NOT NULL DEFAULT 'none' CHECK (plan_frequency IN ('none', 'daily', 'weekly', 'monthly')),
    ADD COLUMN IF NOT EXISTS cover_image_key TEXT NULL;
