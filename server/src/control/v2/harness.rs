//! Cursor harness, CA trust, and self-test endpoints.
use axum::{
    extract::State,
    http::{header, HeaderMap},
    Json,
};
use control_api as api;

use crate::control::{selftest, ControlService};

use super::{
    error::{ApiJson, ApiResult},
    mapping,
};

pub(super) async fn status(
    headers: HeaderMap,
    State(service): State<ControlService>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    let force_refresh = headers
        .get(header::CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|directive| directive.trim().eq_ignore_ascii_case("no-cache"))
        });
    Ok(Json(mapping::harness_status(
        service.cursor_harness().status(force_refresh).await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn initialize_ca(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service.cursor_harness().initialize_ca().await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn reinstall_ca(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::ReinstallCursorCaRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service
            .cursor_harness()
            .reinstall_ca(input.regenerate)
            .await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn set_enabled(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetCursorEnabledRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service.cursor_harness().set_enabled(input.enabled).await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn set_auto_update(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetCursorEnabledRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service
            .cursor_harness()
            .set_auto_update_enabled(input.enabled)
            .await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn set_official_models(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetCursorOfficialModelsRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    // The catalog reads this preference on every request. No proxy restart.
    service
        .store()
        .set_cursor_official_models(input.mode)
        .await?;
    Ok(Json(mapping::harness_status(
        service.cursor_harness().snapshot().await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn set_http2(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetCursorEnabledRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service
            .cursor_harness()
            .set_http2_preferred(input.enabled)
            .await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn set_molten_relay(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetCursorEnabledRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service
            .cursor_harness()
            .set_molten_relay_enabled(input.enabled)
            .await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn restart_cursor(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::RestartCursorRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service
            .cursor_harness()
            .restart_cursor(input.use_local_proxy)
            .await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn switch_account(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SwitchCursorAccountRequest>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service
            .cursor_harness()
            .switch_account(mapping::domain_switch_cursor_account_target(input.mode))
            .await?,
        service.public_tab_outage_count(),
    )))
}

pub(super) async fn self_test(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::CursorSelfTestInput>,
) -> ApiResult<Json<api::CursorSelfTestReport>> {
    let Json(report) = selftest::run(
        State(service),
        Json(selftest::SelfTestInput {
            model_id: input.model_id,
            paid_model_test: input.paid_model_test,
        }),
    )
    .await?;
    Ok(Json(mapping::selftest_report(report)))
}

pub(super) async fn linux_ca_status(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::LinuxCaTrustStatus>> {
    Ok(Json(mapping::linux_ca_status(
        service.cursor_harness().linux_ca_status().await?,
    )))
}

pub(super) async fn install_linux_ca(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service.cursor_harness().install_linux_ca().await?,
        service.public_tab_outage_count(),
    )))
}

fn wants_no_cache(headers: &HeaderMap) -> bool {
    headers
        .get(header::CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|directive| directive.trim().eq_ignore_ascii_case("no-cache"))
        })
}

pub(super) async fn codex_status(
    headers: HeaderMap,
    State(service): State<ControlService>,
) -> ApiResult<Json<api::CodexHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .codex_status(wants_no_cache(&headers))
            .await?,
    ))
}

pub(super) async fn codex_update_config(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::CodexHarnessConfig>,
) -> ApiResult<Json<api::CodexHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .update_codex_config(input)
            .await?,
    ))
}

pub(super) async fn codex_set_enabled(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetHarnessEnabledRequest>,
) -> ApiResult<Json<api::CodexHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .set_codex_enabled(input.enabled)
            .await?,
    ))
}

pub(super) async fn codex_test(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::HarnessConnectivityResult>> {
    Ok(Json(service.client_harnesses().test_codex().await?))
}

pub(super) async fn claude_code_status(
    headers: HeaderMap,
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ClaudeCodeHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .claude_code_status(wants_no_cache(&headers))
            .await?,
    ))
}

pub(super) async fn claude_code_update_config(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::ClaudeCodeHarnessConfig>,
) -> ApiResult<Json<api::ClaudeCodeHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .update_claude_code_config(input)
            .await?,
    ))
}

pub(super) async fn claude_code_set_enabled(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetHarnessEnabledRequest>,
) -> ApiResult<Json<api::ClaudeCodeHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .set_claude_code_enabled(input.enabled)
            .await?,
    ))
}

pub(super) async fn claude_code_test(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::HarnessConnectivityResult>> {
    Ok(Json(service.client_harnesses().test_claude_code().await?))
}

pub(super) async fn claude_desktop_status(
    headers: HeaderMap,
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ClaudeDesktopHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .claude_desktop_status(wants_no_cache(&headers))
            .await?,
    ))
}

pub(super) async fn claude_desktop_update_config(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::ClaudeDesktopHarnessConfig>,
) -> ApiResult<Json<api::ClaudeDesktopHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .update_claude_desktop_config(input)
            .await?,
    ))
}

pub(super) async fn claude_desktop_set_enabled(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetHarnessEnabledRequest>,
) -> ApiResult<Json<api::ClaudeDesktopHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .set_claude_desktop_enabled(input.enabled)
            .await?,
    ))
}

pub(super) async fn claude_desktop_test(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::HarnessConnectivityResult>> {
    Ok(Json(
        service.client_harnesses().test_claude_desktop().await?,
    ))
}

pub(super) async fn claude_desktop_l10n_status(
    headers: HeaderMap,
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ClaudeDesktopLocalizationStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .claude_desktop_l10n_status(wants_no_cache(&headers))
            .await?,
    ))
}

pub(super) async fn claude_desktop_l10n_check_update(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ClaudeDesktopLocalizationUpdate>> {
    Ok(Json(
        service
            .client_harnesses()
            .check_claude_desktop_l10n_update()
            .await?,
    ))
}

pub(super) async fn claude_desktop_l10n_install(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::InstallClaudeDesktopLocalizationRequest>,
) -> ApiResult<Json<api::ClaudeDesktopLocalizationStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .start_claude_desktop_l10n_install(input)
            .await?,
    ))
}

pub(super) async fn claude_desktop_l10n_restore(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ClaudeDesktopLocalizationStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .start_claude_desktop_l10n_restore()
            .await?,
    ))
}

pub(super) async fn cursor_cli_status(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::CursorCliHarnessStatus>> {
    let proxy_url = service.cursor_harness().proxy_url();
    let ca_path = service.cursor_harness().ca_certificate_path();
    Ok(Json(
        service
            .client_harnesses()
            .cursor_cli_status(proxy_url, ca_path)
            .await?,
    ))
}

pub(super) async fn cursor_cli_set_enabled(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetHarnessEnabledRequest>,
) -> ApiResult<Json<api::CursorCliHarnessStatus>> {
    let proxy_url = service.cursor_harness().proxy_url();
    let ca_path = service.cursor_harness().ca_certificate_path();
    Ok(Json(
        service
            .client_harnesses()
            .set_cursor_cli_enabled(input.enabled, proxy_url, ca_path)
            .await?,
    ))
}

pub(super) async fn grok_cli_status(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::GrokCliHarnessStatus>> {
    Ok(Json(service.client_harnesses().grok_cli_status().await?))
}

pub(super) async fn grok_cli_set_enabled(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::SetHarnessEnabledRequest>,
) -> ApiResult<Json<api::GrokCliHarnessStatus>> {
    Ok(Json(
        service
            .client_harnesses()
            .set_grok_cli_enabled(input.enabled)
            .await?,
    ))
}

pub(super) async fn remove_linux_ca(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::LinuxCaTrustStatus>> {
    Ok(Json(mapping::linux_ca_status(
        service.cursor_harness().remove_linux_ca().await?,
    )))
}
