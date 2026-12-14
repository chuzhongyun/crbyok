//! Model configuration endpoints, guarded by list revisions.
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use control_api as api;
use sha2::{Digest, Sha256};

use crate::{control::ControlService, model::ModelConfig};

use super::{
    error::{ApiError, ApiJson, ApiResult},
    mapping,
};

/// Serializes every mutation of the model list.
///
/// The revision is a hash of the whole list, so reading it, comparing
/// `If-Match`, and writing must be one atomic step. Without this lock two
/// concurrent updates carrying the same revision both pass the check and the
/// later write silently discards the earlier one.
static MODEL_MUTATIONS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) async fn list(State(service): State<ControlService>) -> ApiResult<Json<api::ModelList>> {
    let models = service.models().await?;
    Ok(Json(model_list(&models)))
}

pub(super) async fn create(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::CreateModelsRequest>,
) -> ApiResult<Json<api::ModelList>> {
    if body.models.is_empty() {
        return Err(ApiError::invalid("at least one model is required"));
    }
    let _mutation = MODEL_MUTATIONS.lock().await;
    let inputs = body
        .models
        .into_iter()
        .map(mapping::model_input)
        .collect::<Vec<_>>();
    service.create_models(&inputs).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let models = service.models().await?;
    Ok(Json(model_list(&models)))
}

pub(super) async fn update(
    State(service): State<ControlService>,
    Path(model_id): Path<String>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<api::ModelInput>,
) -> ApiResult<Response> {
    let _mutation = MODEL_MUTATIONS.lock().await;
    let models = service.models().await?;
    require_revision(&headers, &revision(&models)?)?;
    let input = mapping::model_input(body);
    let updated = service.update_model(&model_id, &input).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let revision = revision(&service.models().await?)?;
    Ok((
        [(header::ETAG, etag(&revision)?)],
        Json(mapping::model(&updated)),
    )
        .into_response())
}

pub(super) async fn remove(
    State(service): State<ControlService>,
    Path(model_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let _mutation = MODEL_MUTATIONS.lock().await;
    let models = service.models().await?;
    require_revision(&headers, &revision(&models)?)?;
    service.delete_model(&model_id).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let revision = revision(&service.models().await?)?;
    Ok((StatusCode::NO_CONTENT, [(header::ETAG, etag(&revision)?)]).into_response())
}

pub(super) async fn reorder(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ReorderModelsRequest>,
) -> ApiResult<Json<api::ModelList>> {
    let _mutation = MODEL_MUTATIONS.lock().await;
    let models = service.models().await?;
    if body.revision != revision(&models)? {
        return Err(ApiError::revision_conflict(
            "the model list changed since this order was computed",
        ));
    }
    service.reorder_models(&body.model_ids).await?;
    service
        .client_harnesses()
        .sync_model_catalogs_if_enabled()
        .await;
    let models = service.models().await?;
    Ok(Json(model_list(&models)))
}

pub(super) async fn discover(
    State(service): State<ControlService>,
    ApiJson(body): ApiJson<api::ModelDiscoveryInput>,
) -> ApiResult<Json<api::DiscoveredModels>> {
    let discovered = service
        .discover_models(&mapping::discovery_input(body))
        .await?;
    Ok(Json(api::DiscoveredModels {
        models: discovered.models,
    }))
}

pub(super) async fn test(
    State(service): State<ControlService>,
    Path((model_id, test_id)): Path<(String, String)>,
) -> ApiResult<Json<api::ModelConnectivityResult>> {
    Ok(Json(mapping::connectivity(
        service.test_model(&model_id, &test_id).await?,
    )))
}

pub(super) async fn cancel_test(
    State(service): State<ControlService>,
    Path((_model_id, test_id)): Path<(String, String)>,
) -> StatusCode {
    service.cancel_model_test(&test_id);
    StatusCode::NO_CONTENT
}

fn model_list(models: &[ModelConfig]) -> api::ModelList {
    api::ModelList {
        revision: revision(models).unwrap_or_default(),
        items: models.iter().map(mapping::model).collect(),
    }
}

/// Content hash of every readable model record.
///
/// It changes when any field changes, including `has_secret`, but it contains
/// no credential: the vault value never reaches this list. `updated_at_ms` is
/// part of each record, so two writes in the same millisecond still differ by
/// the bytes returned to the caller.
pub(super) fn revision(models: &[ModelConfig]) -> Result<String, ApiError> {
    let bytes = serde_json::to_vec(models).map_err(|error| ApiError::invalid(error.to_string()))?;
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
            "the model list changed since it was read",
        ))
    }
}

fn etag(revision: &str) -> Result<HeaderValue, ApiError> {
    HeaderValue::from_str(revision).map_err(|error| ApiError::invalid(error.to_string()))
}
