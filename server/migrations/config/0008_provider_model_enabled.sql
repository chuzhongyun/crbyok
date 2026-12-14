-- Adds a model-level enable switch so toggling a provider model off and back on
-- preserves its stable ID and per-model overrides instead of deleting the row
-- and generating a new UUID.
ALTER TABLE provider_models
    ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1));
