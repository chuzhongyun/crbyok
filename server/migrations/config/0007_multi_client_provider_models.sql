-- Multi-client targeting for providers and models in config.sqlite3.
--
-- Providers carry `enabled_clients_json` (default all three supported harnesses).
-- Models replace the single-client `hidden` flag with `visible_clients_json`:
--   NULL   = inherit the parent provider's `enabled_clients_json`
--   '[]'   = hidden from every client picker (still directly callable)
--   '[..]' = visible only in the listed clients (intersected with parent provider)

ALTER TABLE providers
ADD COLUMN enabled_clients_json TEXT NOT NULL DEFAULT '["cursor","codex","claude_code"]';

CREATE TABLE provider_models_new (
    id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    model_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    tooltip_data TEXT NOT NULL DEFAULT '',
    visible_clients_json TEXT,
    reasoning_effort TEXT,
    supported_reasoning_levels_json TEXT NOT NULL DEFAULT '[]',
    context_window_tokens INTEGER,
    max_completion_tokens INTEGER,
    anthropic_max_tokens INTEGER,
    anthropic_thinking_effort TEXT,
    thinking_budget_tokens INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE(provider_id, model_id)
);

INSERT INTO provider_models_new (
    id, provider_id, sort_order, model_id, display_name, tooltip_data,
    visible_clients_json, reasoning_effort, supported_reasoning_levels_json,
    context_window_tokens, max_completion_tokens, anthropic_max_tokens,
    anthropic_thinking_effort, thinking_budget_tokens, created_at_ms, updated_at_ms
)
SELECT
    id, provider_id, sort_order, model_id, display_name, tooltip_data,
    CASE WHEN hidden != 0 THEN '[]' ELSE NULL END,
    reasoning_effort, supported_reasoning_levels_json,
    context_window_tokens, max_completion_tokens, anthropic_max_tokens,
    anthropic_thinking_effort, thinking_budget_tokens, created_at_ms, updated_at_ms
FROM provider_models;

DROP TABLE provider_models;
ALTER TABLE provider_models_new RENAME TO provider_models;

CREATE INDEX provider_models_provider_sort
    ON provider_models(provider_id, sort_order, display_name);
