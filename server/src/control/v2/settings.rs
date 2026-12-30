//! Typed v2 settings endpoints.
//!
//! Secret-bearing settings (`external_api`, `proxy`) accept explicit
//! `CredentialMutation` (`keep | replace | clear`) and return only `has_secret`.
use axum::{
    extract::State,
    http::{header, HeaderMap},
    Json,
};
use control_api as api;

use crate::{
    control::{ControlService, ObservabilitySettings},
    storage::CommitPromptLocale,
};

use super::{
    error::{ApiJson, ApiResult},
    mapping,
};

pub(super) async fn get_model_display(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ModelDisplaySettings>> {
    Ok(Json(service.store().model_display().await?))
}

pub(super) async fn set_model_display(
    State(service): State<ControlService>,
    ApiJson(input): ApiJson<api::ModelDisplaySettings>,
) -> ApiResult<Json<api::ModelDisplaySettings>> {
    let saved = service.store().set_model_display(input).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(Json(saved))
}

pub(super) async fn get_sidebar_clients(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::SidebarClientsSettings>> {
    Ok(Json(service.store().sidebar_clients().await?))
}

pub(super) async fn update_sidebar_clients(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::UpdateSidebarClientsInput>,
) -> ApiResult<Json<api::SidebarClientsSettings>> {
    Ok(Json(service.store().set_sidebar_clients(body.items).await?))
}

pub(super) async fn get_observability(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ObservabilitySettings>> {
    let settings = service.observability().await?;
    Ok(Json(api::ObservabilitySettings {
        detailed: settings.detailed,
    }))
}

pub(super) async fn update_observability(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ObservabilitySettings>,
) -> ApiResult<Json<api::ObservabilitySettings>> {
    let saved = service
        .set_observability(ObservabilitySettings {
            detailed: body.detailed,
        })
        .await?;
    Ok(Json(api::ObservabilitySettings {
        detailed: saved.detailed,
    }))
}

pub(super) async fn get_run_mode(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RunModeSettings>> {
    Ok(Json(mapping::run_mode_settings(
        service.store().run_mode_settings().await?,
    )))
}

pub(super) async fn update_run_mode(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::RunModeInput>,
) -> ApiResult<Json<api::RunModeSettings>> {
    let saved = service
        .store()
        .set_run_mode(mapping::domain_run_mode(body.run_mode))
        .await?;
    Ok(Json(mapping::run_mode_settings(saved)))
}

pub(super) async fn get_ports(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PortSettings>> {
    let ports = service.ports().await?;
    Ok(Json(api::PortSettings {
        proxy_port: ports.proxy_port,
        service_port: ports.service_port,
    }))
}

pub(super) async fn update_ports(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::PortSettings>,
) -> ApiResult<Json<api::PortSettings>> {
    let saved = service
        .set_ports(crate::storage::PortSettings {
            proxy_port: body.proxy_port,
            service_port: body.service_port,
        })
        .await?;
    Ok(Json(api::PortSettings {
        proxy_port: saved.proxy_port,
        service_port: saved.service_port,
    }))
}

pub(super) async fn get_external_api(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ExternalApiSettings>> {
    let status = service.external_api_settings().await?;
    Ok(Json(api::ExternalApiSettings {
        enabled: status.enabled,
        has_secret: status.has_secret,
        max_body_size_mib: status.max_body_size_mib,
    }))
}

pub(super) async fn update_external_api(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ExternalApiSettingsInput>,
) -> ApiResult<Json<api::ExternalApiSettings>> {
    let (api_key, clear_credential) = match body.credential {
        api::CredentialMutation::Keep => (None, false),
        api::CredentialMutation::Replace { value } => (Some(value), false),
        api::CredentialMutation::Clear => (None, true),
    };
    let saved = service
        .set_external_api_settings(crate::storage::ExternalApiSettingsInput {
            enabled: body.enabled,
            max_body_size_mib: body.max_body_size_mib,
            api_key,
            clear_credential,
        })
        .await?;
    Ok(Json(api::ExternalApiSettings {
        enabled: saved.enabled,
        has_secret: saved.has_secret,
        max_body_size_mib: saved.max_body_size_mib,
    }))
}

pub(super) async fn get_proxy(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ProxySettings>> {
    Ok(Json(mapping::proxy_settings(
        service.proxy_settings().await?,
    )))
}

pub(super) async fn update_proxy(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ProxySettingsInput>,
) -> ApiResult<Json<api::ProxySettings>> {
    let (password, clear_password) = match body.credential {
        api::CredentialMutation::Keep => (None, false),
        api::CredentialMutation::Replace { value } => (Some(value), false),
        api::CredentialMutation::Clear => (None, true),
    };
    let saved = service
        .set_proxy_settings(crate::storage::ProxySettingsInput {
            mode: mapping::domain_proxy_mode(body.mode),
            address: body.address,
            auth_enabled: body.auth_enabled,
            username: body.username,
            password,
            clear_password,
        })
        .await?;
    Ok(Json(mapping::proxy_settings(saved)))
}

pub(super) async fn get_default_headers(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::DefaultHeadersSettings>> {
    let settings = service.default_headers_settings().await?;
    Ok(Json(api::DefaultHeadersSettings {
        enabled: settings.enabled,
        headers: settings.headers,
        provider_scope: mapping::default_headers_provider_scope(settings.provider_scope),
    }))
}

pub(super) async fn update_default_headers(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::DefaultHeadersSettings>,
) -> ApiResult<Json<api::DefaultHeadersSettings>> {
    let saved = service
        .set_default_headers_settings(crate::storage::DefaultHeadersSettings {
            enabled: body.enabled,
            headers: body.headers,
            provider_scope: mapping::domain_default_headers_provider_scope(body.provider_scope),
        })
        .await?;
    Ok(Json(api::DefaultHeadersSettings {
        enabled: saved.enabled,
        headers: saved.headers,
        provider_scope: mapping::default_headers_provider_scope(saved.provider_scope),
    }))
}

pub(super) async fn default_headers_presets() -> ApiResult<Json<api::DefaultHeadersPresetsResponse>>
{
    let presets = tokio::task::spawn_blocking(|| {
        let env = crate::provider::header_presets::HostHeaderEnvironment::detect();
        crate::provider::header_presets::build_presets(&env)
    })
    .await
    .map_err(|error| {
        crate::Error::Store(format!("default header preset detection failed: {error}"))
    })?;
    Ok(Json(api::DefaultHeadersPresetsResponse {
        presets: presets
            .into_iter()
            .map(|preset| api::DefaultHeaderPreset {
                id: preset.id.to_owned(),
                headers: preset.headers,
            })
            .collect(),
    }))
}

pub(super) async fn get_tab(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::TabSettings>> {
    Ok(Json(mapping::tab_settings(service.tab_settings().await?)))
}

pub(super) async fn update_tab(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::TabSettings>,
) -> ApiResult<Json<api::TabSettings>> {
    let saved = service
        .set_tab_settings(crate::storage::TabSettings {
            mode: mapping::domain_tab_mode(body.mode),
            address: body.address,
        })
        .await?;
    Ok(Json(mapping::tab_settings(saved)))
}

fn api_plugin_update_check_interval(
    value: crate::storage::PluginUpdateCheckInterval,
) -> api::PluginUpdateCheckInterval {
    match value {
        crate::storage::PluginUpdateCheckInterval::Manual => api::PluginUpdateCheckInterval::Manual,
        crate::storage::PluginUpdateCheckInterval::Every1Hour => {
            api::PluginUpdateCheckInterval::Every1Hour
        }
        crate::storage::PluginUpdateCheckInterval::Every6Hours => {
            api::PluginUpdateCheckInterval::Every6Hours
        }
        crate::storage::PluginUpdateCheckInterval::Every12Hours => {
            api::PluginUpdateCheckInterval::Every12Hours
        }
        crate::storage::PluginUpdateCheckInterval::Every24Hours => {
            api::PluginUpdateCheckInterval::Every24Hours
        }
        crate::storage::PluginUpdateCheckInterval::Every7Days => {
            api::PluginUpdateCheckInterval::Every7Days
        }
    }
}

fn storage_plugin_update_check_interval(
    value: api::PluginUpdateCheckInterval,
) -> crate::storage::PluginUpdateCheckInterval {
    match value {
        api::PluginUpdateCheckInterval::Manual => crate::storage::PluginUpdateCheckInterval::Manual,
        api::PluginUpdateCheckInterval::Every1Hour => {
            crate::storage::PluginUpdateCheckInterval::Every1Hour
        }
        api::PluginUpdateCheckInterval::Every6Hours => {
            crate::storage::PluginUpdateCheckInterval::Every6Hours
        }
        api::PluginUpdateCheckInterval::Every12Hours => {
            crate::storage::PluginUpdateCheckInterval::Every12Hours
        }
        api::PluginUpdateCheckInterval::Every24Hours => {
            crate::storage::PluginUpdateCheckInterval::Every24Hours
        }
        api::PluginUpdateCheckInterval::Every7Days => {
            crate::storage::PluginUpdateCheckInterval::Every7Days
        }
    }
}

pub(super) async fn get_plugin_registries(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PluginRegistrySettings>> {
    let settings = service.plugin_registry_settings().await?;
    Ok(Json(api::PluginRegistrySettings {
        custom_registry_urls: settings.custom_registry_urls,
        community_enabled: settings.community_enabled,
        community_registry_url: settings.community_registry_url,
        update_check_interval: api_plugin_update_check_interval(settings.update_check_interval),
    }))
}

pub(super) async fn update_plugin_registries(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::PluginRegistrySettings>,
) -> ApiResult<Json<api::PluginRegistrySettings>> {
    let saved = service
        .set_plugin_registry_settings(crate::storage::PluginRegistrySettings {
            custom_registry_urls: body.custom_registry_urls,
            community_enabled: body.community_enabled,
            community_registry_url: body.community_registry_url,
            update_check_interval: storage_plugin_update_check_interval(body.update_check_interval),
        })
        .await?;
    Ok(Json(api::PluginRegistrySettings {
        custom_registry_urls: saved.custom_registry_urls,
        community_enabled: saved.community_enabled,
        community_registry_url: saved.community_registry_url,
        update_check_interval: api_plugin_update_check_interval(saved.update_check_interval),
    }))
}

fn api_dock_icon_mode(mode: crate::storage::DockIconMode) -> api::DockIconMode {
    match mode {
        crate::storage::DockIconMode::Always => api::DockIconMode::Always,
        crate::storage::DockIconMode::HideWhenClosed => api::DockIconMode::HideWhenClosed,
        crate::storage::DockIconMode::Never => api::DockIconMode::Never,
    }
}

pub(super) async fn get_desktop(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::DesktopSettings>> {
    let desktop = service.desktop_settings().await?;
    Ok(Json(api::DesktopSettings {
        silent_start: desktop.silent_start,
        dock_icon_mode: api_dock_icon_mode(desktop.dock_icon_mode),
    }))
}

pub(super) async fn update_desktop(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::DesktopSettingsInput>,
) -> ApiResult<Json<api::DesktopSettings>> {
    let saved = service.set_silent_start(body.silent_start).await?;
    Ok(Json(api::DesktopSettings {
        silent_start: saved.silent_start,
        dock_icon_mode: api_dock_icon_mode(saved.dock_icon_mode),
    }))
}

fn api_interface_locale(locale: crate::storage::InterfaceLocale) -> api::InterfaceLocale {
    match locale {
        crate::storage::InterfaceLocale::ZhCn => api::InterfaceLocale::ZhCn,
        crate::storage::InterfaceLocale::EnUs => api::InterfaceLocale::EnUs,
        crate::storage::InterfaceLocale::PtBr => api::InterfaceLocale::PtBr,
    }
}

fn storage_interface_locale(locale: api::InterfaceLocale) -> crate::storage::InterfaceLocale {
    match locale {
        api::InterfaceLocale::ZhCn => crate::storage::InterfaceLocale::ZhCn,
        api::InterfaceLocale::EnUs => crate::storage::InterfaceLocale::EnUs,
        api::InterfaceLocale::PtBr => crate::storage::InterfaceLocale::PtBr,
    }
}

pub(super) async fn get_cursor_errors(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::CursorErrorSettings>> {
    let settings = service.cursor_error_settings().await?;
    Ok(Json(api::CursorErrorSettings {
        localize_enabled: settings.localize_enabled,
        interface_locale: api_interface_locale(settings.interface_locale),
    }))
}

pub(super) async fn update_cursor_errors(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::CursorErrorSettingsInput>,
) -> ApiResult<Json<api::CursorErrorSettings>> {
    let saved = service
        .update_cursor_error_settings(crate::storage::CursorErrorSettingsInput {
            localize_enabled: body.localize_enabled,
            interface_locale: body.interface_locale.map(storage_interface_locale),
        })
        .await?;
    Ok(Json(api::CursorErrorSettings {
        localize_enabled: saved.localize_enabled,
        interface_locale: api_interface_locale(saved.interface_locale),
    }))
}

pub(super) async fn get_commit(
    State(service): State<ControlService>,
    headers: HeaderMap,
) -> ApiResult<Json<api::CommitSettingsView>> {
    let settings = service.commit_settings().await?;
    let default_locale = requested_commit_locale(&headers);
    Ok(Json(api::CommitSettingsView {
        model_id: settings.model_id,
        prompt: settings.prompt,
        prompt_locale: mapping::commit_locale(settings.prompt_locale),
        default_prompt: default_locale.default_prompt().to_owned(),
    }))
}

pub(super) async fn update_commit(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::CommitSettings>,
) -> ApiResult<Json<api::CommitSettingsView>> {
    let saved = service
        .set_commit_settings(crate::storage::CommitSettings {
            model_id: body.model_id,
            prompt: body.prompt,
            prompt_locale: mapping::domain_commit_locale(body.prompt_locale),
        })
        .await?;
    let default_prompt = saved.prompt_locale.default_prompt().to_owned();
    Ok(Json(api::CommitSettingsView {
        model_id: saved.model_id,
        prompt: saved.prompt,
        prompt_locale: mapping::commit_locale(saved.prompt_locale),
        default_prompt,
    }))
}

fn review_view(settings: crate::storage::ReviewSettings) -> api::ReviewSettingsView {
    api::ReviewSettingsView {
        agent_review_mode: match settings.agent_review_mode {
            crate::storage::AgentReviewMode::Official => api::AgentReviewMode::Official,
            crate::storage::AgentReviewMode::Byok => api::AgentReviewMode::Byok,
        },
        agent_review_model_id: settings.agent_review_model_id,
        agent_review_budget: match settings.agent_review_budget {
            crate::storage::AgentReviewBudget::Compact => api::AgentReviewBudget::Compact,
            crate::storage::AgentReviewBudget::Standard => api::AgentReviewBudget::Standard,
            crate::storage::AgentReviewBudget::Deep => api::AgentReviewBudget::Deep,
        },
        agent_review_prompt: settings.agent_review_prompt,
        default_agent_review_prompt: crate::storage::DEFAULT_AGENT_REVIEW_PROMPT.to_owned(),
        auto_review_mode: match settings.auto_review_mode {
            crate::storage::AutoReviewMode::Official => api::AutoReviewMode::Official,
            crate::storage::AutoReviewMode::Byok => api::AutoReviewMode::Byok,
            crate::storage::AutoReviewMode::Manual => api::AutoReviewMode::Manual,
        },
        auto_review_model_id: settings.auto_review_model_id,
        auto_review_timeout_secs: settings.auto_review_timeout_secs,
        auto_review_retry_once: settings.auto_review_retry_once,
        auto_review_fallback_enabled: settings.auto_review_fallback_enabled,
        auto_review_fallback_model_id: settings.auto_review_fallback_model_id,
    }
}

pub(super) async fn get_review(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ReviewSettingsView>> {
    Ok(Json(review_view(service.review_settings().await?)))
}

pub(super) async fn update_review(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ReviewSettings>,
) -> ApiResult<Json<api::ReviewSettingsView>> {
    let saved = service
        .set_review_settings(crate::storage::ReviewSettings {
            agent_review_mode: match body.agent_review_mode {
                api::AgentReviewMode::Official => crate::storage::AgentReviewMode::Official,
                api::AgentReviewMode::Byok => crate::storage::AgentReviewMode::Byok,
            },
            agent_review_model_id: body.agent_review_model_id,
            agent_review_budget: match body.agent_review_budget {
                api::AgentReviewBudget::Compact => crate::storage::AgentReviewBudget::Compact,
                api::AgentReviewBudget::Standard => crate::storage::AgentReviewBudget::Standard,
                api::AgentReviewBudget::Deep => crate::storage::AgentReviewBudget::Deep,
            },
            agent_review_prompt: body.agent_review_prompt,
            auto_review_mode: match body.auto_review_mode {
                api::AutoReviewMode::Official => crate::storage::AutoReviewMode::Official,
                api::AutoReviewMode::Byok => crate::storage::AutoReviewMode::Byok,
                api::AutoReviewMode::Manual => crate::storage::AutoReviewMode::Manual,
            },
            auto_review_model_id: body.auto_review_model_id,
            auto_review_timeout_secs: body.auto_review_timeout_secs,
            auto_review_retry_once: body.auto_review_retry_once,
            auto_review_fallback_enabled: body.auto_review_fallback_enabled,
            auto_review_fallback_model_id: body.auto_review_fallback_model_id,
        })
        .await?;
    Ok(Json(review_view(saved)))
}

fn api_redaction_action(action: crate::redaction::RedactionAction) -> api::RedactionAction {
    match action {
        crate::redaction::RedactionAction::Mask => api::RedactionAction::Mask,
        crate::redaction::RedactionAction::Warn => api::RedactionAction::Warn,
        crate::redaction::RedactionAction::Block => api::RedactionAction::Block,
    }
}

fn domain_redaction_action(action: api::RedactionAction) -> crate::redaction::RedactionAction {
    match action {
        api::RedactionAction::Mask => crate::redaction::RedactionAction::Mask,
        api::RedactionAction::Warn => crate::redaction::RedactionAction::Warn,
        api::RedactionAction::Block => crate::redaction::RedactionAction::Block,
    }
}

fn api_redaction_settings(s: crate::redaction::RedactionSettings) -> api::RedactionSettings {
    api::RedactionSettings {
        enabled: s.enabled,
        record_audit_log: s.record_audit_log,
        mask_secrets: s.mask_secrets,
        mask_personal: s.mask_personal,
        shape_secrets: s.shape_secrets,
        custom_words: s.custom_words,
        custom_words_ignore_case: s.custom_words_ignore_case,
        custom_words_whole_word: s.custom_words_whole_word,
        custom_rules: s
            .custom_rules
            .into_iter()
            .map(|r| api::CustomRedactionRule {
                label: r.label,
                prefix: r.prefix,
                regex: r.regex,
            })
            .collect(),
        allowlist: s.allowlist,
        actions: s
            .actions
            .into_iter()
            .map(|(k, v)| (k, api_redaction_action(v)))
            .collect(),
        unmasked_providers: s.unmasked_providers,
        sensitive_route_model_id: s.sensitive_route_model_id,
        local_model_enabled: s.local_model_enabled,
        local_model_min_score: s.local_model_min_score,
    }
}

fn domain_redaction_settings(s: api::RedactionSettings) -> crate::redaction::RedactionSettings {
    crate::redaction::RedactionSettings {
        enabled: s.enabled,
        record_audit_log: s.record_audit_log,
        mask_secrets: s.mask_secrets,
        mask_personal: s.mask_personal,
        shape_secrets: s.shape_secrets,
        custom_words: s.custom_words,
        custom_words_ignore_case: s.custom_words_ignore_case,
        custom_words_whole_word: s.custom_words_whole_word,
        custom_rules: s
            .custom_rules
            .into_iter()
            .map(|r| crate::redaction::CustomRedactionRule {
                label: r.label,
                prefix: r.prefix,
                regex: r.regex,
            })
            .collect(),
        allowlist: s.allowlist,
        actions: s
            .actions
            .into_iter()
            .map(|(k, v)| (k, domain_redaction_action(v)))
            .collect(),
        unmasked_providers: s.unmasked_providers,
        sensitive_route_model_id: s.sensitive_route_model_id,
        local_model_enabled: s.local_model_enabled,
        local_model_min_score: s.local_model_min_score,
    }
}

fn api_local_model_status(
    status: crate::redaction::LocalModelStatus,
) -> api::RedactionLocalModelStatus {
    api::RedactionLocalModelStatus {
        model_id: status.model_id,
        state: match status.state {
            crate::redaction::LocalModelState::NotDownloaded => {
                api::RedactionLocalModelState::NotDownloaded
            }
            crate::redaction::LocalModelState::Downloading => {
                api::RedactionLocalModelState::Downloading
            }
            crate::redaction::LocalModelState::Ready => api::RedactionLocalModelState::Ready,
            crate::redaction::LocalModelState::Error => api::RedactionLocalModelState::Error,
        },
        downloaded_bytes: status.downloaded_bytes,
        total_bytes: status.total_bytes,
        loaded: status.loaded,
        error: status.error,
    }
}

pub(super) async fn get_redaction(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RedactionSettings>> {
    Ok(Json(api_redaction_settings(
        service.redaction_settings().await?,
    )))
}

pub(super) async fn update_redaction(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::RedactionSettings>,
) -> ApiResult<Json<api::RedactionSettings>> {
    let saved = service
        .set_redaction_settings(domain_redaction_settings(body))
        .await?;
    Ok(Json(api_redaction_settings(saved)))
}

pub(super) async fn preview_redaction(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::RedactionPreviewInput>,
) -> ApiResult<Json<api::RedactionPreview>> {
    let result = service
        .preview_redaction(domain_redaction_settings(body.settings), &body.text)
        .await?;
    Ok(Json(api::RedactionPreview {
        masked_text: result.masked_text,
        blocked: result.blocked,
        model_degraded: result.model_degraded,
        hits: result
            .hits
            .into_iter()
            .map(|h| api::RedactionPreviewHit {
                kind: h.kind,
                finder: h.finder,
                placeholder: h.placeholder,
                action: api_redaction_action(h.action),
                start: h.start,
                end: h.end,
            })
            .collect(),
    }))
}

pub(super) async fn get_redaction_local_model(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RedactionLocalModelStatus>> {
    Ok(Json(api_local_model_status(
        service.redaction_local_model_status(),
    )))
}

pub(super) async fn download_redaction_local_model(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RedactionLocalModelStatus>> {
    Ok(Json(api_local_model_status(
        service.download_redaction_local_model(),
    )))
}

pub(super) async fn delete_redaction_local_model(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RedactionLocalModelStatus>> {
    Ok(Json(api_local_model_status(
        service.delete_redaction_local_model()?,
    )))
}

fn requested_commit_locale(headers: &HeaderMap) -> CommitPromptLocale {
    headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .map(CommitPromptLocale::from_interface_language)
        .unwrap_or(CommitPromptLocale::EnUs)
}

pub(super) async fn get_image(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ImageGenerationView>> {
    let store = service.store();
    Ok(Json(api::ImageGenerationView {
        settings: store.image_settings().await?,
        plugin_models: super::plugins::convert_json(
            service.plugin_registry().image_models().await,
        )?,
        models: store
            .image_models()
            .await?
            .iter()
            .map(mapping::model)
            .collect(),
    }))
}

pub(super) async fn update_image(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ImageGenerationSettings>,
) -> ApiResult<Json<api::ImageGenerationView>> {
    let plugins = service.plugin_registry().image_models().await;
    service.store().save_image_settings(&body, &plugins).await?;
    get_image(State(service)).await
}

pub(super) async fn test_image(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ImageGenerationTest>,
) -> ApiResult<Json<api::ImageGenerationPreview>> {
    if !body.confirm_paid {
        return Err(crate::Error::Config("Paid test requires confirmation".into()).into());
    }
    Ok(Json(
        crate::image_generation::test(service.store(), service.plugin_registry(), &body.model_hash)
            .await?,
    ))
}
