ALTER TABLE provider_models ADD COLUMN backup_model_id TEXT
    REFERENCES provider_models(id) ON DELETE SET NULL CHECK (backup_model_id IS NULL OR backup_model_id <> id);
CREATE INDEX provider_models_backup ON provider_models(backup_model_id) WHERE backup_model_id IS NOT NULL;
