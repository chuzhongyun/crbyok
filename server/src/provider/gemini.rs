//! Implements the native Google Gemini (`generateContent` / `streamGenerateContent`) adapter.
use std::collections::HashMap;

use async_stream::try_stream;
use base64::{engine::general_purpose::STANDARD, Engine};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use reqwest::Url;
use serde_json::{json, Map, Value};

use crate::{
    config::ProviderConfig,
    model::{ContentPart, ModelInvocation, ProjectedContent, ProjectedMessage, Role, Usage},
    Error, Result,
};

use super::{
    attempt::{send_once, Attempt},
    encode_body, json_request, map_sse_error, merge_extra_params, provider_event_error,
    recorder::recorded_headers,
    CallRecorder, FinishReason, ModelEvent, Provider, ProviderStream,
};

pub struct GeminiProvider {
    client: reqwest::Client,
    config: ProviderConfig,
    recorder: Option<CallRecorder>,
}

impl GeminiProvider {
    pub fn new(client: reqwest::Client, config: ProviderConfig) -> Self {
        Self {
            client,
            config,
            recorder: None,
        }
    }

    pub fn with_recorder(mut self, recorder: Option<CallRecorder>) -> Self {
        self.recorder = recorder;
        self
    }
}

impl Provider for GeminiProvider {
    fn stream(
        &self,
        invocation: ModelInvocation,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> ProviderStream {
        let client = self.client.clone();
        let config = self.config.clone();
        let recorder = self.recorder.clone();
        Box::pin(try_stream! {
            let ModelInvocation { call_id, request, .. } = invocation;
            let request_url = stream_url(&config.request_url, &request.model.model_id)?;
            let contents = gemini_contents(&request.history)?;
            let mut body = json!({ "contents": contents });
            if !request.prompt.instructions.is_empty() {
                body["systemInstruction"] = json!({
                    "parts": [{ "text": request.prompt.instructions }]
                });
            }
            if !request.prompt.tools.is_empty() {
                let declarations = request
                    .prompt
                    .tools
                    .iter()
                    .map(|tool| {
                        let mut decl = json!({
                            "name": tool.name,
                            "description": tool.description,
                        });
                        if let Some(params) = sanitize_gemini_schema(&tool.parameters) {
                            decl["parameters"] = params;
                        }
                        decl
                    })
                    .collect::<Vec<_>>();
                body["tools"] = json!([{ "functionDeclarations": declarations }]);
            }
            let mut generation_config = Map::new();
            if let Some(max_tokens) = request.model.max_output_tokens.or(config.max_output_tokens) {
                generation_config.insert("maxOutputTokens".into(), json!(max_tokens));
            }
            if let Some(thinking) = thinking_config(&request.model) {
                generation_config.insert("thinkingConfig".into(), thinking);
            }
            if !generation_config.is_empty() {
                body["generationConfig"] = Value::Object(generation_config);
            }
            merge_extra_params(&mut body, &request.model.extra_params)?;

            let request_headers = recorded_headers(&config, &[("content-type", "application/json")]);
            let body_bytes = encode_body("Gemini", &body)?;
            if let Some(recorder) = &recorder {
                recorder.request(request_headers, body_bytes.clone()).await?;
            }
            let has_explicit_auth = config.custom_headers.contains_key("x-goog-api-key")
                || config.custom_headers.contains_key(reqwest::header::AUTHORIZATION);
            let attempt = send_once(
                "Gemini",
                move || {
                    let mut req = client.post(&request_url);
                    if !config.api_key.is_empty() && !has_explicit_auth {
                        req = req.header("x-goog-api-key", &config.api_key);
                    }
                    json_request(req.headers(config.custom_headers.clone()), body_bytes)
                },
                &cancellation,
                recorder.as_ref(),
            )
            .await?;
            let Attempt::Response(response) = attempt else { return };
            yield ModelEvent::Start { model_call_id: call_id };

            let chunk_recorder = recorder.clone();
            let chunks = response
                .bytes_stream()
                .map(|chunk| chunk.map_err(Error::from))
                .then(move |chunk| {
                    let recorder = chunk_recorder.clone();
                    async move {
                        let chunk = chunk?;
                        if let Some(recorder) = recorder {
                            recorder.response_chunk(&chunk).await?;
                        }
                        Ok::<_, Error>(chunk)
                    }
                });
            let source = chunks.eventsource();
            futures_util::pin_mut!(source);

            let mut in_thinking = false;
            let mut in_text = false;
            let mut next_tool_index: usize = 0;
            let mut saw_tool = false;
            let mut saw_candidate = false;
            let mut finish: Option<FinishReason> = None;
            let mut final_usage: Option<Usage> = None;
            let mut thought_signatures = Map::new();

            while let Some(event) = tokio::select! {
                _ = cancellation.cancelled() => { return; }
                event = source.next() => event,
            } {
                let event = event.map_err(|error| map_sse_error("Gemini", error))?;
                let data = event.data.trim();
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                let value: Value = serde_json::from_str(data)?;
                if let Some(error) = provider_event_error("Gemini", &value) {
                    Err(error)?;
                }
                if let Some(usage) = value.get("usageMetadata") {
                    final_usage = Some(gemini_usage(usage));
                }
                if let Some(candidate) = value
                    .get("candidates")
                    .and_then(Value::as_array)
                    .and_then(|list| list.first())
                {
                    saw_candidate = true;
                    if let Some(parts) = candidate
                        .pointer("/content/parts")
                        .and_then(Value::as_array)
                    {
                        for part in parts {
                            let signature = part
                                .get("thoughtSignature")
                                .or_else(|| part.get("thought_signature"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty());
                            let is_thought = part
                                .get("thought")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            if is_thought {
                                if in_text {
                                    in_text = false;
                                    yield ModelEvent::TextEnd;
                                }
                                if !in_thinking {
                                    in_thinking = true;
                                    yield ModelEvent::ThinkingStart;
                                }
                                if let Some(text) = part.get("text").and_then(Value::as_str) {
                                    if !text.is_empty() {
                                        yield ModelEvent::ThinkingDelta(text.to_owned());
                                    }
                                }
                                if let Some(sig) = signature {
                                    thought_signatures
                                        .entry("__first__".to_owned())
                                        .or_insert_with(|| Value::String(sig.to_owned()));
                                }
                                continue;
                            }
                            if let Some(function_call) =
                                part.get("functionCall").and_then(Value::as_object)
                            {
                                if in_thinking {
                                    in_thinking = false;
                                    yield ModelEvent::ThinkingEnd;
                                }
                                if in_text {
                                    in_text = false;
                                    yield ModelEvent::TextEnd;
                                }
                                saw_tool = true;
                                let index = next_tool_index;
                                next_tool_index += 1;
                                let tool_call_id = function_call
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| format!("gemini_call_{index}"));
                                let name = function_call
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .ok_or_else(|| {
                                        Error::Protocol("Gemini functionCall missing name".into())
                                    })?
                                    .to_owned();
                                let args = function_call
                                    .get("args")
                                    .cloned()
                                    .unwrap_or_else(|| json!({}));
                                if let Some(sig) = signature {
                                    thought_signatures
                                        .insert(tool_call_id.clone(), Value::String(sig.to_owned()));
                                }
                                yield ModelEvent::ToolCallStart {
                                    index,
                                    call_id: tool_call_id,
                                    name,
                                };
                                yield ModelEvent::ToolCallArgumentsDelta {
                                    index,
                                    delta: serde_json::to_string(&args)?,
                                };
                                yield ModelEvent::ToolCallEnd { index };
                                continue;
                            }
                            if let Some(text) = part.get("text").and_then(Value::as_str) {
                                if !text.is_empty() {
                                    if in_thinking {
                                        in_thinking = false;
                                        yield ModelEvent::ThinkingEnd;
                                    }
                                    if !in_text {
                                        in_text = true;
                                        yield ModelEvent::TextStart;
                                    }
                                    yield ModelEvent::TextDelta(text.to_owned());
                                }
                                if let Some(sig) = signature {
                                    thought_signatures
                                        .entry("__first__".to_owned())
                                        .or_insert_with(|| Value::String(sig.to_owned()));
                                }
                            }
                        }
                    }
                    if let Some(reason) = candidate.get("finishReason").and_then(Value::as_str) {
                        finish = Some(match reason {
                            "MAX_TOKENS" => FinishReason::Length,
                            _ if saw_tool => FinishReason::ToolUse,
                            _ => FinishReason::Stop,
                        });
                    }
                }
            }

            if in_thinking {
                yield ModelEvent::ThinkingEnd;
            }
            if in_text {
                yield ModelEvent::TextEnd;
            }
            if !saw_candidate && finish.is_none() {
                Err(Error::Provider("Gemini stream ended without any candidate".into()))?;
            }
            if !thought_signatures.is_empty() {
                yield ModelEvent::ProviderReplayState(crate::model::ProviderReplayState {
                    provider_kind: "gemini".into(),
                    value: json!({ "thought_signatures": thought_signatures }),
                });
            }
            if let Some(usage) = final_usage {
                yield ModelEvent::Usage(usage);
            }
            let resolved_finish = match finish {
                Some(FinishReason::Length) => FinishReason::Length,
                _ if saw_tool => FinishReason::ToolUse,
                Some(reason) => reason,
                None => FinishReason::Stop,
            };
            yield ModelEvent::Done(resolved_finish);
        })
    }
}

pub(crate) fn stream_url(base_or_full: &str, model_id: &str) -> Result<String> {
    let mut url = Url::parse(base_or_full)
        .map_err(|error| Error::Config(format!("invalid Gemini request URL: {error}")))?;
    let trimmed_path = url.path().trim_end_matches('/').to_owned();
    if let Some(prefix) = trimmed_path.strip_suffix(":generateContent") {
        url.set_path(&format!("{prefix}:streamGenerateContent"));
    } else if !trimmed_path.ends_with(":streamGenerateContent") {
        let bare_model = model_id
            .trim()
            .strip_prefix("models/")
            .unwrap_or(model_id.trim());
        url.set_path(&format!(
            "{trimmed_path}/models/{bare_model}:streamGenerateContent"
        ));
    }
    let has_alt = url.query_pairs().any(|(key, _)| key == "alt");
    if !has_alt {
        url.query_pairs_mut().append_pair("alt", "sse");
    }
    Ok(url.to_string())
}

fn thinking_config(model: &crate::model::ModelSpec) -> Option<Value> {
    let effort = model.reasoning.effort.as_deref();
    let budget = model.reasoning.budget_tokens;
    if !model.reasoning.enabled && effort.is_none() && budget.is_none() {
        return None;
    }
    let mut config = Map::new();
    config.insert("includeThoughts".into(), Value::Bool(true));
    if let Some(tokens) = budget {
        config.insert("thinkingBudget".into(), json!(tokens));
    } else if let Some(effort) = effort {
        let lower_model = model.model_id.to_ascii_lowercase();
        if lower_model.contains("gemini-3") {
            let level = match effort {
                "low" => "LOW",
                "medium" => "MEDIUM",
                _ => "HIGH",
            };
            config.insert("thinkingLevel".into(), Value::String(level.into()));
        } else {
            let mapped_budget: u64 = match effort {
                "low" => 2_048,
                "medium" => 8_192,
                "high" => 16_384,
                _ => 32_768,
            };
            config.insert("thinkingBudget".into(), json!(mapped_budget));
        }
    }
    Some(Value::Object(config))
}

fn gemini_contents(messages: &[ProjectedMessage]) -> Result<Vec<Value>> {
    let mut output: Vec<Value> = Vec::new();
    let mut call_names: HashMap<String, String> = HashMap::new();

    for message in messages {
        match &message.content {
            ProjectedContent::Parts(parts) => {
                let converted = gemini_parts(parts);
                if !converted.is_empty() {
                    push_content(&mut output, role_name(&message.role), converted);
                }
            }
            ProjectedContent::Assistant {
                text,
                replay_state,
                calls,
                ..
            } => {
                let signatures = replay_state
                    .as_ref()
                    .filter(|state| state.provider_kind == "gemini")
                    .and_then(|state| state.value.get("thought_signatures"))
                    .and_then(Value::as_object);
                let mut parts = Vec::new();
                if !text.is_empty() {
                    parts.push(json!({ "text": text }));
                }
                for (index, call) in calls.iter().enumerate() {
                    call_names.insert(call.call_id.clone(), call.name.clone());
                    let args = if call.arguments.is_object() {
                        call.arguments.clone()
                    } else {
                        json!({})
                    };
                    let mut part = json!({
                        "functionCall": {
                            "name": call.name,
                            "args": args,
                        }
                    });
                    if let Some(sig) = signatures.and_then(|map| {
                        map.get(&call.call_id)
                            .or_else(|| (index == 0).then(|| map.get("__first__")).flatten())
                            .and_then(Value::as_str)
                    }) {
                        part["thoughtSignature"] = Value::String(sig.to_owned());
                    }
                    parts.push(part);
                }
                if !parts.is_empty() {
                    push_content(&mut output, "model", parts);
                }
            }
            ProjectedContent::ToolResult(result) => {
                let name = call_names
                    .get(&result.call_id)
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!result.name.is_empty()).then(|| result.name.clone()))
                    .unwrap_or_else(|| result.call_id.clone());
                let mut parts = vec![json!({
                    "functionResponse": {
                        "name": name,
                        "response": {
                            "result": result.content,
                        }
                    }
                })];
                if !result.provider_parts.is_empty() {
                    parts.extend(gemini_parts(&result.provider_parts));
                }
                push_content(&mut output, "user", parts);
            }
        }
    }

    Ok(output)
}

fn gemini_parts(parts: &[ContentPart]) -> Vec<Value> {
    parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text { text } if !text.is_empty() => Some(json!({ "text": text })),
            ContentPart::Text { .. } => None,
            ContentPart::Image { mime_type, data } => Some(json!({
                "inlineData": {
                    "mimeType": mime_type,
                    "data": STANDARD.encode(data),
                }
            })),
        })
        .collect()
}

fn push_content(output: &mut Vec<Value>, role: &str, parts: Vec<Value>) {
    if let Some(last) = output.last_mut() {
        if last.get("role").and_then(Value::as_str) == Some(role) {
            if let Some(existing) = last.get_mut("parts").and_then(Value::as_array_mut) {
                existing.extend(parts);
                return;
            }
        }
    }
    output.push(json!({ "role": role, "parts": parts }));
}

fn role_name(role: &Role) -> &'static str {
    match role {
        Role::User | Role::System | Role::Tool => "user",
        Role::Assistant => "model",
    }
}

fn sanitize_gemini_schema(value: &Value) -> Option<Value> {
    let obj = value.as_object()?;
    let mut out = Map::new();

    // Unwrap simple nullable unions like `anyOf: [{type: "string"}, {type: "null"}]`.
    if let Some(variants) = obj
        .get("anyOf")
        .or_else(|| obj.get("oneOf"))
        .and_then(Value::as_array)
    {
        let mut non_null = Vec::new();
        let mut nullable = false;
        for variant in variants {
            if variant.get("type").and_then(Value::as_str) == Some("null") {
                nullable = true;
            } else {
                non_null.push(variant);
            }
        }
        if non_null.len() == 1 {
            if let Some(mut inner) = sanitize_gemini_schema(non_null[0]) {
                if nullable {
                    if let Some(inner_obj) = inner.as_object_mut() {
                        inner_obj.insert("nullable".into(), Value::Bool(true));
                    }
                }
                if let Some(desc) = obj.get("description") {
                    if let Some(inner_obj) = inner.as_object_mut() {
                        inner_obj
                            .entry("description".to_owned())
                            .or_insert_with(|| desc.clone());
                    }
                }
                return Some(inner);
            }
        }
    }

    if let Some(ty) = obj.get("type") {
        match ty {
            Value::String(name) if name != "null" => {
                out.insert("type".into(), Value::String(name.clone()));
            }
            Value::Array(types) => {
                let mut primary = None;
                let mut nullable = false;
                for item in types {
                    if let Some(name) = item.as_str() {
                        if name == "null" {
                            nullable = true;
                        } else if primary.is_none() {
                            primary = Some(name.to_owned());
                        }
                    }
                }
                if let Some(name) = primary {
                    out.insert("type".into(), Value::String(name));
                }
                if nullable {
                    out.insert("nullable".into(), Value::Bool(true));
                }
            }
            _ => {}
        }
    }

    for key in [
        "description",
        "format",
        "nullable",
        "minimum",
        "maximum",
        "minItems",
        "maxItems",
    ] {
        if let Some(val) = obj.get(key) {
            out.insert(key.into(), val.clone());
        }
    }

    if let Some(values) = obj.get("enum").and_then(Value::as_array) {
        let strings: Vec<Value> = values
            .iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(Value::String(s.clone())),
                Value::Number(n) => Some(Value::String(n.to_string())),
                Value::Bool(b) => Some(Value::String(b.to_string())),
                _ => None,
            })
            .collect();
        if !strings.is_empty() {
            out.insert("enum".into(), Value::Array(strings));
            out.entry("type".to_owned())
                .or_insert_with(|| Value::String("string".into()));
        }
    } else if let Some(constant) = obj.get("const") {
        let text = match constant {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        };
        if let Some(text) = text {
            out.insert("enum".into(), Value::Array(vec![Value::String(text)]));
            out.entry("type".to_owned())
                .or_insert_with(|| Value::String("string".into()));
        }
    }

    if let Some(items) = obj.get("items") {
        if let Some(clean_items) = sanitize_gemini_schema(items) {
            out.insert("items".into(), clean_items);
        }
    }

    if let Some(props) = obj.get("properties").and_then(Value::as_object) {
        let mut clean_props = Map::new();
        for (name, schema) in props {
            if let Some(clean) = sanitize_gemini_schema(schema) {
                clean_props.insert(name.clone(), clean);
            }
        }
        if let Some(required) = obj.get("required").and_then(Value::as_array) {
            let valid_required: Vec<Value> = required
                .iter()
                .filter(|item| {
                    item.as_str()
                        .is_some_and(|name| clean_props.contains_key(name))
                })
                .cloned()
                .collect();
            if !valid_required.is_empty() {
                out.insert("required".into(), Value::Array(valid_required));
            }
        }
        out.insert("properties".into(), Value::Object(clean_props));
        out.entry("type".to_owned())
            .or_insert_with(|| Value::String("object".into()));
    }

    if out.is_empty() {
        out.insert("type".into(), Value::String("object".into()));
    }
    Some(Value::Object(out))
}

pub(crate) fn gemini_usage(value: &Value) -> Usage {
    let prompt = value.get("promptTokenCount").and_then(Value::as_u64);
    let cached = value.get("cachedContentTokenCount").and_then(Value::as_u64);
    let candidates = value.get("candidatesTokenCount").and_then(Value::as_u64);
    let thoughts = value.get("thoughtsTokenCount").and_then(Value::as_u64);
    let output_tokens = match (candidates, thoughts) {
        (Some(c), Some(t)) => Some(c.saturating_add(t)),
        (Some(c), None) => Some(c),
        (None, Some(t)) => Some(t),
        (None, None) => None,
    };
    let input_tokens = match (prompt, cached) {
        (Some(p), Some(c)) => Some(p.saturating_sub(c)),
        (Some(p), None) => Some(p),
        _ => None,
    };
    let total_tokens = value
        .get("totalTokenCount")
        .and_then(Value::as_u64)
        .or_else(|| {
            prompt
                .zip(output_tokens)
                .and_then(|(p, o)| p.checked_add(o))
        });
    Usage {
        input_tokens,
        context_input_tokens: prompt,
        output_tokens,
        total_tokens,
        cache_read_tokens: cached,
        cache_write_tokens: None,
        reasoning_tokens: thoughts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ModelRequest, ModelSpec, PromptSpec, ProviderReplayState, ToolCallContent,
        ToolResultContent,
    };
    use axum::{
        body::Body,
        http::{HeaderMap, Response},
        routing::post,
        Json, Router,
    };
    use tokio::net::TcpListener;

    #[test]
    fn stream_url_handles_base_versioned_and_full_endpoints() {
        assert_eq!(
            stream_url("https://generativelanguage.googleapis.com/v1beta", "gemini-2.5-pro")
                .unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            stream_url(
                "https://generativelanguage.googleapis.com/v1beta",
                "models/gemini-2.5-flash"
            )
            .unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            stream_url(
                "https://relay.example.com/v1beta/models/gemini-3-pro:generateContent",
                "gemini-3-pro"
            )
            .unwrap(),
            "https://relay.example.com/v1beta/models/gemini-3-pro:streamGenerateContent?alt=sse"
        );
    }

    #[test]
    fn gemini_contents_replays_thought_signature_and_maps_tool_results() {
        let history = vec![
            ProjectedMessage {
                message_id: "m1".into(),
                role: Role::User,
                content: ProjectedContent::Parts(vec![ContentPart::Text {
                    text: "check file".into(),
                }]),
            },
            ProjectedMessage {
                message_id: "m2".into(),
                role: Role::Assistant,
                content: ProjectedContent::Assistant {
                    text: String::new(),
                    thinking: "inspecting".into(),
                    replay_state: Some(ProviderReplayState {
                        provider_kind: "gemini".into(),
                        value: json!({ "thought_signatures": { "call-1": "sig-xyz" } }),
                    }),
                    calls: vec![ToolCallContent {
                        index: 0,
                        call_id: "call-1".into(),
                        name: "read_file".into(),
                        arguments: json!({ "path": "README.md" }),
                    }],
                },
            },
            ProjectedMessage {
                message_id: "m3".into(),
                role: Role::User,
                content: ProjectedContent::ToolResult(ToolResultContent {
                    call_id: "call-1".into(),
                    name: "read_file".into(),
                    content: "hello".into(),
                    is_error: false,
                    image: None,
                    provider_parts: Vec::new(),
                }),
            },
        ];

        let contents = gemini_contents(&history).unwrap();
        assert_eq!(contents.len(), 3);
        assert_eq!(contents[1]["role"], "model");
        assert_eq!(contents[1]["parts"][0]["functionCall"]["name"], "read_file");
        assert_eq!(contents[1]["parts"][0]["thoughtSignature"], "sig-xyz");
        assert_eq!(contents[2]["role"], "user");
        assert_eq!(
            contents[2]["parts"][0]["functionResponse"]["name"],
            "read_file"
        );
        assert_eq!(
            contents[2]["parts"][0]["functionResponse"]["response"]["result"],
            "hello"
        );
    }

    #[tokio::test]
    async fn streams_thinking_text_tool_calls_and_usage() {
        let router = Router::new().route(
            "/v1beta/models/gemini-2.5-pro:streamGenerateContent",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers.get("x-goog-api-key").unwrap(), "AIza-test");
                assert_eq!(body["generationConfig"]["maxOutputTokens"], 512);
                assert_eq!(body["generationConfig"]["thinkingConfig"]["includeThoughts"], true);
                assert_eq!(body["generationConfig"]["thinkingConfig"]["thinkingBudget"], 8192);
                let sse = concat!(
                    "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thought\":true,\"text\":\"plan\"}]}}]}\n\n",
                    "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Hello\"},{\"functionCall\":{\"name\":\"ls\",\"args\":{\"dir\":\".\"}},\"thoughtSignature\":\"sig-1\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":100,\"cachedContentTokenCount\":20,\"candidatesTokenCount\":30,\"thoughtsTokenCount\":10,\"totalTokenCount\":140}}\n\n"
                );
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from(sse))
                    .unwrap()
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        let provider = GeminiProvider::new(
            reqwest::Client::builder().no_proxy().build().unwrap(),
            ProviderConfig {
                kind: crate::config::ProviderKind::Gemini,
                request_url: format!("http://{addr}/v1beta"),
                api_key: "AIza-test".into(),
                custom_headers: reqwest::header::HeaderMap::new(),
                max_output_tokens: Some(512),
                request_timeout: std::time::Duration::from_secs(10),
                allowed_body_fields: None,
            },
        );
        let mut spec = ModelSpec::new("gemini-2.5-pro");
        spec.reasoning.enabled = true;
        spec.reasoning.effort = Some("medium".into());
        let invocation = ModelInvocation {
            call_id: "c1".into(),
            run_id: "r1".into(),
            conversation_id: "conv1".into(),
            provider_call_index: 0,
            request: std::sync::Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: "be helpful".into(),
                    tools: Vec::new(),
                },
                spec,
                vec![ProjectedMessage {
                    message_id: "u1".into(),
                    role: Role::User,
                    content: ProjectedContent::Parts(vec![ContentPart::Text { text: "hi".into() }]),
                }],
            )),
        };

        let mut stream = provider.stream(invocation, tokio_util::sync::CancellationToken::new());
        let mut events = Vec::new();
        while let Some(item) = stream.next().await {
            events.push(item.unwrap());
        }
        assert!(events
            .iter()
            .any(|e| matches!(e, ModelEvent::ThinkingDelta(t) if t == "plan")));
        assert!(events
            .iter()
            .any(|e| matches!(e, ModelEvent::TextDelta(t) if t == "Hello")));
        assert!(events
            .iter()
            .any(|e| matches!(e, ModelEvent::ToolCallStart { name, .. } if name == "ls")));
        assert!(events.iter().any(
            |e| matches!(e, ModelEvent::ProviderReplayState(s) if s.provider_kind == "gemini")
        ));
        assert!(events.iter().any(|e| matches!(e, ModelEvent::Usage(u) if u.input_tokens == Some(80) && u.cache_read_tokens == Some(20) && u.reasoning_tokens == Some(10) && u.output_tokens == Some(40))));
        assert!(events
            .iter()
            .any(|e| matches!(e, ModelEvent::Done(FinishReason::ToolUse))));
        server.abort();
    }
}
