//! Provider-first configuration endpoints, guarded by list revisions.
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use control_api as api;
use sha2::{Digest, Sha256};

use crate::{control::ControlService, model::ProviderConfig};

use super::{
    error::{ApiError, ApiJson, ApiResult},
    mapping,
};

static PROVIDER_MUTATIONS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) async fn list(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::ProviderList>> {
    let providers = service.providers().await?;
    Ok(Json(provider_list(&providers)))
}

pub(super) async fn create(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ProviderInput>,
) -> ApiResult<Json<api::ProviderList>> {
    let _mutation = PROVIDER_MUTATIONS.lock().await;
    let input = mapping::provider_input(body);
    service.create_provider(&input).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let providers = service.providers().await?;
    Ok(Json(provider_list(&providers)))
}

pub(super) async fn import_magpie(
    State(service): State<ControlService>,
) -> ApiResult<Json<api::Provider>> {
    let _mutation = PROVIDER_MUTATIONS.lock().await;
    let imported = service.import_local_magpie().await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    Ok(Json(mapping::provider(&imported)))
}

pub(super) async fn update(
    State(service): State<ControlService>,
    Path(provider_id): Path<String>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<api::ProviderInput>,
) -> ApiResult<Response> {
    let _mutation = PROVIDER_MUTATIONS.lock().await;
    let providers = service.providers().await?;
    require_revision(&headers, &revision(&providers)?)?;
    let input = mapping::provider_input(body);
    let updated = service.update_provider(&provider_id, &input).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let next_revision = revision(&service.providers().await?)?;
    Ok((
        [(header::ETAG, etag(&next_revision)?)],
        Json(mapping::provider(&updated)),
    )
        .into_response())
}

pub(super) async fn remove(
    State(service): State<ControlService>,
    Path(provider_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let _mutation = PROVIDER_MUTATIONS.lock().await;
    let providers = service.providers().await?;
    require_revision(&headers, &revision(&providers)?)?;
    service.delete_provider(&provider_id).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let next_revision = revision(&service.providers().await?)?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::ETAG, etag(&next_revision)?)],
    )
        .into_response())
}

pub(super) async fn reachability(
    State(service): State<ControlService>,
    Path(id): Path<String>,
) -> ApiResult<Json<api::ProviderReachability>> {
    let saved = service
        .store()
        .provider(&id)
        .await?
        .ok_or_else(|| ApiError::invalid("unknown provider"))?;
    let url = url::Url::parse(&saved.base_url)
        .map_err(|_| ApiError::invalid("invalid provider address"))?;
    let client = crate::network::client_builder(service.store())
        .await?
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(crate::Error::from)?;
    Ok(Json(
        crate::control::connectivity::probe(&client, url).await,
    ))
}

pub(super) async fn discover(
    State(service): State<ControlService>,
    Path(provider_id): Path<String>,
) -> ApiResult<Json<api::Provider>> {
    let updated = service.discover_provider_models(&provider_id).await?;
    Ok(Json(mapping::provider(&updated)))
}

pub(super) async fn fetch_favicon(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::FetchFaviconRequest>,
) -> ApiResult<Json<api::FetchFaviconResponse>> {
    let icon = service.fetch_provider_favicon(&body.base_url).await?;
    Ok(Json(api::FetchFaviconResponse { icon }))
}

pub(super) async fn sync_models(
    State(service): State<ControlService>,
    Path(provider_id): Path<String>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<api::SyncProviderModelsRequest>,
) -> ApiResult<Response> {
    let _mutation = PROVIDER_MUTATIONS.lock().await;
    let providers = service.providers().await?;
    require_revision(&headers, &revision(&providers)?)?;
    let inputs = body
        .models
        .into_iter()
        .map(mapping::provider_model_input)
        .collect::<Vec<_>>();
    let updated = service.sync_provider_models(&provider_id, &inputs).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let next_revision = revision(&service.providers().await?)?;
    Ok((
        [(header::ETAG, etag(&next_revision)?)],
        Json(mapping::provider(&updated)),
    )
        .into_response())
}

pub(super) async fn update_model(
    State(service): State<ControlService>,
    Path((provider_id, model_id)): Path<(String, String)>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<api::ProviderModelUpdateInput>,
) -> ApiResult<Response> {
    let _mutation = PROVIDER_MUTATIONS.lock().await;
    let providers = service.providers().await?;
    require_revision(&headers, &revision(&providers)?)?;
    let input = mapping::provider_model_update_input(body);
    let updated = service
        .update_provider_model(&provider_id, &model_id, &input)
        .await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let next_revision = revision(&service.providers().await?)?;
    Ok((
        [(header::ETAG, etag(&next_revision)?)],
        Json(mapping::provider_model(&updated)),
    )
        .into_response())
}

fn provider_list(providers: &[ProviderConfig]) -> api::ProviderList {
    api::ProviderList {
        revision: revision(providers).unwrap_or_default(),
        items: providers.iter().map(mapping::provider).collect(),
    }
}

fn revision(providers: &[ProviderConfig]) -> Result<String, ApiError> {
    let bytes =
        serde_json::to_vec(providers).map_err(|error| ApiError::invalid(error.to_string()))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

fn require_revision(headers: &HeaderMap, current: &str) -> Result<(), ApiError> {
    let supplied = headers
        .get(control_api::IF_MATCH_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::invalid("this mutation requires an If-Match revision"))?;
    if supplied == current {
        Ok(())
    } else {
        Err(ApiError::revision_conflict(
            "the provider list changed since it was read",
        ))
    }
}

fn etag(revision: &str) -> Result<HeaderValue, ApiError> {
    HeaderValue::from_str(revision).map_err(|error| ApiError::invalid(error.to_string()))
}
