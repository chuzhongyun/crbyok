-- Two-layer provider -> models schema for config.sqlite3.
--
-- A provider owns one connection configuration (name, protocol, URL, single
-- API key reference, default headers, extra params, and cached discovered
-- model list). Enabled models under that provider live in `provider_models`
-- and only carry per-model identifiers and optional overrides.

CREATE TABLE providers (
    id TEXT PRIMARY KEY,
    sort_order INTEGER NOT NULL DEFAULT 0,
    name TEXT NOT NULL,
    model_type TEXT NOT NULL CHECK(model_type IN ('openai', 'anthropic')),
    base_url TEXT NOT NULL,
    use_full_url INTEGER NOT NULL DEFAULT 0 CHECK(use_full_url IN (0, 1)),
    secret_ref TEXT NOT NULL,
    has_secret INTEGER NOT NULL DEFAULT 0 CHECK(has_secret IN (0, 1)),
    openai_endpoint TEXT NOT NULL DEFAULT '',
    openai_extra_params_enabled INTEGER NOT NULL DEFAULT 0 CHECK(openai_extra_params_enabled IN (0, 1)),
    openai_extra_params_json TEXT NOT NULL DEFAULT '{}',
    custom_headers_enabled INTEGER NOT NULL DEFAULT 0 CHECK(custom_headers_enabled IN (0, 1)),
    custom_headers_json TEXT NOT NULL DEFAULT '{}',
    anthropic_extra_params_enabled INTEGER NOT NULL DEFAULT 0 CHECK(anthropic_extra_params_enabled IN (0, 1)),
    anthropic_extra_params_json TEXT NOT NULL DEFAULT '{}',
    discovered_models_json TEXT NOT NULL DEFAULT '[]',
    discovered_at_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE provider_models (
    id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL REFERENCES providers(id) ON DELETE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0,
    model_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    tooltip_data TEXT NOT NULL DEFAULT '',
    hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN (0, 1)),
    reasoning_effort TEXT,
    context_window_tokens INTEGER,
    max_completion_tokens INTEGER,
    anthropic_max_tokens INTEGER,
    anthropic_thinking_effort TEXT,
    thinking_budget_tokens INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE(provider_id, model_id)
);

CREATE INDEX providers_sort ON providers(sort_order, name);
CREATE INDEX provider_models_provider_sort ON provider_models(provider_id, sort_order, display_name);

-- Forward-migrate any existing model_configs rows losslessly without risking
-- UNIQUE(provider_id, model_id) collisions or credential mismatches.
INSERT INTO providers (
    id, sort_order, name, model_type, base_url, use_full_url, secret_ref, has_secret,
    openai_endpoint, openai_extra_params_enabled, openai_extra_params_json,
    custom_headers_enabled, custom_headers_json,
    anthropic_extra_params_enabled, anthropic_extra_params_json,
    discovered_models_json, discovered_at_ms, created_at_ms, updated_at_ms
)
SELECT
    'provider-' || id,
    sort_order,
    COALESCE(NULLIF(TRIM(group_name), ''), base_url),
    model_type,
    base_url,
    use_full_url,
    secret_ref,
    has_secret,
    openai_endpoint,
    openai_extra_params_enabled,
    openai_extra_params_json,
    custom_headers_enabled,
    custom_headers_json,
    anthropic_extra_params_enabled,
    anthropic_extra_params_json,
    json_array(model_id),
    NULL,
    created_at_ms,
    updated_at_ms
FROM model_configs;

INSERT INTO provider_models (
    id, provider_id, sort_order, model_id, display_name, tooltip_data, hidden,
    reasoning_effort, context_window_tokens, max_completion_tokens,
    anthropic_max_tokens, anthropic_thinking_effort, thinking_budget_tokens,
    created_at_ms, updated_at_ms
)
SELECT
    id,
    'provider-' || id,
    sort_order,
    model_id,
    display_name,
    tooltip_data,
    hidden,
    reasoning_effort,
    context_window_tokens,
    max_completion_tokens,
    anthropic_max_tokens,
    anthropic_thinking_effort,
    thinking_budget_tokens,
    created_at_ms,
    updated_at_ms
FROM model_configs;

DROP TABLE model_configs;
