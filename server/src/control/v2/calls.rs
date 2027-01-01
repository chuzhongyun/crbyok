//! Provider call inspection with `(created_at_ms, call_id)` keyset paging.
use axum::{
    extract::{Path, State},
    Json,
};
use control_api::{
    CallPage, CallRequest, CallResponse, CallSummary, CursorTraceDetail as TraceDto, KeysetCursor,
    DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE,
};

use crate::{
    control::{service, ControlService},
    storage::{CallPageQuery, Store},
};

use super::{
    error::{ApiError, ApiQuery, ApiResult},
    mapping,
};

pub(super) async fn list(
    State(service): State<ControlService>,
    ApiQuery(query): ApiQuery<control_api::CallListQuery>,
) -> ApiResult<Json<CallPage>> {
    let limit = query
        .limit
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE) as usize;
    let cursor = match query.cursor.as_deref() {
        Some(value) => Some(
            KeysetCursor::decode(value)
                .ok_or_else(|| ApiError::invalid("cursor is not a v2 keyset cursor"))?,
        ),
        None => None,
    };
    let page = CallPageQuery {
        limit: limit + 1,
        cursor: cursor
            .as_ref()
            .map(|cursor| (cursor.created_at_ms, cursor.id.clone())),
        model_hash: query.model_hash,
        status: query.status,
        from_ms: query.from_ms,
        to_ms: query.to_ms,
    };
    let store = service.store();
    let mode = query.group_by.as_deref().unwrap_or("attempt");
    if !matches!(mode, "attempt" | "request" | "session") {
        return Err(ApiError::invalid("unknown call grouping"));
    }
    let grouped = mode != "attempt" || query.client.is_some();
    let (provider, official, next) = if grouped {
        let groups = store
            .call_groups(&page, mode, query.client.as_deref())
            .await?;
        (groups.calls, groups.traces, groups.next)
    } else {
        (
            store.llm_calls_page(&page).await?,
            store.official_cursor_traces_page(&page).await?,
            None,
        )
    };

    let mut items = provider
        .into_iter()
        .map(|call| {
            mapping::call_summary(
                service::call_route(&call.run_id, &call.provider_type),
                &call,
            )
        })
        .collect::<Vec<_>>();
    items.extend(
        official
            .into_iter()
            .map(|trace| mapping::call(&service::official_call(trace))),
    );
    items.sort_by(|left, right| {
        right
            .created_at_ms
            .cmp(&left.created_at_ms)
            .then_with(|| right.call_id.cmp(&left.call_id))
    });
    if grouped {
        return Ok(Json(CallPage {
            items,
            next_cursor: next.map(|(time, id)| KeysetCursor::new(time, id).encode()),
        }));
    }
    let has_more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = has_more.then(|| {
        let last = items.last().expect("a non-empty page has a last record");
        KeysetCursor::new(last.created_at_ms, last.call_id.clone()).encode()
    });
    Ok(Json(CallPage { items, next_cursor }))
}

pub(super) async fn detail(
    State(service): State<ControlService>,
    Path(call_id): Path<String>,
) -> ApiResult<Json<CallSummary>> {
    Ok(Json(call_summary(&service, &call_id).await?))
}

pub(super) async fn request(
    State(service): State<ControlService>,
    Path(call_id): Path<String>,
) -> ApiResult<Json<Option<CallRequest>>> {
    if let Some(_call) = service.store().llm_call(&call_id).await? {
        let request = service.store().llm_call_request(&call_id).await?;
        return Ok(Json(request.map(mapping::call_request)));
    }
    official_trace(service.store(), &call_id).await?;
    Ok(Json(None))
}

pub(super) async fn response(
    State(service): State<ControlService>,
    Path(call_id): Path<String>,
    ApiQuery(query): ApiQuery<control_api::CallResponseQuery>,
) -> ApiResult<Json<CallResponse>> {
    if service.store().llm_call(&call_id).await?.is_some() {
        let offset = i64::from(query.offset.unwrap_or(0));
        let limit = i64::from(query.limit.unwrap_or(100).clamp(1, 500));
        let (chunks, total_chunks) = service
            .store()
            .llm_call_chunks_page(&call_id, offset, limit)
            .await?;
        let has_more = offset.saturating_add(chunks.len() as i64) < total_chunks;
        return Ok(Json(mapping::call_response(chunks, total_chunks, has_more)));
    }
    official_trace(service.store(), &call_id).await?;
    Ok(Json(mapping::call_response(Vec::new(), 0, false)))
}

pub(super) async fn trace(
    State(service): State<ControlService>,
    Path(call_id): Path<String>,
) -> ApiResult<Json<Option<TraceDto>>> {
    Ok(Json(
        service.call_trace(&call_id).await?.map(mapping::trace),
    ))
}

async fn call_summary(service: &ControlService, call_id: &str) -> ApiResult<CallSummary> {
    if let Some(call) = service.store().llm_call(call_id).await? {
        let mut summary = mapping::call_summary(
            service::call_route(&call.run_id, &call.provider_type),
            &call,
        );
        if call_id.starts_with("acp:") {
            let store = service.store();
            let (request, response) = store.llm_call_payloads_present(call_id).await?;
            let cursor_trace = store
                .cursor_trace_for_run(&call.run_id, &call.conversation_id)
                .await?
                .is_some();
            summary.agent_details = Some(control_api::AgentCallDetails {
                request,
                response,
                cursor_trace,
            });
        }
        return Ok(summary);
    }
    let trace = official_trace(service.store(), call_id).await?;
    Ok(mapping::call(&service::official_call(trace)))
}

async fn official_trace(
    store: &Store,
    call_id: &str,
) -> ApiResult<crate::model::CursorRunTraceSummary> {
    let request_id = call_id.strip_prefix("cursor:").unwrap_or(call_id);
    store
        .cursor_trace(request_id)
        .await?
        .filter(|trace| trace.route == "cursor_official")
        .ok_or_else(|| ApiError::not_found(format!("call {call_id}")))
}
