ALTER TABLE provider_models
ADD COLUMN supported_reasoning_levels_json TEXT NOT NULL DEFAULT '[]';
