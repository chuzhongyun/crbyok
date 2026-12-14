//! Typed v2 control API.
//!
//! The contract lives in `crates/control-api`; every handler here maps a
//! server domain record onto those DTOs. All v1 control routes have been
//! removed.
mod about;
mod calls;
mod error;
mod harness;
mod mapping;
mod meta;
mod models;
mod overview;
mod plugins;
mod promotions;
mod providers;
mod settings;
mod storage;

use axum::{
    middleware,
    routing::{delete, get, post, put},
    Router,
};

use crate::control::ControlService;

use error::ApiError;

pub(crate) fn router() -> Router<ControlService> {
    Router::new()
        // Meta & overview
        .route("/meta", get(meta::get))
        .route("/overview", get(overview::get))
        // Providers
        .route("/providers", get(providers::list).post(providers::create))
        .route("/providers/import-magpie", post(providers::import_magpie))
        .route("/providers/favicon", post(providers::fetch_favicon))
        .route(
            "/providers/{provider_id}",
            put(providers::update).delete(providers::remove),
        )
        .route(
            "/providers/{provider_id}/discover",
            post(providers::discover),
        )
        .route(
            "/providers/{provider_id}/models",
            put(providers::sync_models),
        )
        .route(
            "/providers/{provider_id}/models/{model_id}",
            put(providers::update_model),
        )
        // Models
        .route("/models", get(models::list).post(models::create))
        .route("/models/order", put(models::reorder))
        .route("/models/discover", post(models::discover))
        .route(
            "/models/{model_id}",
            put(models::update).delete(models::remove),
        )
        .route(
            "/models/{model_id}/tests/{test_id}",
            post(models::test).delete(models::cancel_test),
        )
        // Calls
        .route("/calls", get(calls::list))
        .route("/calls/{call_id}", get(calls::detail))
        .route("/calls/{call_id}/request", get(calls::request))
        .route("/calls/{call_id}/response", get(calls::response))
        .route("/calls/{call_id}/trace", get(calls::trace))
        // Harness, CA trust, self-test, diagnostics
        .route("/harness/cursor/status", get(harness::status))
        .route(
            "/harness/cursor/ca/initialize",
            post(harness::initialize_ca),
        )
        .route("/harness/cursor/ca/reinstall", post(harness::reinstall_ca))
        .route("/harness/cursor/enabled", put(harness::set_enabled))
        .route("/harness/cursor/auto-update", put(harness::set_auto_update))
        .route("/harness/cursor/restart", post(harness::restart_cursor))
        .route("/harness/cursor/selftest", post(harness::self_test))
        .route(
            "/harness/cursor/ca/user-trust",
            get(harness::linux_ca_status)
                .post(harness::install_linux_ca)
                .delete(harness::remove_linux_ca),
        )
        .route("/harness/codex/status", get(harness::codex_status))
        .route("/harness/codex/config", put(harness::codex_update_config))
        .route("/harness/codex/enabled", put(harness::codex_set_enabled))
        .route("/harness/codex/test", post(harness::codex_test))
        .route(
            "/harness/claude-code/status",
            get(harness::claude_code_status),
        )
        .route(
            "/harness/claude-code/config",
            put(harness::claude_code_update_config),
        )
        .route(
            "/harness/claude-code/enabled",
            put(harness::claude_code_set_enabled),
        )
        .route("/harness/claude-code/test", post(harness::claude_code_test))
        .route("/diagnostics", get(harness::download_diagnostics))
        // Plugins
        .route("/plugins", get(plugins::list))
        .route("/plugins/browsers", get(plugins::list_browsers))
        .route("/plugins/registry", get(plugins::registry_list))
        .route("/plugins/registry/install", post(plugins::registry_install))
        .route(
            "/plugins/registry/install/status",
            get(plugins::registry_install_status),
        )
        .route("/plugins/installed/{plugin_id}", delete(plugins::uninstall))
        .route(
            "/plugins/runtime",
            get(plugins::runtime_status)
                .post(plugins::initialize_runtime)
                .delete(plugins::cancel_runtime_initialization),
        )
        .route(
            "/plugins/oauth/{session_id}/poll",
            post(plugins::oauth_poll),
        )
        .route(
            "/plugins/{plugin_id}",
            get(plugins::get).delete(plugins::remove),
        )
        .route(
            "/plugins/{plugin_id}/settings",
            put(plugins::update_settings),
        )
        .route("/plugins/{plugin_id}/open-url", post(plugins::open_url))
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/add/{method_id}/begin",
            post(plugins::oauth_begin),
        )
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/add/{method_id}/submit",
            post(plugins::form_submit),
        )
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/import",
            post(plugins::import_resources),
        )
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/export",
            get(plugins::export_resources),
        )
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/{resource_id}",
            delete(plugins::delete_resource),
        )
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/{resource_id}/settings",
            put(plugins::update_resource_settings),
        )
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/{resource_id}/refresh",
            post(plugins::refresh_resource),
        )
        .route(
            "/plugins/{plugin_id}/resources/{resource_type}/{resource_id}/actions/{action_id}",
            post(plugins::resource_action),
        )
        .route(
            "/plugins/{plugin_id}/providers/{provider_id}/models/sync",
            post(plugins::sync_models),
        )
        .route(
            "/plugins/{plugin_id}/providers/{provider_id}/models/enabled",
            put(plugins::set_model_enabled),
        )
        // Settings
        .route(
            "/settings/observability",
            get(settings::get_observability).put(settings::update_observability),
        )
        .route(
            "/settings/run-mode",
            get(settings::get_run_mode).put(settings::update_run_mode),
        )
        .route(
            "/settings/ports",
            get(settings::get_ports).put(settings::update_ports),
        )
        .route(
            "/settings/external-api",
            get(settings::get_external_api).put(settings::update_external_api),
        )
        .route(
            "/settings/proxy",
            get(settings::get_proxy).put(settings::update_proxy),
        )
        .route(
            "/settings/tab",
            get(settings::get_tab).put(settings::update_tab),
        )
        .route(
            "/settings/plugin-registries",
            get(settings::get_plugin_registries).put(settings::update_plugin_registries),
        )
        .route(
            "/settings/default-headers",
            get(settings::get_default_headers).put(settings::update_default_headers),
        )
        .route(
            "/settings/default-headers/presets",
            get(settings::default_headers_presets),
        )
        .route(
            "/settings/redaction",
            get(settings::get_redaction).put(settings::update_redaction),
        )
        .route(
            "/settings/redaction/preview",
            post(settings::preview_redaction),
        )
        .route(
            "/settings/redaction/local-model",
            get(settings::get_redaction_local_model).delete(settings::delete_redaction_local_model),
        )
        .route(
            "/settings/redaction/local-model/download",
            post(settings::download_redaction_local_model),
        )
        .route(
            "/settings/desktop",
            get(settings::get_desktop).put(settings::update_desktop),
        )
        .route(
            "/settings/cursor-errors",
            get(settings::get_cursor_errors).put(settings::update_cursor_errors),
        )
        .route(
            "/settings/commit",
            get(settings::get_commit).put(settings::update_commit),
        )
        .route(
            "/settings/pricing",
            get(settings::get_pricing).put(settings::update_pricing),
        )
        // Storage
        .route(
            "/storage/quota",
            get(storage::get_quota).put(storage::update_quota),
        )
        .route("/storage/report", get(storage::report))
        .route("/storage/tables", get(storage::tables))
        .route(
            "/storage/statistics",
            get(storage::get_statistics).delete(storage::clear_statistics),
        )
        .route(
            "/storage/retention",
            get(storage::get_retention).put(storage::update_retention),
        )
        .route("/storage/conversations", get(storage::list_conversations))
        .route(
            "/storage/conversations/{conversation_id}/pin",
            put(storage::pin_conversation),
        )
        .route(
            "/storage/conversations/{conversation_id}/export/markdown",
            get(storage::export_conversation_markdown),
        )
        .route(
            "/storage/conversation-sizes",
            post(storage::conversation_sizes),
        )
        .route(
            "/storage/conversation-size",
            post(storage::conversation_bytes),
        )
        .route("/storage/prune", post(storage::prune))
        .route("/storage/maintain", post(storage::maintain))
        .route(
            "/storage/jobs",
            get(storage::list_jobs).post(storage::start_job),
        )
        .route(
            "/storage/jobs/{job_id}",
            get(storage::get_job).delete(storage::cancel_job),
        )
        .route("/storage/events", get(storage::list_events))
        .route("/storage/reset-runtime", post(storage::reset_runtime))
        .route("/storage/export/archive", post(storage::export_archive))
        .route("/storage/import/archive", post(storage::import_archive))
        // Promotions
        .route("/promotions", get(promotions::list))
        .route("/promotions/images/{file_name}", get(promotions::image))
        .route("/promotions/{ad_id}/dismissals", post(promotions::dismiss))
        // About
        .route("/about", get(about::get))
        .fallback(not_found)
        .layer(middleware::from_fn(error::with_request_id))
}

async fn not_found() -> ApiError {
    ApiError::not_found("no such v2 control route")
}

#[cfg(test)]
mod tests {
    use super::router;

    #[test]
    fn router_builds_without_overlapping_routes() {
        let _ = router();
    }
}
