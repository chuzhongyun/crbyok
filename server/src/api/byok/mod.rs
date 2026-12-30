//! External OpenAI/Anthropic compatible API and local Codex / Claude Code harness gateway.
mod direct;
mod models;
pub(crate) use models::list_for as listed_for;
mod output;
mod protocol;

use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, Request, StatusCode},
    middleware::{from_fn_with_state, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::{
    harness::{
        claude_desktop, claude_model_is_1m, codex::CODEX_TOKEN_HEADER, CLAUDE_CODE_HARNESS_ID,
        CLAUDE_DESKTOP_HARNESS_ID, CODEX_HARNESS_ID, GROK_CLI_HARNESS_ID,
    },
    model::ModelInvocation,
    plugin::PluginRegistry,
    provider::Provider,
    storage::Store,
    Error,
};

use self::protocol::Protocol;
pub use direct::NativeForwarder;
pub(crate) use models::{list as listed_models, ListedModel};

/// Maximum decompressed JSON request accepted by the local BYOK gateways.
///
/// The Axum default is 2 MiB, which is too small for real multi-file Cursor
/// contexts. Keep this explicit and bounded so the gateway can accept large
/// prompts without making every route unbounded.
pub(crate) const MAX_GATEWAY_BODY_BYTES: usize = 512 * 1024 * 1024;

async fn limit_gateway_body(
    State(state): State<ApiState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let limit = match state.store.external_api_settings().await {
        Ok(settings) => usize::from(settings.max_body_size_mib) * 1024 * 1024,
        Err(error) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    let (parts, body) = request.into_parts();
    let body = match to_bytes(body, limit).await {
        Ok(body) => body,
        Err(_) => {
            return api_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("request body exceeds the configured {limit}-byte limit"),
            )
        }
    };
    next.run(Request::from_parts(parts, Body::from(body))).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GatewayCaller {
    ExternalApi,
    Codex,
    ClaudeCode,
    ClaudeDesktop,
    GrokCli,
}

impl GatewayCaller {
    fn entry(self) -> control_api::RouteEntry {
        match self {
            Self::ExternalApi => control_api::RouteEntry::ExternalApi,
            Self::Codex => control_api::RouteEntry::Codex,
            Self::ClaudeCode => control_api::RouteEntry::ClaudeCode,
            Self::ClaudeDesktop => control_api::RouteEntry::ClaudeDesktop,
            Self::GrokCli => control_api::RouteEntry::GrokCli,
        }
    }

    fn call_id_prefix(self) -> &'static str {
        match self {
            Self::ExternalApi => "external-api",
            Self::Codex => "harness:codex",
            Self::ClaudeCode => "harness:claude-code",
            Self::ClaudeDesktop => "harness:claude-desktop",
            Self::GrokCli => "harness:grok-cli",
        }
    }
}

#[derive(Clone)]
struct ApiState {
    store: Store,
    plugins: PluginRegistry,
    provider: Arc<dyn Provider>,
    native: Option<NativeForwarder>,
}

pub fn router(
    store: Store,
    plugins: PluginRegistry,
    provider: Arc<dyn Provider>,
    native: Option<NativeForwarder>,
) -> Router {
    let state = ApiState {
        store,
        plugins,
        provider,
        native,
    };
    Router::new()
        // Generic external API (gated by Settings -> External API)
        .route("/byok/v1/models", get(list_external_models))
        .route("/byok/v1/chat/completions", post(external_chat))
        .route("/byok/v1/responses", post(external_responses))
        .route("/byok/v1/messages", post(external_messages))
        .route(
            "/byok/v1/messages/count_tokens",
            post(external_count_tokens),
        )
        // Dedicated Codex harness gateway (CLI / Desktop / IDE extension)
        .route("/harness/codex/v1/models", get(list_codex_models))
        .route("/harness/codex/v1/responses", post(codex_responses))
        .route("/harness/codex/v1/chat/completions", post(codex_chat))
        // Dedicated Claude Code harness gateway (CLI / IDE extension)
        .route("/harness/claude-code/v1/models", get(list_claude_models))
        .route("/harness/claude-code/v1/messages", post(claude_messages))
        .route(
            "/harness/claude-code/v1/messages/count_tokens",
            post(claude_count_tokens),
        )
        .route(
            "/harness/claude-desktop/v1/models",
            get(list_claude_desktop_models),
        )
        .route(
            "/harness/claude-desktop/v1/messages",
            post(claude_desktop_messages),
        )
        .route(
            "/harness/claude-desktop/v1/messages/count_tokens",
            post(claude_desktop_count_tokens),
        )
        // Dedicated Grok CLI (`grok`) harness gateway
        .route("/harness/grok/v1/models", get(list_grok_cli_models))
        .route("/harness/grok/v1/chat/completions", post(grok_cli_chat))
        .route("/harness/grok/v1/responses", post(grok_cli_responses))
        .route("/harness/grok/v1/messages", post(grok_cli_messages))
        .layer(DefaultBodyLimit::max(MAX_GATEWAY_BODY_BYTES))
        .layer(from_fn_with_state(state.clone(), limit_gateway_body))
        .with_state(state)
}

fn api_error(status: StatusCode, message: impl std::fmt::Display) -> Response {
    (
        status,
        Json(json!({
            "error": {
                "message": message.to_string(),
                "type": if status.is_client_error() { "invalid_request_error" } else { "server_error" }
            }
        })),
    )
        .into_response()
}

fn supplied_token(headers: &HeaderMap) -> &str {
    headers
        .get(CODEX_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            headers
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .map(|value| {
                    let trimmed = value.trim();
                    trimmed
                        .strip_prefix("Bearer ")
                        .or_else(|| trimmed.strip_prefix("bearer "))
                        .unwrap_or(trimmed)
                        .trim()
                })
                .filter(|value| !value.is_empty())
        })
        .or_else(|| {
            headers
                .get("x-api-key")
                .and_then(|value| value.to_str().ok())
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_default()
}

async fn authorized(
    state: &ApiState,
    caller: GatewayCaller,
    headers: &HeaderMap,
) -> std::result::Result<(), Box<Response>> {
    let supplied = supplied_token(headers);
    let is_self_test = headers
        .get("x-crbyok-harness-test")
        .and_then(|value| value.to_str().ok())
        == Some("1");
    match caller {
        GatewayCaller::ExternalApi => {
            let settings =
                state.store.external_api_settings().await.map_err(|error| {
                    Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error))
                })?;
            if !settings.enabled {
                return Err(Box::new(api_error(
                    StatusCode::FORBIDDEN,
                    "external API is disabled",
                )));
            }
            if supplied.is_empty()
                || !constant_time_eq(supplied.as_bytes(), settings.api_key.as_bytes())
            {
                return Err(Box::new(api_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid API key",
                )));
            }
        }
        GatewayCaller::Codex => {
            let settings = state
                .store
                .codex_harness_settings()
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?;
            if !settings.enabled && !is_self_test {
                return Err(Box::new(api_error(
                    StatusCode::FORBIDDEN,
                    "Codex harness takeover is disabled",
                )));
            }
            let expected = state
                .store
                .harness_token(CODEX_HARNESS_ID)
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?
                .unwrap_or_default();
            if supplied.is_empty()
                || expected.is_empty()
                || !constant_time_eq(supplied.as_bytes(), expected.as_bytes())
            {
                return Err(Box::new(api_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid Codex harness token",
                )));
            }
        }
        GatewayCaller::ClaudeCode => {
            let settings = state
                .store
                .claude_code_harness_settings()
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?;
            if !settings.enabled && !is_self_test {
                return Err(Box::new(api_error(
                    StatusCode::FORBIDDEN,
                    "Claude Code harness takeover is disabled",
                )));
            }
            let expected = state
                .store
                .harness_token(CLAUDE_CODE_HARNESS_ID)
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?
                .unwrap_or_default();
            if supplied.is_empty()
                || expected.is_empty()
                || !constant_time_eq(supplied.as_bytes(), expected.as_bytes())
            {
                return Err(Box::new(api_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid Claude Code harness token",
                )));
            }
        }
        GatewayCaller::ClaudeDesktop => {
            let settings = state
                .store
                .claude_desktop_harness_settings()
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?;
            if !settings.enabled && !is_self_test {
                return Err(Box::new(api_error(
                    StatusCode::FORBIDDEN,
                    "Claude Desktop harness takeover is disabled",
                )));
            }
            let expected = state
                .store
                .harness_token(CLAUDE_DESKTOP_HARNESS_ID)
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?
                .unwrap_or_default();
            if supplied.is_empty()
                || expected.is_empty()
                || !constant_time_eq(supplied.as_bytes(), expected.as_bytes())
            {
                return Err(Box::new(api_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid Claude Desktop harness token",
                )));
            }
        }
        GatewayCaller::GrokCli => {
            let settings = state
                .store
                .grok_cli_harness_settings()
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?;
            if !settings.enabled && !is_self_test {
                return Err(Box::new(api_error(
                    StatusCode::FORBIDDEN,
                    "Grok CLI harness takeover is disabled",
                )));
            }
            let expected = state
                .store
                .harness_token(GROK_CLI_HARNESS_ID)
                .await
                .map_err(|error| Box::new(api_error(StatusCode::INTERNAL_SERVER_ERROR, error)))?
                .unwrap_or_default();
            if supplied.is_empty()
                || expected.is_empty()
                || !constant_time_eq(supplied.as_bytes(), expected.as_bytes())
            {
                return Err(Box::new(api_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid Grok CLI harness token",
                )));
            }
        }
    }
    Ok(())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let difference = left
        .iter()
        .zip(right)
        .fold(0_u8, |difference, (left, right)| {
            difference | (left ^ right)
        });
    difference == 0
}

async fn list_external_models(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    list_models_for(state, GatewayCaller::ExternalApi, headers).await
}

async fn list_codex_models(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    list_models_for(state, GatewayCaller::Codex, headers).await
}

async fn list_claude_models(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    list_models_for(state, GatewayCaller::ClaudeCode, headers).await
}

async fn list_grok_cli_models(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    list_models_for(state, GatewayCaller::GrokCli, headers).await
}

const CLAUDE_DESKTOP_MAX_DESCRIPTION_CHARS: usize = 100;

fn claude_desktop_model_description(model: &models::ListedModel, supports_1m: bool) -> String {
    let mut parts = Vec::new();
    if !model.group_label.is_empty() {
        parts.push(model.group_label.as_str());
    }
    if !model.raw_model_id.is_empty() {
        parts.push(model.raw_model_id.as_str());
    }
    if supports_1m {
        parts.push("1M");
    }
    let joined = if parts.is_empty() {
        model.display_name.clone()
    } else {
        parts.join(" · ")
    };
    joined
        .chars()
        .take(CLAUDE_DESKTOP_MAX_DESCRIPTION_CHARS)
        .collect()
}

fn claude_desktop_models_payload(
    settings: &crate::storage::ClaudeDesktopHarnessSettings,
    models: &[models::ListedModel],
) -> Value {
    let default_id = settings
        .default_model_id
        .as_deref()
        .or(settings.sonnet_model_id.as_deref())
        .or(settings.opus_model_id.as_deref())
        .or(settings.haiku_model_id.as_deref())
        .or_else(|| {
            models
                .iter()
                .find(|model| model.visible_for(control_api::HarnessClient::ClaudeDesktop))
                .or_else(|| models.first())
                .map(|model| model.internal_id.as_str())
        });
    let slot = |id: Option<&str>| {
        id.or(default_id).and_then(|id| {
            models
                .iter()
                .find(|model| model.internal_id == id || model.public_id == id)
        })
    };
    let haiku_model = slot(settings.haiku_model_id.as_deref());
    let haiku_route_id = haiku_model
        .map(|model| claude_desktop::published_haiku_route_id(&model.raw_model_id))
        .unwrap_or(claude_desktop::CURRENT_HAIKU_ROUTE_ID);
    let data = [
        (
            claude_desktop::SONNET_ROUTE_ID,
            slot(settings.sonnet_model_id.as_deref()),
        ),
        (
            claude_desktop::OPUS_ROUTE_ID,
            slot(settings.opus_model_id.as_deref()),
        ),
        (haiku_route_id, haiku_model),
    ]
    .into_iter()
    .filter_map(|(id, model)| {
        model.map(|model| {
            let supports_1m = claude_model_is_1m(model);
            let mut item = json!({
                "type": "model",
                "id": id,
                "display_name": crate::harness::format_model_label(model),
                "created_at": claude_desktop::DEFAULT_CREATED_AT,
                "description": claude_desktop_model_description(model, supports_1m),
            });
            if supports_1m {
                item["supports1m"] = json!(true);
            }
            item
        })
    })
    .collect::<Vec<_>>();
    let first_id = data
        .first()
        .and_then(|item| item.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let last_id = data
        .last()
        .and_then(|item| item.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    json!({
        "data": data,
        "has_more": false,
        "first_id": first_id,
        "last_id": last_id,
    })
}

async fn list_claude_desktop_models(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if let Err(error) = authorized(&state, GatewayCaller::ClaudeDesktop, &headers).await {
        return *error;
    }
    let settings = match state.store.claude_desktop_harness_settings().await {
        Ok(settings) => settings,
        Err(error) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    let models = match models::list_for(
        &state.store,
        &state.plugins,
        control_api::RouteEntry::ClaudeDesktop,
    )
    .await
    {
        Ok(models) => models,
        Err(error) => return api_error(StatusCode::CONFLICT, error),
    };
    Json(claude_desktop_models_payload(&settings, &models)).into_response()
}

async fn list_models_for(state: ApiState, caller: GatewayCaller, headers: HeaderMap) -> Response {
    if let Err(error) = authorized(&state, caller, &headers).await {
        return *error;
    }
    match models::list_for(&state.store, &state.plugins, caller.entry()).await {
        Ok(models) => Json(models::response(&models)).into_response(),
        Err(error) => api_error(StatusCode::CONFLICT, error),
    }
}

async fn external_chat(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::ExternalApi,
        headers,
        body,
        Protocol::Chat,
    )
    .await
}

async fn external_responses(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::ExternalApi,
        headers,
        body,
        Protocol::Responses,
    )
    .await
}

async fn external_messages(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::ExternalApi,
        headers,
        body,
        Protocol::Messages,
    )
    .await
}

async fn external_count_tokens(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    count_tokens_for(state, GatewayCaller::ExternalApi, headers, body).await
}

async fn codex_responses(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::Codex,
        headers,
        body,
        Protocol::Responses,
    )
    .await
}

async fn codex_chat(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(state, GatewayCaller::Codex, headers, body, Protocol::Chat).await
}

async fn claude_messages(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::ClaudeCode,
        headers,
        body,
        Protocol::Messages,
    )
    .await
}

async fn claude_count_tokens(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    count_tokens_for(state, GatewayCaller::ClaudeCode, headers, body).await
}

async fn claude_desktop_messages(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::ClaudeDesktop,
        headers,
        body,
        Protocol::Messages,
    )
    .await
}

async fn claude_desktop_count_tokens(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    count_tokens_for(state, GatewayCaller::ClaudeDesktop, headers, body).await
}

async fn grok_cli_chat(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(state, GatewayCaller::GrokCli, headers, body, Protocol::Chat).await
}

async fn grok_cli_responses(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::GrokCli,
        headers,
        body,
        Protocol::Responses,
    )
    .await
}

async fn grok_cli_messages(
    State(state): State<ApiState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(
        state,
        GatewayCaller::GrokCli,
        headers,
        body,
        Protocol::Messages,
    )
    .await
}

fn strip_claude_context_suffix(model: &str) -> &str {
    let trimmed = model.trim();
    if trimmed.len() >= 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case("[1m]") {
        &trimmed[..trimmed.len() - 4]
    } else {
        trimmed
    }
}

async fn resolve_target_model<'a>(
    state: &ApiState,
    caller: GatewayCaller,
    requested: &str,
    models: &'a [models::ListedModel],
) -> Option<&'a models::ListedModel> {
    let normalized = strip_claude_context_suffix(requested);

    if normalized.starts_with("group/") || normalized.starts_with("route:") {
        return models
            .iter()
            .find(|m| m.public_id == normalized || m.internal_id == normalized);
    }
    // Claude Desktop always sends safe Claude role route IDs (e.g. `claude-sonnet-4-6`,
    // `claude-opus-4-6`, `claude-haiku-4-5`, `claude-fable-*`, or dated sub-agent variants).
    // Resolve its configured slots first so an unrelated model sharing that ID never
    // bypasses the user's Claude Desktop slot mapping.
    if caller == GatewayCaller::ClaudeDesktop {
        if let Ok(settings) = state.store.claude_desktop_harness_settings().await {
            return resolve_claude_desktop_slot(&settings, normalized, models);
        }
    }

    if let Some(exact) = models.iter().find(|model| {
        model.public_id == requested
            || model.internal_id == requested
            || model.public_id == normalized
            || model.internal_id == normalized
    }) {
        return Some(exact);
    }

    if caller == GatewayCaller::ClaudeCode {
        if let Ok(settings) = state.store.claude_code_harness_settings().await {
            let lower = normalized.to_ascii_lowercase();
            let slot_internal = if lower.contains("opus") || lower.contains("fable") {
                settings.opus_model_id.as_deref()
            } else if lower.contains("haiku") {
                settings.haiku_model_id.as_deref()
            } else if lower.contains("sonnet") {
                settings.sonnet_model_id.as_deref()
            } else {
                None
            }
            .or(settings.default_model_id.as_deref())
            .or(settings.sonnet_model_id.as_deref())
            .or(settings.opus_model_id.as_deref())
            .or(settings.haiku_model_id.as_deref());
            if let Some(slot_id) = slot_internal {
                if slot_id.starts_with("route:") && !models.iter().any(|m| m.internal_id == slot_id)
                {
                    return None;
                }
                if let Some(matched) = models
                    .iter()
                    .find(|model| model.internal_id == slot_id || model.public_id == slot_id)
                {
                    return Some(matched);
                }
            }
        }
    }

    // Fallback: unique match by raw provider model ID.
    let exact_raw: Vec<_> = models
        .iter()
        .filter(|model| model.raw_model_id == normalized)
        .collect();
    if exact_raw.len() == 1 {
        return Some(exact_raw[0]);
    }
    let ci_raw: Vec<_> = models
        .iter()
        .filter(|model| model.raw_model_id.eq_ignore_ascii_case(normalized))
        .collect();
    if ci_raw.len() == 1 {
        return Some(ci_raw[0]);
    }

    if caller == GatewayCaller::ClaudeCode {
        let lower = normalized.to_ascii_lowercase();
        let is_claude_builtin = lower.starts_with("claude-")
            || matches!(lower.as_str(), "opus" | "sonnet" | "haiku" | "default");
        if is_claude_builtin {
            if let Some(first) = models
                .iter()
                .find(|model| model.visible_for(control_api::HarnessClient::ClaudeCode))
                .or_else(|| models.first())
            {
                return Some(first);
            }
        }
    }

    if caller == GatewayCaller::Codex {
        if let Ok(settings) = state.store.codex_harness_settings().await {
            if let Some(default_id) = settings.default_model_id.as_deref() {
                if default_id.starts_with("route:")
                    && !models.iter().any(|m| m.internal_id == default_id)
                {
                    return None;
                }
                if let Some(matched) = models
                    .iter()
                    .find(|model| model.internal_id == default_id || model.public_id == default_id)
                {
                    if matched.raw_model_id.eq_ignore_ascii_case(normalized)
                        || normalized.eq_ignore_ascii_case("codex-auto-review")
                    {
                        return Some(matched);
                    }
                }
            }
        }
        if normalized.eq_ignore_ascii_case("codex-auto-review") {
            if let Some(first) = models
                .iter()
                .find(|model| model.visible_for(control_api::HarnessClient::Codex))
                .or_else(|| models.first())
            {
                return Some(first);
            }
        }
    }

    None
}

fn resolve_claude_desktop_slot<'a>(
    settings: &crate::storage::ClaudeDesktopHarnessSettings,
    normalized: &str,
    models: &'a [models::ListedModel],
) -> Option<&'a models::ListedModel> {
    let role_slot = match claude_desktop::claude_role_keyword(normalized) {
        Some("opus" | "fable") => settings.opus_model_id.as_deref(),
        Some("haiku") => settings.haiku_model_id.as_deref(),
        Some("sonnet") => settings.sonnet_model_id.as_deref(),
        _ => None,
    };
    let lookup = |id: Option<&str>| -> Option<&'a models::ListedModel> {
        let id = id.map(str::trim).filter(|value| !value.is_empty())?;
        models
            .iter()
            .find(|model| model.internal_id == id || model.public_id == id)
    };
    if let Some(id) = role_slot.or(settings.default_model_id.as_deref()) {
        if id.starts_with("route:") || id.starts_with("group/") {
            return lookup(Some(id));
        }
    }
    lookup(role_slot)
        .or_else(|| lookup(settings.default_model_id.as_deref()))
        .or_else(|| lookup(settings.sonnet_model_id.as_deref()))
        .or_else(|| lookup(settings.opus_model_id.as_deref()))
        .or_else(|| lookup(settings.haiku_model_id.as_deref()))
        .or_else(|| {
            models
                .iter()
                .find(|model| model.visible_for(control_api::HarnessClient::ClaudeDesktop))
        })
        .or_else(|| models.first())
}

async fn count_tokens_for(
    state: ApiState,
    caller: GatewayCaller,
    headers: HeaderMap,
    body: Value,
) -> Response {
    if let Err(error) = authorized(&state, caller, &headers).await {
        return *error;
    }
    let parsed = match protocol::parse(Protocol::Messages, &body) {
        Ok(parsed) => parsed,
        Err(error) => return api_error(StatusCode::BAD_REQUEST, error),
    };
    let estimated =
        run_core::estimate_context_tokens(&parsed.request.prompt, &parsed.request.history);
    Json(json!({ "input_tokens": estimated })).into_response()
}

async fn generate(
    state: ApiState,
    caller: GatewayCaller,
    headers: HeaderMap,
    body: Value,
    protocol: Protocol,
) -> Response {
    if let Err(error) = authorized(&state, caller, &headers).await {
        return *error;
    }
    let Some(public_model_id) = body
        .get("model")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return api_error(StatusCode::BAD_REQUEST, "model is required");
    };
    let models =
        match models::collect_for(&state.store, &state.plugins, caller.entry(), false).await {
            Ok(models) => models,
            Err(error) => return api_error(StatusCode::CONFLICT, error),
        };
    let Some(model) = resolve_target_model(&state, caller, public_model_id, &models).await else {
        return api_error(StatusCode::NOT_FOUND, "model not found");
    };
    let redaction_active = match state.store.redaction_settings().await {
        Ok(settings) => settings.is_active(),
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let grouped = model
        .internal_id
        .starts_with(crate::provider::routing::PREFIX);
    if grouped && !protocol::group_compatible(protocol, &body) {
        return api_error(
            StatusCode::BAD_REQUEST,
            "Unsupported provider-specific state or options. Select the original model directly.",
        );
    }
    if !grouped && !redaction_active {
        if let Some(native) = &state.native {
            match state.store.model(&model.internal_id).await {
                Ok(Some(config)) if protocol.provider_type() == config.provider_type() => {
                    return match native
                        .forward(protocol, caller.call_id_prefix(), &headers, body, &config)
                        .await
                    {
                        Ok(response) => response,
                        Err(error) => api_error(StatusCode::BAD_GATEWAY, error),
                    };
                }
                Ok(_) => {}
                Err(error) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, error),
            }
        }
    }
    let parsed = match protocol::parse(protocol, &body) {
        Ok(parsed) => parsed,
        Err(error) => return api_error(StatusCode::BAD_REQUEST, error),
    };
    let id = format!("{}:{}", caller.call_id_prefix(), uuid::Uuid::new_v4());
    let mut request = parsed.request;
    request.model.model_id = model.internal_id.clone();
    let invocation = ModelInvocation {
        call_id: id.clone(),
        run_id: id.clone(),
        conversation_id: id.clone(),
        provider_call_index: 0,
        request: std::sync::Arc::new(request),
    };
    let cancellation = CancellationToken::new();
    let mut stream = if grouped {
        match state
            .provider
            .client_stream(
                invocation,
                cancellation.clone(),
                caller.entry(),
                parsed.stream,
            )
            .await
        {
            Ok((stream, _)) => stream,
            Err(e) => return api_error(StatusCode::BAD_GATEWAY, e),
        }
    } else {
        state.provider.stream(invocation, cancellation.clone())
    };
    if grouped {
        use futures_util::StreamExt;
        match stream.next().await {
            Some(Ok(first)) => {
                stream =
                    Box::pin(futures_util::stream::once(async move { Ok(first) }).chain(stream))
            }
            Some(Err(crate::Error::Upstream { status, .. })) => {
                return api_error(
                    StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
                    format!("Routing member returned HTTP {status}"),
                )
            }
            Some(Err(error)) => return api_error(StatusCode::BAD_GATEWAY, error),
            None => return api_error(StatusCode::BAD_GATEWAY, "No routing candidate responded"),
        }
    }
    if parsed.stream {
        output::streamed(
            protocol,
            stream,
            cancellation,
            id,
            parsed.public_model_id,
            parsed.custom_tools,
        )
    } else {
        match output::complete(
            protocol,
            stream,
            &id,
            &parsed.public_model_id,
            &parsed.custom_tools,
        )
        .await
        {
            Ok(response) => response.into_response(),
            Err(Error::Protocol(message)) => api_error(StatusCode::BAD_REQUEST, message),
            Err(error) => api_error(StatusCode::BAD_GATEWAY, error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplied_token_accepts_bearer_case_insensitive_raw_and_x_api_key() {
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, "Bearer tok-1".parse().unwrap());
        assert_eq!(supplied_token(&h), "tok-1");

        h.insert(header::AUTHORIZATION, "bearer tok-2".parse().unwrap());
        assert_eq!(supplied_token(&h), "tok-2");

        h.insert(header::AUTHORIZATION, "tok-3".parse().unwrap());
        assert_eq!(supplied_token(&h), "tok-3");

        h.clear();
        h.insert("x-api-key", "tok-4".parse().unwrap());
        assert_eq!(supplied_token(&h), "tok-4");
    }

    #[test]
    fn claude_desktop_models_payload_uses_anthropic_list_schema() {
        let models = vec![
            ListedModel {
                public_id: "ProviderA/gpt-5.4".into(),
                internal_id: "m1".into(),
                raw_model_id: "gpt-5.4".into(),
                display_name: "GPT-5.4".into(),
                group_label: "ProviderA".into(),
                visible_clients: vec![control_api::HarnessClient::ClaudeDesktop],
                context_window_tokens: Some(1_000_000),
                reasoning_levels: vec![],
                images: true,
            },
            ListedModel {
                public_id: "ProviderB/small".into(),
                internal_id: "m2".into(),
                raw_model_id: "small-model".into(),
                display_name: "Small".into(),
                group_label: "ProviderB".into(),
                visible_clients: vec![control_api::HarnessClient::ClaudeDesktop],
                context_window_tokens: Some(128_000),
                reasoning_levels: vec![],
                images: false,
            },
        ];
        let settings = crate::storage::ClaudeDesktopHarnessSettings {
            enabled: true,
            default_model_id: Some("m1".into()),
            opus_model_id: None,
            sonnet_model_id: Some("m1".into()),
            haiku_model_id: Some("m2".into()),
        };

        let payload = claude_desktop_models_payload(&settings, &models);
        assert_eq!(payload["has_more"], false);
        assert_eq!(payload["first_id"], claude_desktop::SONNET_ROUTE_ID);
        assert_eq!(payload["last_id"], claude_desktop::CURRENT_HAIKU_ROUTE_ID);
        let data = payload["data"].as_array().unwrap();
        assert_eq!(data.len(), 3);
        assert_eq!(data[0]["type"], "model");
        assert_eq!(data[0]["id"], claude_desktop::SONNET_ROUTE_ID);
        assert_eq!(data[0]["display_name"], "GPT-5.4 (ProviderA)");
        assert_eq!(data[0]["created_at"], claude_desktop::DEFAULT_CREATED_AT);
        assert_eq!(data[0]["supports1m"], true);
        assert_eq!(data[0]["description"], "ProviderA · gpt-5.4 · 1M");
        assert_eq!(data[2]["id"], claude_desktop::CURRENT_HAIKU_ROUTE_ID);
        assert!(data[2].get("supports1m").is_none());
        assert_eq!(data[2]["description"], "ProviderB · small-model");

        // Verify role slot resolution including fable -> opus fallback and dated IDs.
        let slot_settings = crate::storage::ClaudeDesktopHarnessSettings {
            enabled: true,
            default_model_id: Some("m1".into()),
            opus_model_id: Some("m2".into()),
            sonnet_model_id: Some("m1".into()),
            haiku_model_id: Some("m2".into()),
        };
        assert_eq!(
            resolve_claude_desktop_slot(&slot_settings, "claude-sonnet-4-6", &models)
                .map(|m| m.internal_id.as_str()),
            Some("m1")
        );
        assert_eq!(
            resolve_claude_desktop_slot(&slot_settings, "claude-fable-5", &models)
                .map(|m| m.internal_id.as_str()),
            Some("m2")
        );
        assert_eq!(
            resolve_claude_desktop_slot(&slot_settings, "claude-haiku-4-5-20251001", &models)
                .map(|m| m.internal_id.as_str()),
            Some("m2")
        );
    }
}
