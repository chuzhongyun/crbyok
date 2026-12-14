//! Remote/cached About page configuration endpoint.

use axum::{extract::State, http::HeaderMap, Json};
use control_api as api;

use crate::control::{about, ControlService};

use super::error::ApiResult;

pub(super) async fn get(
    State(service): State<ControlService>,
    headers: HeaderMap,
) -> ApiResult<Json<Option<api::AboutConfigResponse>>> {
    let language = about::about_language(&headers);
    Ok(Json(service.about_config(language).await))
}
