-- Refuse to drop active grants. The preflight in migrations.rs names the conflict.
CREATE TEMP TABLE no_active_backups (n INTEGER CHECK(n=0));
INSERT INTO no_active_backups SELECT COUNT(backup_model_id) FROM provider_models;
DROP TABLE no_active_backups;
DROP INDEX provider_models_backup;
ALTER TABLE provider_models DROP COLUMN backup_model_id;
