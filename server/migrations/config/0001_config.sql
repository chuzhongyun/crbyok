-- Durable configuration database (config.sqlite3).
--
-- Only data that must survive a runtime reset lives here: configured models and
-- user settings. Nothing in this file references the runtime database; call
-- history snapshots model identity instead of pointing at these rows.
--
-- This is a baseline schema for the 2.0 storage generation. The 1.x migration
-- chain is deliberately absent: 2.0 never imports or upgrades 1.x data.

CREATE TABLE model_configs (
    id TEXT PRIMARY KEY,
    secret_ref TEXT NOT NULL,
    has_secret INTEGER NOT NULL DEFAULT 0 CHECK(has_secret IN (0, 1)),
    sort_order INTEGER NOT NULL DEFAULT 0,
    display_name TEXT NOT NULL,
    group_name TEXT,
    hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN (0, 1)),
    model_type TEXT NOT NULL CHECK(model_type IN ('openai', 'anthropic')),
    base_url TEXT NOT NULL,
    use_full_url INTEGER NOT NULL DEFAULT 0 CHECK(use_full_url IN (0, 1)),
    tooltip_data TEXT NOT NULL,
    model_id TEXT NOT NULL,
    reasoning_effort TEXT,
    openai_endpoint TEXT NOT NULL DEFAULT '',
    openai_extra_params_enabled INTEGER NOT NULL DEFAULT 0 CHECK(openai_extra_params_enabled IN (0, 1)),
    openai_extra_params_json TEXT NOT NULL DEFAULT '{}',
    custom_headers_enabled INTEGER NOT NULL DEFAULT 0 CHECK(custom_headers_enabled IN (0, 1)),
    custom_headers_json TEXT NOT NULL DEFAULT '{}',
    anthropic_extra_params_enabled INTEGER NOT NULL DEFAULT 0 CHECK(anthropic_extra_params_enabled IN (0, 1)),
    anthropic_extra_params_json TEXT NOT NULL DEFAULT '{}',
    context_window_tokens INTEGER,
    max_completion_tokens INTEGER,
    anthropic_max_tokens INTEGER,
    anthropic_thinking_effort TEXT,
    thinking_budget_tokens INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE INDEX model_configs_sort ON model_configs(sort_order, display_name);

-- One typed record per setting. The value is JSON because the shapes differ per
-- key (ports, proxy, pricing, storage policy); the key set is closed in
-- `storage::settings` and a typo reads as the default rather than as data loss.
CREATE TABLE service_settings (
    setting_key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

INSERT OR IGNORE INTO service_settings(setting_key, value_json, updated_at_ms)
VALUES ('llm_detailed_logging', 'false', 0);
