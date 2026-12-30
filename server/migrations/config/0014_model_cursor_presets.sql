-- Per-model default Cursor catalog presets (Context, Effort, Fast).
-- Existing rows default to NULL, meaning follow the model's declared defaults.
ALTER TABLE provider_models ADD COLUMN preset_context TEXT;
ALTER TABLE provider_models ADD COLUMN preset_effort TEXT;
ALTER TABLE provider_models ADD COLUMN preset_fast INTEGER
    CHECK (preset_fast IS NULL OR preset_fast IN (0, 1));
