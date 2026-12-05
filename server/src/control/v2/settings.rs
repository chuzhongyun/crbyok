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
            api_key,
            clear_credential,
        })
        .await?;
    Ok(Json(api::ExternalApiSettings {
        enabled: saved.enabled,
        has_secret: saved.has_secret,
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
        })
        .await?;
    Ok(Json(api::DefaultHeadersSettings {
        enabled: saved.enabled,
        headers: saved.headers,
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

pub(super) async fn get_desktop(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::DesktopSettings>> {
    let desktop = service.desktop_settings().await?;
    Ok(Json(api::DesktopSettings {
        silent_start: desktop.silent_start,
        show_dock_icon: desktop.show_dock_icon,
    }))
}

pub(super) async fn update_desktop(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::DesktopSettingsInput>,
) -> ApiResult<Json<api::DesktopSettings>> {
    let saved = service.set_silent_start(body.silent_start).await?;
    Ok(Json(api::DesktopSettings {
        silent_start: saved.silent_start,
        show_dock_icon: saved.show_dock_icon,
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

pub(super) async fn get_pricing(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::TokenPricingSettings>> {
    Ok(Json(mapping::pricing(service.pricing_settings().await?)))
}

pub(super) async fn update_pricing(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::TokenPricingSettings>,
) -> ApiResult<Json<api::TokenPricingSettings>> {
    let saved = service
        .set_pricing_settings(crate::storage::TokenPricingSettings {
            input_per_million: body.input_per_million,
            output_per_million: body.output_per_million,
            cache_read_per_million: body.cache_read_per_million,
            cache_write_per_million: body.cache_write_per_million,
        })
        .await?;
    Ok(Json(mapping::pricing(saved)))
}

fn requested_commit_locale(headers: &HeaderMap) -> CommitPromptLocale {
    headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .map(CommitPromptLocale::from_interface_language)
        .unwrap_or(CommitPromptLocale::EnUs)
}
