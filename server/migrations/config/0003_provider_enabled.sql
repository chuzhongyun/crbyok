-- Adds a provider-level enable switch so users can disable a provider and all
-- of its models without losing their saved model selections or overrides.
ALTER TABLE providers
    ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0, 1));
