//! Cursor harness, CA trust, self-test, and diagnostics archive endpoints.
use axum::{
    extract::State,
    http::{header, HeaderMap},
    response::Response,
    Json,
};
use control_api as api;

use crate::control::{diagnostics, selftest, ControlService};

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

pub(super) async fn restart_cursor(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::CursorHarnessStatus>> {
    Ok(Json(mapping::harness_status(
        service.cursor_harness().restart_cursor().await?,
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

pub(super) async fn remove_linux_ca(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::LinuxCaTrustStatus>> {
    Ok(Json(mapping::linux_ca_status(
        service.cursor_harness().remove_linux_ca().await?,
    )))
}

pub(super) async fn download_diagnostics(
    State(service): State<ControlService>,
) -> ApiResult<Response> {
    Ok(diagnostics::download(State(service)).await?)
}
