//! Group management and explicit, isolated connectivity checks.
use super::error::{ApiError, ApiJson, ApiResult};
use crate::{
    control::ControlService,
    model::{
        ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedContent, ProjectedMessage,
        PromptSpec, Role,
    },
    provider::routing::Catalog,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use control_api::{
    RouteEntry, RouteHealth, RoutePreview, RoutePreviewInput, RouteTrace, RoutingGroup,
    RoutingGroups,
};
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

pub(super) async fn list(State(s): State<ControlService>) -> ApiResult<Json<RoutingGroups>> {
    Ok(Json(RoutingGroups {
        items: s.store().routing_groups().await?,
        reserved_slugs: s.store().reserved_group_slugs().await?,
    }))
}
pub(super) async fn get(
    State(s): State<ControlService>,
    Path(id): Path<String>,
) -> ApiResult<Json<RoutingGroup>> {
    Ok(Json(s.store().routing_group(&id).await?))
}
async fn revision(s: &ControlService, id: &str, h: &HeaderMap) -> ApiResult<String> {
    let current = s.store().routing_group(id).await?.revision;
    if Some(current.as_str())
        != h.get(control_api::IF_MATCH_HEADER)
            .and_then(|v| v.to_str().ok())
    {
        return Err(ApiError::revision_conflict(
            "Routing group changed. Reload before saving.",
        ));
    }
    Ok(current)
}
async fn save(
    s: ControlService,
    g: RoutingGroup,
    rev: Option<&str>,
) -> ApiResult<Json<RoutingGroup>> {
    let catalog = Catalog::load(
        s.store(),
        Some(s.plugin_registry()),
        std::slice::from_ref(&g),
    )
    .await?;
    let previous = if rev.is_some() {
        Some(s.store().routing_group(&g.id).await?)
    } else {
        None
    };
    for m in &g.members {
        if crate::plugin::parse_model_id(&m.model_id).is_some()
            && g.enabled
            && m.enabled
            && !previous.as_ref().is_some_and(|p| {
                p.enabled
                    && g.entries.iter().all(|e| p.entries.contains(e))
                    && p.members.contains(m)
                    && !catalog.models.contains_key(&m.model_id)
            })
            && !catalog.models.get(&m.model_id).is_some_and(|a| {
                a.destination == m.destination
                    && g.entries.iter().any(|e| a.visible(e))
                    && a.pool.as_ref().map_or(m.options.accounts.is_empty(), |p| {
                        p.total > 0 && m.options.accounts.iter().all(|id| p.contains(id))
                    })
            })
        {
            return Err(ApiError::invalid(
                "Confirm an available plugin model for this client",
            ));
        }
    }
    let saved = s.store().save_routing_group(g, rev).await?;
    s.client_harnesses().sync_model_catalogs_if_enabled().await;
    Ok(Json(saved))
}
pub(super) async fn create(
    State(s): State<ControlService>,
    ApiJson(g): ApiJson<RoutingGroup>,
) -> ApiResult<Json<RoutingGroup>> {
    save(s, g, None).await
}
pub(super) async fn update(
    State(s): State<ControlService>,
    Path(id): Path<String>,
    h: HeaderMap,
    ApiJson(mut g): ApiJson<RoutingGroup>,
) -> ApiResult<Json<RoutingGroup>> {
    let rev = revision(&s, &id, &h).await?;
    g.id = id;
    save(s, g, Some(&rev)).await
}
pub(super) async fn remove(
    State(s): State<ControlService>,
    Path(id): Path<String>,
    h: HeaderMap,
) -> ApiResult<StatusCode> {
    let rev = revision(&s, &id, &h).await?;
    s.store().delete_routing_group(&id, &rev).await?;
    s.client_harnesses().sync_model_catalogs_if_enabled().await;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn preview(
    State(s): State<ControlService>,
    ApiJson(input): ApiJson<RoutePreviewInput>,
) -> ApiResult<Json<RoutePreview>> {
    let mut catalog = Catalog::load(
        s.store(),
        Some(s.plugin_registry()),
        std::slice::from_ref(&input.group),
    )
    .await?;
    let mut rows = catalog.plan(&input, &s.clients.health, true, false);
    s.clients
        .positions
        .order(&input, &mut rows, &catalog, false);
    s.clients.health.apply_queue(&input.group, &mut rows);
    Ok(Json(RoutePreview { rows }))
}
pub(super) async fn health(
    State(s): State<ControlService>,
    Path(id): Path<String>,
) -> ApiResult<Json<RouteHealth>> {
    let group = s.store().routing_group(&id).await?;
    let input = RoutePreviewInput {
        test_member: None,
        entry: group.entries.first().cloned().unwrap_or(RouteEntry::Cursor),
        group,
        input_tokens: 0,
        output_tokens: 0,
        tools: false,
        images: false,
        effort: String::new(),
    };
    let mut catalog = Catalog::load(
        s.store(),
        Some(s.plugin_registry()),
        std::slice::from_ref(&input.group),
    )
    .await?;
    let mut rows = catalog.plan(&input, &s.clients.health, false, false);
    s.clients
        .positions
        .order(&input, &mut rows, &catalog, false);
    s.clients.health.apply_queue(&input.group, &mut rows);
    Ok(Json(RouteHealth {
        versions: s.store().routing_versions(&id).await?,
        rows,
        recent: s.store().recent_routes(&id).await?,
    }))
}
pub(super) async fn reset(
    State(s): State<ControlService>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    s.store().routing_group(&id).await?;
    let _guard = s.store().writes.lock().await;
    sqlx::query("DELETE FROM route_bindings WHERE group_id=? AND scope='preference'")
        .bind(id)
        .execute(s.store().pool())
        .await
        .map_err(crate::Error::from)?;
    Ok(StatusCode::NO_CONTENT)
}
pub(super) async fn test(
    State(s): State<ControlService>,
    Path(id): Path<String>,
    ApiJson(input): ApiJson<RoutePreviewInput>,
) -> ApiResult<Json<RouteTrace>> {
    let group = s.store().routing_group(&id).await?;
    if !group.enabled
        || !group.entries.contains(&input.entry)
        || group.revision != input.group.revision
    {
        return Err(ApiError::invalid(
            "Save and publish this group before testing",
        ));
    }
    let mut model = ModelSpec::new(&id);
    model.max_output_tokens = Some(64);
    let mut call_id = format!("group-test:{}", uuid::Uuid::new_v4());
    if let Some(mid) = &input.test_member {
        let index = group
            .members
            .iter()
            .position(|m| m.enabled && m.model_id == *mid)
            .ok_or_else(|| ApiError::invalid("Test member unavailable"))?;
        call_id = format!("{call_id}:{}:{index}", group.revision);
    }
    let invocation = ModelInvocation {
        call_id: call_id.clone(),
        run_id: call_id.clone(),
        conversation_id: call_id.clone(),
        provider_call_index: 0,
        request: std::sync::Arc::new(ModelRequest::new(
            PromptSpec {
                instructions: String::new(),
                tools: vec![],
            },
            model,
            vec![ProjectedMessage {
                message_id: "connectivity-test".into(),
                role: Role::User,
                content: ProjectedContent::Parts(vec![ContentPart::Text {
                    text: "Reply with OK.".into(),
                }]),
            }],
        )),
    };
    let (mut stream, _) = s
        .provider
        .client_stream(invocation, CancellationToken::new(), input.entry, true)
        .await?;
    tokio::time::timeout(std::time::Duration::from_secs(45), async {
        while let Some(Ok(_)) = stream.next().await {}
    })
    .await
    .map_err(|_| ApiError::invalid("Routing test timed out"))?;
    let t = s
        .store()
        .recent_routes(&id)
        .await?
        .into_iter()
        .find(|t| t.request_id == call_id)
        .ok_or_else(|| ApiError::invalid("Test did not start"))?;
    Ok(Json(t))
}
