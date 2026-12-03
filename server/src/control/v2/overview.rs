//! Overview dashboard metrics and token series endpoint.
use axum::{extract::State, Json};
use control_api as api;

use crate::control::ControlService;

use super::{
    error::{ApiQuery, ApiResult},
    mapping,
};

pub(super) async fn get(
    State(service): State<ControlService>,
    ApiQuery(query): ApiQuery<api::OverviewQuery>,
) -> ApiResult<Json<api::Overview>> {
    let overview = service
        .overview(
            query.start_ms,
            query.end_ms,
            query.model_hashes.as_deref(),
            query.bucket_ms,
        )
        .await?;
    Ok(Json(mapping::overview(overview)))
}
