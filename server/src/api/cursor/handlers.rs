//! Implements Cursor HTTP endpoints outside the Agent Run stream.
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Extension, State},
    handler::Handler,
    http::{header, HeaderMap, HeaderValue, Request, Response, StatusCode},
    routing::{get, on},
    Router,
};
use tower_http::decompression::RequestDecompressionLayer;

use crate::{
    api::cursor::{
        bidi, body,
        proxy::{self, CursorProxy},
        run_sse,
    },
    cursor::{
        protocol::{
            connect,
            proto::{agent::v1 as agent, aiserver::v1 as ai},
            routes,
        },
        services::{
            account, analytics, commit_message, compatibility, entitlement::FreeEntitlementCache,
            knowledge, model_catalog, server_config, tab,
        },
        transport::{TransportParent, TransportRegistry},
    },
    Result,
};

pub fn router(
    registry: TransportRegistry,
    clients: crate::network::NetworkClients,
) -> Result<Router> {
    let proxy = CursorProxy::cursor(clients);
    let knowledge = knowledge::KnowledgeService::managed()?;
    Ok(router_with_proxy(registry, proxy, knowledge))
}

fn router_with_proxy(
    registry: TransportRegistry,
    proxy: CursorProxy,
    knowledge_service: knowledge::KnowledgeService,
) -> Router {
    let web_cache = registry.web_cache().router();
    let free_entitlements = FreeEntitlementCache::default();
    let router = Router::new().route("/__byok-api__/healthz", get(health));
    let router = register(router, routes::RUN_SSE, run_sse_handler);
    let router = register(router, routes::BIDI_APPEND, bidi_handler);
    let router = register(
        router,
        routes::AVAILABLE_DOCS,
        compatibility::available_docs,
    );
    let router = register(
        router,
        routes::GET_EFFECTIVE_USER_PLUGINS,
        compatibility::effective_user_plugins,
    );
    let router = register(
        router,
        routes::GET_USER_PRIVACY_MODE,
        compatibility::user_privacy_mode,
    );
    let router = register(
        router,
        routes::UPDATE_CONVERSATION_METADATA,
        compatibility::update_conversation_metadata,
    );
    let router = register(
        router,
        routes::AI_SERVICE_GET_SERVER_CONFIG,
        server_config::get,
    );
    let router = register(
        router,
        routes::SERVER_CONFIG_SERVICE_GET_SERVER_CONFIG,
        server_config::get,
    );
    let router = register(
        router,
        routes::AVAILABLE_MODELS,
        model_catalog::available_models,
    );
    let router = register(
        router,
        routes::AGENT_GET_USABLE_MODELS,
        model_catalog::usable_models,
    );
    let router = register(
        router,
        routes::AI_GET_USABLE_MODELS,
        model_catalog::usable_models,
    );
    let router = register(
        router,
        routes::WRITE_GIT_COMMIT_MESSAGE,
        commit_message::write_git_commit_message,
    );
    let router = register(router, routes::IS_CONNECTED, is_connected);
    let router = register(
        router,
        routes::AGENT_GET_DEFAULT_MODEL_FOR_CLI,
        model_catalog::default_model_for_cli,
    );
    let router = register(
        router,
        routes::AI_GET_DEFAULT_MODEL_FOR_CLI,
        model_catalog::default_model_for_cli,
    );
    let router = register(
        router,
        routes::GET_DEFAULT_MODEL,
        model_catalog::default_model,
    );
    let router = register(
        router,
        routes::GET_DEFAULT_MODEL_NUDGE_DATA,
        model_catalog::default_model_nudge,
    );
    let router = register(router, routes::GET_EMAIL, account::get_email);
    let router = register(router, routes::GET_USER_META, account::get_user_meta);
    let router = register(router, routes::GET_ME, account::get_me);
    let router = register(router, routes::GET_TEAMS, account::get_teams);
    let router = register(router, routes::GET_USER_PROFILE, account::get_user_profile);
    let router = register(
        router,
        routes::GET_CURRENT_PERIOD_USAGE,
        account::current_period_usage,
    );
    let router = register(
        router,
        routes::GET_USAGE_LIMIT_STATUS_AND_ACTIVE_GRANTS,
        account::usage_limit_status,
    );
    let router = register(router, routes::KNOWLEDGE_BASE_ADD, knowledge::add);
    let router = register(router, routes::KNOWLEDGE_BASE_LIST, knowledge::list);
    let router = register(router, routes::KNOWLEDGE_BASE_UPDATE, knowledge::update);
    let router = register(router, routes::KNOWLEDGE_BASE_REMOVE, knowledge::remove);
    let router = register(
        router,
        routes::BOOTSTRAP_STATSIG,
        analytics::bootstrap_statsig,
    );
    let router = register(router, routes::FULL_STRIPE_PROFILE, account::stripe_profile);
    let router = register(router, routes::STRIPE_PROFILE, account::stripe_profile);

    router
        .merge(tab::router())
        // The handlers below bound their own bodies; this keeps any extractor
        // added later from reverting to an unbounded default.
        .route_layer(DefaultBodyLimit::max(body::UNARY_LIMIT))
        .route_layer(RequestDecompressionLayer::new())
        .fallback(proxy::forward)
        .method_not_allowed_fallback(proxy::forward)
        .layer(Extension(proxy))
        .layer(Extension(knowledge_service))
        .layer(Extension(free_entitlements))
        .with_state(registry)
        .merge(web_cache)
}

fn register<H, T>(
    router: Router<TransportRegistry>,
    route: routes::RouteSpec,
    handler: H,
) -> Router<TransportRegistry>
where
    H: Handler<T, TransportRegistry>,
    T: 'static,
{
    router.route(route.path, on(route.method.method_filter(), handler))
}

async fn health() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// `NetworkService/IsConnected` probe. Cursor's always-local extension checks
/// connectivity roughly 10s after any slow request starts; a 404/error here is
/// treated as "network disconnected" and aborts in-flight work (e.g. commit
/// message generation) even while the model is still streaming. Always answer
/// connected with an empty `IsConnectedResponse` so local BYOK generation is
/// never cancelled by this probe.
async fn is_connected() -> Result<Response<Body>> {
    let payload = connect::encode_message(&ai::IsConnectedResponse {})?;
    let mut response = Response::new(Body::from(payload));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    Ok(response)
}

async fn run_sse_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffered(request, body::RUN_SSE_LIMIT).await?;
    let request: agent::BidiRequestId = connect::decode_unary(&body)?;
    let route = registry.wait_route(&request.request_id).await;
    let trace = registry.trace(&request.request_id);
    trace.resume();
    trace.request(
        "run_sse_request",
        body.clone(),
        serde_json::json!({"request_id": request.request_id}),
    );
    match route {
        crate::cursor::transport::TransportRoute::Local => {
            run_sse::stream(&registry, &request.request_id).await
        }
        crate::cursor::transport::TransportRoute::Upstream(generation) => {
            let response = proxy::forward(
                Extension(proxy),
                Request::from_parts(parts, Body::from(body)),
            )
            .await?;
            Ok(run_sse::upstream(
                registry,
                request.request_id,
                generation,
                response,
                Some(trace),
            )
            .await)
        }
        crate::cursor::transport::TransportRoute::Failed(message) => {
            tracing::warn!(request_id = request.request_id, "RunSSE route wait failed");
            trace.finish(Some(&message));
            Err(crate::Error::Protocol(message))
        }
    }
}

async fn bidi_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let (parts, body) = buffered(request, body::BIDI_APPEND_LIMIT).await?;
    let request: ai::BidiAppendRequest = connect::decode_unary(&body)?;
    let decoded = bidi::decode(&request)?;
    let first_model = decoded.model_id().map(str::to_owned);
    let conversation_id = decoded.conversation_id().map(str::to_owned);
    let trace_metadata = decoded.trace_metadata();
    let trace = registry.trace(&decoded.request_id);
    let local = if let Some(model_id) = decoded.model_id() {
        // 插件模型 ID 只在本地有意义,永远不转发到 Cursor 官方上游。
        let is_configured_model = if model_id.starts_with(crate::plugin::ADAPTER_ID_PREFIX) {
            true
        } else {
            match registry.store().model(model_id).await {
                Ok(model) => model.is_some(),
                Err(error) => {
                    registry
                        .fail_route(&decoded.request_id, error.to_string())
                        .await;
                    return Err(error);
                }
            }
        };
        if is_configured_model {
            tracing::info!(
                request_id = decoded.request_id,
                model_id,
                "routing Cursor Run to BYOK provider"
            );
            true
        } else {
            tracing::info!(
                request_id = decoded.request_id,
                model_id,
                "routing Cursor Run to Cursor upstream"
            );
            false
        }
    } else if registry.local(&decoded.request_id).await.is_some() {
        true
    } else if registry.upstream(&decoded.request_id).await {
        false
    } else {
        trace.resume();
        trace.request(
            "bidi_request",
            body.clone(),
            trace_outcome(trace_metadata, false, "missing_transport", None),
        );
        let error = crate::Error::Protocol("first BidiAppend message must select a model".into());
        registry
            .fail_route(&decoded.request_id, error.to_string())
            .await;
        return Err(error);
    };
    if first_model.is_some() {
        trace.begin(
            conversation_id.as_deref(),
            if local {
                "local_byok"
            } else {
                "cursor_official"
            },
            first_model.as_deref(),
        );
    } else {
        trace.resume();
    }
    if !local {
        if first_model.is_some() {
            registry.mark_upstream(&decoded.request_id).await;
        }
        trace.request(
            "bidi_request",
            body.clone(),
            trace_outcome(trace_metadata, true, "upstream", None),
        );
        return proxy::forward(
            Extension(proxy),
            Request::from_parts(parts, Body::from(body)),
        )
        .await;
    }
    let request_id = decoded.request_id.clone();
    let parent = match parent_headers(&parts.headers) {
        Ok(parent) => parent,
        Err(error) => {
            trace.request(
                "bidi_request",
                body,
                trace_outcome(
                    trace_metadata,
                    false,
                    "invalid_parent",
                    Some(error.to_string()),
                ),
            );
            registry.fail_route(&request_id, error.to_string()).await;
            return Err(error);
        }
    };
    match bidi::append(&registry, decoded, parent).await {
        Ok(_) => trace.request(
            "bidi_request",
            body,
            trace_outcome(trace_metadata, true, "local", None),
        ),
        Err(error) => {
            trace.request(
                "bidi_request",
                body,
                trace_outcome(
                    trace_metadata,
                    false,
                    "command_rejected",
                    Some(error.to_string()),
                ),
            );
            registry.fail_route(&request_id, error.to_string()).await;
            return Err(error);
        }
    }
    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/proto"),
    );
    Ok(response)
}

fn trace_outcome(
    mut metadata: serde_json::Value,
    accepted: bool,
    route_outcome: &str,
    error: Option<String>,
) -> serde_json::Value {
    if let Some(metadata) = metadata.as_object_mut() {
        metadata.insert("accepted".into(), accepted.into());
        metadata.insert("route_outcome".into(), route_outcome.into());
        if let Some(error) = error {
            metadata.insert("error".into(), error.into());
        }
    }
    metadata
}

async fn buffered(
    request: Request<Body>,
    limit: usize,
) -> Result<(axum::http::request::Parts, Bytes)> {
    let (parts, body) = request.into_parts();
    let body = body::read(body, limit).await?;
    Ok((parts, body))
}

fn parent_headers(headers: &HeaderMap) -> Result<Option<TransportParent>> {
    let request_id = header_text(headers, "x-parent-request-id")?;
    let tool_call_id = header_text(headers, "x-parent-agent-tool-call-id")?;
    match (request_id, tool_call_id) {
        (None, None) => Ok(None),
        (Some(request_id), Some(tool_call_id)) => Ok(Some(TransportParent {
            request_id: request_id.into(),
            tool_call_id: tool_call_id.into(),
        })),
        _ => {
            tracing::warn!("ignoring incomplete Cursor subagent parent headers");
            Ok(None)
        }
    }
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>> {
    headers
        .get(name)
        .map(|value| value.to_str())
        .transpose()
        .map_err(|error| crate::Error::Protocol(format!("invalid {name} header: {error}")))
        .map(|value| value.map(str::trim).filter(|value| !value.is_empty()))
}
