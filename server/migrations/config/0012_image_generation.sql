ALTER TABLE provider_models
ADD COLUMN image_generation INTEGER NOT NULL DEFAULT 0 CHECK (image_generation IN (0, 1));
