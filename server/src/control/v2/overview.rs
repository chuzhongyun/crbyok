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
    if query.calendar_only == Some(true) {
        return Ok(Json(mapping::overview(service.store().calendar().await?)));
    }
    let overview = service
        .overview(
            query.start_ms,
            query.end_ms,
            query.model_hashes.as_deref(),
            query.bucket_ms,
        )
        .await?;
    let mut result = mapping::overview(overview);
    if query.client_activity == Some(true) && query.model_hashes.is_none() {
        if let (Some(start), Some(end)) = (query.start_ms, query.end_ms) {
            if end > start && end.saturating_sub(start) <= 26 * 60 * 60 * 1000 {
                let (count, calls) = service.store().client_activity(start, end).await?;
                result.cursor_messages = count;
                result.latest_calls = Some(
                    calls
                        .into_iter()
                        .map(|call| {
                            let route = crate::control::service::call_route(
                                &call.run_id,
                                &call.provider_type,
                            );
                            mapping::call_summary(route, &call)
                        })
                        .collect(),
                );
            }
        }
    }
    Ok(Json(result))
}
