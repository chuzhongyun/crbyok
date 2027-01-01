//! Plugin discovery, runtime lifecycle, OAuth, resource CRUD, and model sync endpoints.
use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, StatusCode},
    response::Response,
    Json,
};
use control_api as api;

use crate::control::ControlService;

use super::error::{ApiError, ApiJson, ApiResult};

pub(super) async fn list(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PluginList>> {
    let domain = service.plugins().await;
    let items: Vec<api::PluginDescriptor> =
        serde_json::from_value(serde_json::to_value(domain).map_err(crate::Error::from)?)
            .map_err(|error| ApiError::invalid(format!("plugin descriptor mapping: {error}")))?;
    Ok(Json(api::PluginList { items }))
}

pub(super) async fn get(
    State(service): State<ControlService>,
    Path(plugin_id): Path<String>,
) -> ApiResult<Json<api::PluginDescriptor>> {
    let domain = service.plugin(&plugin_id).await?;
    Ok(Json(convert_json(domain)?))
}

pub(super) async fn remove(
    State(service): State<ControlService>,
    Path(plugin_id): Path<String>,
) -> ApiResult<StatusCode> {
    service.remove_plugin_configuration(&plugin_id).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn uninstall(
    State(service): State<ControlService>,
    Path(plugin_id): Path<String>,
) -> ApiResult<StatusCode> {
    service.uninstall_plugin(&plugin_id).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn registry_list(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::RemotePluginCatalog>> {
    let catalog = service.remote_plugin_catalog().await?;
    Ok(Json(convert_json(catalog)?))
}

pub(super) async fn registry_install(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::InstallRemotePluginRequest>,
) -> ApiResult<Json<api::InstallRemotePluginResult>> {
    let input: crate::plugin::InstallRemotePluginInput = convert_json(body)?;
    let result = service.install_remote_plugin(input).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(Json(convert_json(result)?))
}

pub(super) async fn registry_install_status(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PluginInstallStatusList>> {
    let items: Vec<api::PluginInstallProgress> =
        convert_json(service.plugin_install_progress().await)?;
    Ok(Json(api::PluginInstallStatusList { items }))
}

pub(super) async fn runtime_status(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PluginRuntimeStatus>> {
    Ok(Json(convert_json(service.plugin_runtime_status())?))
}

pub(super) async fn initialize_runtime(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PluginRuntimeStatus>> {
    Ok(Json(convert_json(service.initialize_plugin_runtime())?))
}

pub(super) async fn cancel_runtime_initialization(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PluginRuntimeStatus>> {
    Ok(Json(convert_json(
        service.cancel_plugin_runtime_initialization(),
    )?))
}

pub(super) async fn oauth_begin(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type, method_id)): Path<(String, String, String)>,
    body: axum::body::Bytes,
) -> ApiResult<Json<api::PluginOAuthBegin>> {
    let req: api::PluginOAuthBeginRequest = if body.is_empty() {
        Default::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|error| ApiError::invalid(format!("invalid oauth begin body: {error}")))?
    };
    let result = service
        .plugin_oauth_begin(&plugin_id, &resource_type, &method_id, req.values)
        .await?;
    Ok(Json(convert_json(result)?))
}

pub(super) async fn form_submit(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type, method_id)): Path<(String, String, String)>,
    ApiJson(body): ApiJson<api::PluginFormSubmitRequest>,
) -> ApiResult<Json<api::PluginImportResult>> {
    let result = service
        .plugin_form_submit(&plugin_id, &resource_type, &method_id, body.values)
        .await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(Json(convert_json(result)?))
}

pub(super) async fn oauth_poll(
    State(service): State<ControlService>,
    Path(session_id): Path<String>,
    body: axum::body::Bytes,
) -> ApiResult<Json<api::PluginOAuthPoll>> {
    let req: api::PluginOAuthPollRequest = if body.is_empty() {
        Default::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|error| ApiError::invalid(format!("invalid oauth poll body: {error}")))?
    };
    let result = service.plugin_oauth_poll(&session_id, req.code).await?;
    if matches!(result, crate::plugin::OAuthPollResponse::Completed { .. }) {
        service
            .client_harnesses()
            .sync_model_catalogs_if_enabled()
            .await;
    }
    Ok(Json(convert_json(result)?))
}

pub(super) async fn import_resources(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type)): Path<(String, String)>,
    ApiJson(body): ApiJson<api::PluginImportRequest>,
) -> ApiResult<Json<api::PluginImportResult>> {
    let files = serde_json::to_value(body.files).map_err(crate::Error::from)?;
    let result = service
        .plugin_import(&plugin_id, &resource_type, files)
        .await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(Json(convert_json(result)?))
}

pub(super) async fn export_resources(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type)): Path<(String, String)>,
) -> ApiResult<Response> {
    let value = service
        .plugin_export_resources(&plugin_id, &resource_type)
        .await?;
    let body = serde_json::to_vec_pretty(&value).map_err(crate::Error::from)?;
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{plugin_id}-{resource_type}.json\""),
        )
        .body(Body::from(body))
        .expect("static plugin export response"))
}

pub(super) async fn refresh_resource(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type, resource_id)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    service
        .plugin_refresh_resource(&plugin_id, &resource_type, &resource_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn resource_action(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type, resource_id, action_id)): Path<(
        String,
        String,
        String,
        String,
    )>,
    ApiJson(input): ApiJson<api::PluginResourceActionInput>,
) -> ApiResult<Json<api::PluginResourceActionResult>> {
    let value = service
        .plugin_resource_action(
            &plugin_id,
            &resource_type,
            &resource_id,
            &action_id,
            input.payload,
        )
        .await?;
    let result: api::PluginResourceActionResult = serde_json::from_value(value)
        .map_err(|error| ApiError::invalid(format!("invalid plugin action result: {error}")))?;
    Ok(Json(result))
}

pub(super) async fn delete_resource(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type, resource_id)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    service
        .plugin_delete_resource(&plugin_id, &resource_type, &resource_id)
        .await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn update_resource_settings(
    State(service): State<ControlService>,
    Path((plugin_id, resource_type, resource_id)): Path<(String, String, String)>,
    ApiJson(body): ApiJson<api::PluginResourceSettingsRequest>,
) -> ApiResult<StatusCode> {
    let concurrency = match body.concurrency_mode {
        None => None,
        Some(api::PluginConcurrencyMode::Inherit) => {
            Some(crate::plugin::ResourceConcurrencySetting::Inherit)
        }
        Some(api::PluginConcurrencyMode::Unlimited) => {
            Some(crate::plugin::ResourceConcurrencySetting::Unlimited)
        }
        Some(api::PluginConcurrencyMode::Custom) => {
            let limit = body.max_concurrency.ok_or_else(|| {
                ApiError::invalid("maxConcurrency is required when concurrencyMode is custom")
            })?;
            Some(crate::plugin::ResourceConcurrencySetting::Custom(limit))
        }
    };
    service
        .plugin_update_resource_settings(
            &plugin_id,
            &resource_type,
            &resource_id,
            body.preferred,
            concurrency,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn agent_models(
    State(service): State<ControlService>,
    Path(plugin_id): Path<String>,
) -> ApiResult<Json<api::PluginAgentModels>> {
    let models = service.plugin_registry().agent_models(&plugin_id).await?;
    Ok(Json(api::PluginAgentModels {
        items: models
            .into_iter()
            .map(|model| api::PluginAgentModel {
                id: model.id,
                name: model.name,
            })
            .collect(),
    }))
}

pub(super) async fn sync_models(
    State(service): State<ControlService>,
    Path((plugin_id, provider_id)): Path<(String, String)>,
) -> ApiResult<Json<api::PluginModelSyncResult>> {
    let models = service.plugin_sync_models(&plugin_id, &provider_id).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(Json(api::PluginModelSyncResult { models }))
}

pub(super) async fn set_model_enabled(
    State(service): State<ControlService>,
    Path((plugin_id, provider_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<api::PluginModelEnabledRequest>,
) -> ApiResult<StatusCode> {
    service
        .plugin_registry()
        .set_model_enabled(&plugin_id, &provider_id, &body)
        .await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn update_settings(
    State(service): State<ControlService>,
    Path(plugin_id): Path<String>,
    ApiJson(body): ApiJson<api::PluginSettingsRequest>,
) -> ApiResult<StatusCode> {
    service
        .plugin_update_settings(
            &plugin_id,
            crate::plugin::PluginSettingsPatch {
                enabled: body.enabled,
                enabled_clients: body.enabled_clients,
                cursor_acp: body.cursor_acp,
                hidden_cursor_models: body.hidden_cursor_models,
                custom_name: body.custom_name,
                login_browser: body.login_browser,
            },
        )
        .await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn list_browsers(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::PluginBrowserList>> {
    let items = service
        .plugin_browsers()
        .into_iter()
        .map(|browser| api::PluginBrowserOption {
            id: browser.id,
            name: browser.name,
            path: browser.path,
            chromium: browser.chromium,
        })
        .collect();
    Ok(Json(api::PluginBrowserList { items }))
}

pub(super) async fn open_url(
    State(service): State<ControlService>,
    Path(plugin_id): Path<String>,
    ApiJson(body): ApiJson<api::PluginOpenUrlRequest>,
) -> ApiResult<StatusCode> {
    service.plugin_open_login_url(&plugin_id, &body.url).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) fn convert_json<S: serde::Serialize, T: serde::de::DeserializeOwned>(
    value: S,
) -> ApiResult<T> {
    let raw = serde_json::to_value(value).map_err(crate::Error::from)?;
    serde_json::from_value(raw)
        .map_err(|error| ApiError::invalid(format!("plugin contract mismatch: {error}")))
}
