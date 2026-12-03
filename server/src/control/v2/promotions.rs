//! Promotion slots, cached images, and dismissal endpoints.
use axum::{
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, Response, StatusCode},
    Json,
};
use control_api as api;

use crate::control::{ads, ControlService};

use super::error::{ApiError, ApiJson, ApiResult};

pub(super) async fn list(
    State(service): State<ControlService>,
    headers: HeaderMap,
) -> ApiResult<Json<api::AdRuntime>> {
    let Json(runtime) = ads::get(State(service), headers).await?;
    let raw = serde_json::to_value(runtime).map_err(crate::Error::from)?;
    let dto: api::AdRuntime = serde_json::from_value(raw)
        .map_err(|error| ApiError::invalid(format!("promotion contract mismatch: {error}")))?;
    Ok(Json(dto))
}

pub(super) async fn image(
    Path(file_name): Path<String>,
) -> std::result::Result<Response<Body>, StatusCode> {
    ads::image(Path(file_name)).await
}

pub(super) async fn dismiss(
    State(service): State<ControlService>,
    Path(ad_id): Path<String>,
    ApiJson(body): ApiJson<api::AdDismissalInput>,
) -> ApiResult<StatusCode> {
    service
        .dismiss_ad(
            &ad_id,
            &ads::AdDismissalInput {
                reason: body.reason,
            },
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
