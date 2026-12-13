//! Routes model requests to built-in configurations or stable plugin model IDs.
use std::{sync::Arc, time::Duration};

use async_stream::try_stream;
use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use crate::{
    config::{ProviderConfig, ProviderKind},
    model::{ModelInvocation, ModelLatency, NewLlmCall, ProviderType},
    plugin::{PluginRegistry, ADAPTER_ID_PREFIX},
    redaction::{RedactionAudit, RedactionDecision, RedactionEngine, RestoreMetrics},
    storage::Store,
    Error, Result,
};

use super::{
    normalize::NormalizedProvider, recorder::CancelOnDrop, AnthropicProvider, CallRecorder,
    FinishReason, GeminiProvider, ModelEvent, OpenAiChatProvider, OpenAiResponsesProvider,
    Provider, ProviderStream,
};

pub struct ProviderRouter {
    store: Store,
    plugins: PluginRegistry,
    clients: crate::network::NetworkClients,
    redaction: RedactionEngine,
    request_timeout: Duration,
    stream_idle_timeout: Duration,
}

impl ProviderRouter {
    pub fn new(
        store: Store,
        plugins: PluginRegistry,
        clients: crate::network::NetworkClients,
        request_timeout: Duration,
        stream_idle_timeout: Duration,
    ) -> Self {
        Self {
            store,
            plugins,
            clients,
            redaction: RedactionEngine::new(),
            request_timeout,
            stream_idle_timeout,
        }
    }

    pub fn with_redaction(mut self, redaction: RedactionEngine) -> Self {
        self.redaction = redaction;
        self
    }
}

impl Provider for ProviderRouter {
    fn stream(
        &self,
        invocation: ModelInvocation,
        cancellation: CancellationToken,
    ) -> ProviderStream {
        let store = self.store.clone();
        let plugins = self.plugins.clone();
        let clients = self.clients.clone();
        let redaction = self.redaction.clone();
        let request_timeout = self.request_timeout;
        let stream_idle_timeout = self.stream_idle_timeout;
        Box::pin(try_stream! {
            let mut selected = invocation.request.model.model_id.clone();
            let redaction_settings = store.redaction_settings().await?;
            let target_provider_key =
                resolve_redaction_provider_key(&store, &selected).await;

            let mut invocation = invocation;
            let mut redaction_audit: Option<RedactionAudit> = None;
            let mut active_shaped_tokens: Vec<String> = Vec::new();
            let mut should_restore = false;

            if redaction_settings.is_active()
                && !target_provider_key
                    .as_deref()
                    .is_some_and(|key| redaction_settings.is_provider_unmasked(key))
            {
                match redaction
                    .evaluate_invocation(&redaction_settings, invocation)
                    .await
                {
                    RedactionDecision::Proceed {
                        invocation: next_invocation,
                        audit,
                        active_shaped_tokens: shaped,
                    } => {
                        invocation = next_invocation;
                        should_restore = audit
                            .as_ref()
                            .is_some_and(|a| a.total_masked > 0);
                        redaction_audit = audit;
                        active_shaped_tokens = shaped;
                    }
                    RedactionDecision::Reroute {
                        invocation: unmasked,
                        target_model_id,
                        audit,
                    } => {
                        // Fail-closed: sensitive request reroutes to the configured trusted
                        // model unmasked and NEVER falls back to the original public model.
                        invocation = unmasked;
                        selected = target_model_id;
                        redaction_audit = Some(audit);
                        should_restore = false;
                    }
                    RedactionDecision::Block {
                        invocation: blocked_inv,
                        reason,
                        audit,
                    } => {
                        let error = Error::Provider(reason);
                        if let Ok(recorder) = start_recorder(
                            &store,
                            &blocked_inv,
                            &selected,
                            &selected,
                            if selected.starts_with(ADAPTER_ID_PREFIX) {
                                ProviderType::Plugin
                            } else {
                                ProviderType::OpenAiChat
                            },
                            "redaction://blocked",
                            &selected,
                        )
                        .await
                        {
                            if redaction_settings.record_audit_log {
                                recorder.set_redaction(audit).await;
                            }
                            let _ = recorder.failed(&error).await;
                        }
                        Err(error)?;
                        unreachable!()
                    }
                }
            }

            // 两条分支只负责装配 Recorder 与 Provider 流;
            // 事件消费(空闲超时看门狗、记录、错误规范化)对两者完全一致。
            let (recorder, _cancel_on_drop, raw_stream): (CallRecorder, CancelOnDrop, ProviderStream) =
                if selected.starts_with(ADAPTER_ID_PREFIX) {
                    // 插件模型与内置模型走完全相同的流程:资源选择与将来的
                    // 负载均衡都在插件 Provider 内部。
                    let plan = plugins.plan_model(&selected).await?;
                    let recorder = start_recorder(&store, &invocation, &selected, &plan.model.display_name, ProviderType::Plugin, &plan.request_url, &plan.model.model_id).await?;
                    let guard = recorder.cancel_on_drop();
                    let mut model = invocation.request.model.clone();
                    model.display_name = Some(plan.model.display_name.clone());
                    if let Some(tokens) = plan.model.max_output_tokens {
                        model.max_output_tokens.get_or_insert(tokens);
                    }
                    let routed = invocation.with_model(model);
                    let provider: Arc<dyn Provider> = Arc::new(NormalizedProvider::new(Arc::new(PluginModelProvider {
                        registry: plugins.clone(),
                        recorder: recorder.clone(),
                    })));
                    (recorder, guard, provider.stream(routed, cancellation.clone()))
                } else {
                    let model = store.model(&selected).await?.ok_or_else(|| Error::Provider(format!("unknown model: {selected}")))?;
                    let provider_type = model.provider_type();
                    let request_url = model.request_url()?;
                    let mut spec = invocation.request.model.clone();
                    model.configure(&mut spec);
                    spec.extra_params =
                        super::request_template::render_json_strings(
                            model.extra_params(),
                            &invocation.conversation_id,
                        );
                    spec.model_id = model.model_id.clone();
                    let routed = invocation.with_model(spec);
                    let recorder = start_recorder(&store, &invocation, &model.id, &model.display_name, provider_type, &request_url, &model.model_id).await?;
                    let guard = recorder.cancel_on_drop();
                    let api_key = store.model_api_key(&model).await?;
                    let default_headers = store.default_headers_settings().await?;
                    let config = ProviderConfig {
                        kind: provider_kind(provider_type),
                        request_url,
                        api_key,
                        custom_headers: effective_custom_headers_for_model(
                            &default_headers,
                            model.custom_headers_enabled,
                            &model.custom_headers,
                            &invocation.conversation_id,
                            Some(&model.model_id),
                        )?,
                        max_output_tokens: model.max_output_tokens(),
                        request_timeout,
                        allowed_body_fields: None,
                    };
                    let client = clients.provider_client(request_timeout).await?;
                    let provider = build_observed(&config, recorder.clone(), client)?;
                    (recorder, guard, provider.stream(routed, cancellation.clone()))
                };

            let (mut stream, restore_metrics): (ProviderStream, Option<Arc<RestoreMetrics>>) =
                if should_restore {
                    let (wrapped, metrics) =
                        redaction.wrap_restore_stream(raw_stream, active_shaped_tokens);
                    (wrapped, Some(metrics))
                } else {
                    (raw_stream, None)
                };
            if redaction_settings.record_audit_log {
                if let Some(audit) = redaction_audit.clone() {
                    recorder.set_redaction(audit).await;
                }
            }

            let stream_started = std::time::Instant::now();
            tracing::debug!(
                model = %selected,
                request_timeout_ms = request_timeout.as_millis() as u64,
                stream_idle_timeout_ms = stream_idle_timeout.as_millis() as u64,
                "provider stream created"
            );
            let mut last_event_time = std::time::Instant::now();
            let mut event_count: u64 = 0;
            let mut window = super::delta::DeltaWindow::default();
            // `Done` is the provider's terminal event. Remember it so stream
            // teardown can mark the call completed instead of mistaking the
            // normal end of the source for a truncated response.
            let mut done: Option<FinishReason> = None;
            loop {
                // Wake for whichever comes first: a provider event, the end of
                // the coalescing window, or the stream idle timeout.
                let wait = window
                    .deadline()
                    .map(|deadline| {
                        deadline
                            .saturating_duration_since(std::time::Instant::now())
                            .min(stream_idle_timeout)
                    })
                    .unwrap_or(stream_idle_timeout);
                let next = next_provider_event(&mut stream, wait).await;
                match next {
                    Ok(Some(event)) => {
                        let now = std::time::Instant::now();
                        let gap_ms = now.duration_since(last_event_time).as_millis() as u64;
                        let elapsed_ms = now.duration_since(stream_started).as_millis() as u64;
                        event_count += 1;
                        last_event_time = now;
                        match event {
                            Ok(event) => {
                                if gap_ms > 5000 {
                                    tracing::debug!(
                                        gap_ms,
                                        elapsed_ms,
                                        event = event_name(&event),
                                        event_count,
                                        "slow gap detected between provider events"
                                    );
                                }
                                // Record the raw provider event; coalescing is
                                // only about what the consumer sees.
                                recorder.event(&event).await?;
                                if let ModelEvent::Done(reason) = &event {
                                    done = Some(*reason);
                                }
                                for event in window.push(event) {
                                    yield event;
                                }
                                if done.is_some() {
                                    // Nothing after `Done` is part of the
                                    // response. Stop reading instead of
                                    // waiting for an upstream close that may
                                    // never come.
                                    break;
                                }
                            }
                            Err(error) => {
                                let error = normalize_provider_stream_error(error, request_timeout);
                                tracing::debug!(
                                    error = %error,
                                    elapsed_ms,
                                    gap_ms,
                                    event_count,
                                    "provider stream error"
                                );
                                for event in window.flush() {
                                    yield event;
                                }
                                recorder.failed(&error).await?;
                                Err(error)?;
                            }
                        }
                    }
                    Ok(None) => {
                        for event in window.flush() {
                            yield event;
                        }
                        break;
                    }
                    Err(_) => {
                        // `next_provider_event` timed out. It was either the
                        // delta window or the idle timeout: flush buffered
                        // fragments only when their window really elapsed.
                        if window.is_due(std::time::Instant::now()) {
                            for event in window.flush() {
                                yield event;
                            }
                            continue;
                        }
                        let elapsed_ms = stream_started.elapsed().as_millis() as u64;
                        let error = stream_idle_timeout_error(stream_idle_timeout);
                        tracing::warn!(
                            error = %error,
                            elapsed_ms,
                            event_count,
                            idle_timeout_ms = stream_idle_timeout.as_millis() as u64,
                            "provider stream idle timeout"
                        );
                        for event in window.flush() {
                            yield event;
                        }
                        recorder.failed(&error).await?;
                        Err::<(), _>(error)?;
                    }
                }
            }
            if redaction_settings.record_audit_log {
                if let (Some(mut audit), Some(metrics)) = (redaction_audit, restore_metrics) {
                    let (restored, unresolved) = metrics.snapshot();
                    audit.restored = restored;
                    audit.unresolved = unresolved;
                    recorder.set_redaction(audit).await;
                }
            }
            finish_stream(&recorder, &cancellation, done).await?;
        })
    }
}

async fn resolve_redaction_provider_key(store: &Store, selected: &str) -> Option<String> {
    if let Some(rest) = selected.strip_prefix(ADAPTER_ID_PREFIX) {
        let mut parts = rest.splitn(3, '/');
        let plugin_id = parts.next()?;
        let provider_id = parts.next()?;
        return Some(format!("{ADAPTER_ID_PREFIX}{plugin_id}/{provider_id}"));
    }
    store
        .model(selected)
        .await
        .ok()
        .flatten()
        .map(|m| m.provider_id)
}

fn event_name(event: &super::ModelEvent) -> &'static str {
    match event {
        super::ModelEvent::Start { .. } => "Start",
        super::ModelEvent::TextStart => "TextStart",
        super::ModelEvent::TextDelta(_) => "TextDelta",
        super::ModelEvent::TextEnd => "TextEnd",
        super::ModelEvent::ThinkingStart => "ThinkingStart",
        super::ModelEvent::ThinkingDelta(_) => "ThinkingDelta",
        super::ModelEvent::ThinkingEnd => "ThinkingEnd",
        super::ModelEvent::ToolCallStart { .. } => "ToolCallStart",
        super::ModelEvent::ToolCallArgumentsDelta { .. } => "ToolCallArgsDelta",
        super::ModelEvent::ToolCallEnd { .. } => "ToolCallEnd",
        super::ModelEvent::ProviderReplayState(_) => "ReplayState",
        super::ModelEvent::Usage(_) => "Usage",
        super::ModelEvent::Done(_) => "Done",
    }
}

async fn start_recorder(
    store: &Store,
    invocation: &ModelInvocation,
    model_hash: &str,
    display_name: &str,
    provider_type: ProviderType,
    request_url: &str,
    model_id: &str,
) -> Result<CallRecorder> {
    CallRecorder::start(
        store.clone(),
        NewLlmCall {
            call_id: invocation.call_id.clone(),
            run_id: invocation.run_id.clone(),
            conversation_id: invocation.conversation_id.clone(),
            provider_call_index: invocation.provider_call_index.min(i64::MAX as u64) as i64,
            model_hash: model_hash.into(),
            provider_type,
            provider_url: request_url.into(),
            request_type: provider_type,
            request_url: request_url.into(),
            model_id: model_id.into(),
            display_name: display_name.into(),
            reasoning_effort: invocation.request.model.reasoning.effort.clone(),
            fast: invocation.request.model.latency == ModelLatency::Fast,
            message_count: invocation.request.history.len(),
            tool_count: invocation.request.prompt.tools.len(),
            detailed: false,
        },
    )
    .await
}

async fn finish_stream(
    recorder: &CallRecorder,
    cancellation: &CancellationToken,
    done: Option<FinishReason>,
) -> Result<()> {
    if recorder.is_finished() {
        return Ok(());
    }
    if let Some(reason) = done {
        recorder.completed(reason).await
    } else if cancellation.is_cancelled() {
        recorder.cancelled().await
    } else {
        let error = Error::Provider("provider stream ended without Done".into());
        recorder.failed(&error).await?;
        Err(error)
    }
}

/// 插件模型的 Provider 实现;对路由与规范化层完全等同于内置 Provider。
struct PluginModelProvider {
    registry: PluginRegistry,
    recorder: CallRecorder,
}

impl Provider for PluginModelProvider {
    fn stream(
        &self,
        invocation: ModelInvocation,
        cancellation: CancellationToken,
    ) -> ProviderStream {
        self.registry
            .stream_model(invocation, cancellation, Some(self.recorder.clone()))
    }
}

fn provider_kind(provider_type: ProviderType) -> ProviderKind {
    match provider_type {
        ProviderType::OpenAiChat => ProviderKind::OpenAiChat,
        ProviderType::OpenAiResponses => ProviderKind::OpenAiResponses,
        ProviderType::Anthropic => ProviderKind::Anthropic,
        ProviderType::Gemini => ProviderKind::Gemini,
        // 内置模型的 provider_type 只来自 ModelType,不可能是插件。
        ProviderType::Plugin => unreachable!("plugin models never use built-in provider configs"),
    }
}

async fn next_provider_event(
    stream: &mut ProviderStream,
    idle_timeout: Duration,
) -> std::result::Result<Option<Result<super::ModelEvent>>, tokio::time::error::Elapsed> {
    tokio::time::timeout(idle_timeout, stream.next()).await
}

fn stream_idle_timeout_error(idle_timeout: Duration) -> Error {
    Error::Provider(format!(
        "provider stream idle timeout: no events received for {} seconds ({} minutes)",
        idle_timeout.as_secs(),
        idle_timeout.as_secs() / 60
    ))
}

fn request_timeout_error(request_timeout: Duration) -> Error {
    Error::Provider(format!(
        "provider request timed out after {} seconds ({} minutes)",
        request_timeout.as_secs(),
        request_timeout.as_secs() / 60
    ))
}

fn normalize_provider_stream_error(error: Error, request_timeout: Duration) -> Error {
    match error {
        Error::Http(source) if source.is_timeout() => request_timeout_error(request_timeout),
        Error::Http(source) if source.is_body() => Error::Provider(format!(
            "provider stream transport failed while reading the response body: {}",
            root_error_message(&source)
        )),
        error => error,
    }
}

fn root_error_message(error: &(dyn std::error::Error + 'static)) -> String {
    let mut current = error;
    while let Some(source) = current.source() {
        current = source;
    }
    current.to_string()
}

/// Global default headers must never clobber provider credentials or HTTP/JSON framing.
fn is_protected_default_header(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "authorization"
            | "x-api-key"
            | "x-goog-api-key"
            | "proxy-authorization"
            | "content-type"
            | "content-length"
            | "host"
            | "connection"
            | "transfer-encoding"
    )
}

pub(crate) fn merge_header_objects(
    defaults: &crate::storage::DefaultHeadersSettings,
    provider_enabled: bool,
    provider_headers: &serde_json::Value,
) -> serde_json::Value {
    let mut merged = serde_json::Map::new();
    if defaults.enabled {
        for (name, value) in &defaults.headers {
            if is_protected_default_header(name) {
                continue;
            }
            merged.insert(name.clone(), serde_json::Value::String(value.clone()));
        }
    }
    if provider_enabled {
        if let Some(object) = provider_headers.as_object() {
            for (name, value) in object {
                // 供应商单独配置的同名请求头（忽略大小写）优先于全局默认请求头。
                merged.retain(|existing, _| !existing.eq_ignore_ascii_case(name));
                merged.insert(name.clone(), value.clone());
            }
        }
    }
    serde_json::Value::Object(merged)
}

#[cfg(test)]
pub(crate) fn effective_custom_headers(
    defaults: &crate::storage::DefaultHeadersSettings,
    provider_enabled: bool,
    provider_headers: &serde_json::Value,
    conversation_id: &str,
) -> Result<reqwest::header::HeaderMap> {
    effective_custom_headers_for_model(
        defaults,
        provider_enabled,
        provider_headers,
        conversation_id,
        None,
    )
}

pub(crate) fn effective_custom_headers_for_model(
    defaults: &crate::storage::DefaultHeadersSettings,
    provider_enabled: bool,
    provider_headers: &serde_json::Value,
    conversation_id: &str,
    model_id: Option<&str>,
) -> Result<reqwest::header::HeaderMap> {
    let has_defaults = defaults.applies_to_custom_provider();
    if !has_defaults && !provider_enabled {
        return Ok(reqwest::header::HeaderMap::new());
    }
    if !has_defaults {
        return custom_headers_for_model(provider_headers, conversation_id, model_id);
    }
    if provider_enabled && !provider_headers.is_object() {
        return Err(Error::Config("custom headers must be an object".into()));
    }
    let merged = merge_header_objects(defaults, provider_enabled, provider_headers);
    custom_headers_for_model(&merged, conversation_id, model_id)
}

#[cfg(test)]
pub(crate) fn custom_headers(
    value: &serde_json::Value,
    conversation_id: &str,
) -> Result<reqwest::header::HeaderMap> {
    custom_headers_for_model(value, conversation_id, None)
}

fn custom_headers_for_model(
    value: &serde_json::Value,
    conversation_id: &str,
    model_id: Option<&str>,
) -> Result<reqwest::header::HeaderMap> {
    let ctx = super::request_template::TemplateContext::for_request(conversation_id, model_id);
    let rendered = super::request_template::render_json_strings_with_context(value, &ctx);
    let object = rendered
        .as_object()
        .ok_or_else(|| Error::Config("custom headers must be an object".into()))?;
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in object {
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| Error::Config(format!("invalid custom header name: {error}")))?;
        let value = value
            .as_str()
            .ok_or_else(|| Error::Config("custom header values must be strings".into()))?;
        let value = reqwest::header::HeaderValue::from_str(value)
            .map_err(|error| Error::Config(format!("invalid custom header value: {error}")))?;
        headers.insert(name, value);
    }
    Ok(headers)
}

pub fn build(config: &ProviderConfig) -> Result<Arc<dyn Provider>> {
    build_inner(config, None, None)
}

fn build_observed(
    config: &ProviderConfig,
    recorder: CallRecorder,
    client: reqwest::Client,
) -> Result<Arc<dyn Provider>> {
    build_inner(config, Some(recorder), Some(client))
}

fn build_inner(
    config: &ProviderConfig,
    recorder: Option<CallRecorder>,
    client: Option<reqwest::Client>,
) -> Result<Arc<dyn Provider>> {
    let client = match client {
        Some(client) => client,
        None => reqwest::Client::builder()
            .timeout(config.request_timeout)
            .build()?,
    };
    let provider: Arc<dyn Provider> = match config.kind {
        ProviderKind::OpenAiChat => {
            Arc::new(OpenAiChatProvider::new(client, config.clone()).with_recorder(recorder))
        }
        ProviderKind::OpenAiResponses => {
            Arc::new(OpenAiResponsesProvider::new(client, config.clone()).with_recorder(recorder))
        }
        ProviderKind::Anthropic => {
            Arc::new(AnthropicProvider::new(client, config.clone()).with_recorder(recorder))
        }
        ProviderKind::Gemini => {
            Arc::new(GeminiProvider::new(client, config.clone()).with_recorder(recorder))
        }
    };
    Ok(Arc::new(NormalizedProvider::new(provider)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_cursor_conversation_id_in_custom_header_values() {
        let template = serde_json::json!({
            "x-opencode-session-id": "{{SessionId}}",
            "x-label": "cursor/{{SessionId}}"
        });

        let headers = custom_headers(&template, "cursor-conversation-id").unwrap();

        assert_eq!(
            headers.get("x-opencode-session-id").unwrap(),
            "cursor-conversation-id"
        );
        assert_eq!(
            headers.get("x-label").unwrap(),
            "cursor/cursor-conversation-id"
        );
        assert_eq!(template["x-opencode-session-id"], "{{SessionId}}");
    }

    #[test]
    fn effective_custom_headers_respects_disabled_and_provider_override() {
        use crate::storage::DefaultHeadersSettings;
        use std::collections::BTreeMap;

        let disabled = DefaultHeadersSettings {
            enabled: false,
            headers: BTreeMap::from([("User-Agent".into(), "Cursor/3.0".into())]),
            ..Default::default()
        };
        let empty =
            effective_custom_headers(&disabled, false, &serde_json::json!({}), "conv-1").unwrap();
        assert!(empty.is_empty());

        let enabled = DefaultHeadersSettings {
            enabled: true,
            headers: BTreeMap::from([
                ("User-Agent".into(), "Cursor/3.0".into()),
                ("X-Shared".into(), "global-{{SessionId}}".into()),
            ]),
            ..Default::default()
        };
        let from_default =
            effective_custom_headers(&enabled, false, &serde_json::json!({}), "conv-1").unwrap();
        assert_eq!(from_default.get("user-agent").unwrap(), "Cursor/3.0");
        assert_eq!(from_default.get("x-shared").unwrap(), "global-conv-1");

        let overridden = effective_custom_headers(
            &enabled,
            true,
            &serde_json::json!({ "user-agent": "CustomAgent/1.0", "X-Only": "1" }),
            "conv-1",
        )
        .unwrap();
        assert_eq!(overridden.get("user-agent").unwrap(), "CustomAgent/1.0");
        assert_eq!(overridden.get("x-shared").unwrap(), "global-conv-1");
        assert_eq!(overridden.get("x-only").unwrap(), "1");

        // Protected auth/protocol headers in global defaults are stripped so real credentials
        // and HTTP/JSON framing cannot be clobbered, while provider-specific headers still apply.
        let unsafe_defaults = DefaultHeadersSettings {
            enabled: true,
            headers: BTreeMap::from([
                (
                    "Authorization".into(),
                    "Bearer {{access_token_or_api_key}}".into(),
                ),
                ("x-api-key".into(), "{{api_key}}".into()),
                ("Content-Type".into(), "text/plain".into()),
                ("User-Agent".into(), "claude-cli/2.1.330".into()),
            ]),
            ..Default::default()
        };
        let safe = effective_custom_headers_for_model(
            &unsafe_defaults,
            false,
            &serde_json::json!({}),
            "conv-1",
            Some("claude-sonnet-4"),
        )
        .unwrap();
        assert!(safe.get("authorization").is_none());
        assert!(safe.get("x-api-key").is_none());
        assert!(safe.get("content-type").is_none());
        assert_eq!(safe.get("user-agent").unwrap(), "claude-cli/2.1.330");

        let explicit_provider_auth = effective_custom_headers_for_model(
            &unsafe_defaults,
            true,
            &serde_json::json!({ "Authorization": "Bearer real-provider-token" }),
            "conv-1",
            Some("claude-sonnet-4"),
        )
        .unwrap();
        assert_eq!(
            explicit_provider_auth.get("authorization").unwrap(),
            "Bearer real-provider-token"
        );
    }

    #[tokio::test]
    async fn pending_provider_event_hits_the_idle_timeout() {
        let mut stream: ProviderStream = Box::pin(futures_util::stream::pending());

        let result = next_provider_event(&mut stream, Duration::from_millis(1)).await;

        assert!(result.is_err());
    }

    #[test]
    fn timeout_errors_state_the_boundary_and_duration() {
        let Error::Provider(idle) = stream_idle_timeout_error(Duration::from_secs(30 * 60)) else {
            panic!("idle timeout must be a provider error");
        };
        assert_eq!(
            idle,
            "provider stream idle timeout: no events received for 1800 seconds (30 minutes)"
        );

        let Error::Provider(request) = request_timeout_error(Duration::from_secs(60 * 60)) else {
            panic!("request timeout must be a provider error");
        };
        assert_eq!(
            request,
            "provider request timed out after 3600 seconds (60 minutes)"
        );
    }
}
