//! External OpenAI/Anthropic compatible API and local Codex / Claude Code harness gateway.
mod direct;
mod models;
mod output;
mod protocol;

use std::sync::Arc;

use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::{
    harness::{codex::CODEX_TOKEN_HEADER, CLAUDE_CODE_HARNESS_ID, CODEX_HARNESS_ID},
    model::ModelInvocation,
    plugin::PluginRegistry,
    provider::Provider,
    storage::Store,
    Error,
};

use self::protocol::Protocol;
pub use direct::NativeForwarder;
pub(crate) use models::{list as listed_models, ListedModel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GatewayCaller {
    ExternalApi,
    Codex,
    ClaudeCode,
}

impl GatewayCaller {
    fn call_id_prefix(self) -> &'static str {
        match self {
            Self::ExternalApi => "external-api",
            Self::Codex => "harness:codex",
            Self::ClaudeCode => "harness:claude-code",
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
        .with_state(ApiState {
            store,
            plugins,
            provider,
            native,
        })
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
        .or_else(|| {
            headers
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer "))
        })
        .or_else(|| {
            headers
                .get("x-api-key")
                .and_then(|value| value.to_str().ok())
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

async fn list_models_for(state: ApiState, caller: GatewayCaller, headers: HeaderMap) -> Response {
    if let Err(error) = authorized(&state, caller, &headers).await {
        return *error;
    }
    match models::list(&state.store, &state.plugins).await {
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
            let slot_internal = if lower.contains("opus") {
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
    let models = match models::list(&state.store, &state.plugins).await {
        Ok(models) => models,
        Err(error) => return api_error(StatusCode::CONFLICT, error),
    };
    let Some(model) = resolve_target_model(&state, caller, public_model_id, &models).await else {
        return api_error(StatusCode::NOT_FOUND, "model not found");
    };
    let redaction_active = state
        .store
        .redaction_settings()
        .await
        .map(|settings| settings.is_active())
        .unwrap_or(false);
    if !redaction_active {
        if let Some(native) = &state.native {
            match state.store.model(&model.internal_id).await {
                Ok(Some(config)) if protocol.provider_type() == config.provider_type() => {
                    let api_key = match state.store.model_api_key(&config).await {
                        Ok(api_key) => api_key,
                        Err(error) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, error),
                    };
                    return match native
                        .forward(
                            protocol,
                            caller.call_id_prefix(),
                            &headers,
                            body,
                            &config,
                            &api_key,
                        )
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
    let stream = state.provider.stream(invocation, cancellation.clone());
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
