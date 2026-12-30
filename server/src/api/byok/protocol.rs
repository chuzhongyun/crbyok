use std::collections::HashSet;

use base64::Engine;
use serde_json::{json, Value};

use crate::{
    model::{
        ContentPart, ModelRequest, ModelSpec, ProjectedContent, ProjectedMessage, PromptSpec,
        ProviderType, Role, ToolCallContent, ToolDefinition, ToolResultContent,
    },
    Error, Result,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Protocol {
    Chat,
    Responses,
    Messages,
}

impl Protocol {
    pub(super) fn provider_type(self) -> ProviderType {
        match self {
            Self::Chat => ProviderType::OpenAiChat,
            Self::Responses => ProviderType::OpenAiResponses,
            Self::Messages => ProviderType::Anthropic,
        }
    }
}

pub(super) struct ParsedRequest {
    pub public_model_id: String,
    pub request: ModelRequest,
    pub stream: bool,
    pub custom_tools: HashSet<String>,
}

/// Native options must not disappear in the gateway's normalized request.
pub(super) fn group_compatible(protocol: Protocol, body: &Value) -> bool {
    crate::provider::routing::portable(body)
        && body.as_object().is_some_and(|o| {
            o.iter().all(|(key, value)| match key.as_str() {
                "model" | "tools" | "stream" => true,
                "tool_choice" => value == "auto" || value.get("type").is_some_and(|v| v == "auto"),
                "store" => value == false,
                "n" => value == 1,
                "messages" | "max_tokens" => {
                    matches!(protocol, Protocol::Chat | Protocol::Messages)
                }
                "max_completion_tokens" | "reasoning_effort" => matches!(protocol, Protocol::Chat),
                "input" | "instructions" | "max_output_tokens" => {
                    matches!(protocol, Protocol::Responses)
                }
                "reasoning" => {
                    matches!(protocol, Protocol::Responses)
                        && value
                            .as_object()
                            .is_some_and(|v| v.keys().all(|k| k == "effort"))
                }
                "system" | "thinking" => matches!(protocol, Protocol::Messages),
                "output_config" => {
                    matches!(protocol, Protocol::Messages)
                        && value
                            .as_object()
                            .is_some_and(|v| v.keys().all(|k| k == "effort"))
                }
                _ => false,
            })
        })
}

pub(super) fn parse(protocol: Protocol, body: &Value) -> Result<ParsedRequest> {
    let public_model_id = required_string(body, "model")?.to_owned();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let mut prompt = PromptSpec {
        instructions: String::new(),
        tools: Vec::new(),
    };
    let mut history = Vec::new();
    let mut custom_tools = HashSet::new();
    let mut model = ModelSpec::new(&public_model_id);
    if public_model_id.len() >= 4
        && public_model_id[public_model_id.len() - 4..].eq_ignore_ascii_case("[1m]")
    {
        model.context_window_tokens = Some(1_000_000);
    }
    match protocol {
        Protocol::Chat => {
            parse_chat_messages(body.get("messages"), &mut prompt, &mut history)?;
            parse_tools(body.get("tools"), protocol, &mut prompt, &mut custom_tools)?;
            model.max_output_tokens = body
                .get("max_completion_tokens")
                .or_else(|| body.get("max_tokens"))
                .and_then(Value::as_u64);
            if let Some(effort) = body
                .get("reasoning_effort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                model.reasoning.enabled = true;
                model.reasoning.effort = Some(effort.to_owned());
            }
        }
        Protocol::Responses => {
            prompt.instructions = body
                .get("instructions")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            match body.get("input") {
                Some(Value::String(text)) => history.push(text_message(0, Role::User, text)),
                Some(input) => parse_responses_input(input, &mut prompt, &mut history)?,
                None => return Err(Error::Protocol("input is required".into())),
            }
            parse_tools(body.get("tools"), protocol, &mut prompt, &mut custom_tools)?;
            model.max_output_tokens = body.get("max_output_tokens").and_then(Value::as_u64);
            if let Some(effort) = body
                .pointer("/reasoning/effort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                model.reasoning.enabled = true;
                model.reasoning.effort = Some(effort.to_owned());
            }
        }
        Protocol::Messages => {
            prompt.instructions = text_content(body.get("system")).unwrap_or_default();
            parse_anthropic_messages(body.get("messages"), &mut prompt, &mut history)?;
            parse_tools(body.get("tools"), protocol, &mut prompt, &mut custom_tools)?;
            model.max_output_tokens = body.get("max_tokens").and_then(Value::as_u64);
            if let Some(thinking) = body.get("thinking").and_then(Value::as_object) {
                match thinking.get("type").and_then(Value::as_str) {
                    Some("enabled" | "adaptive") => {
                        model.reasoning.enabled = true;
                        if let Some(budget) = thinking.get("budget_tokens").and_then(Value::as_u64)
                        {
                            model.reasoning.budget_tokens = Some(budget);
                        }
                    }
                    Some("disabled") => {
                        model.reasoning.enabled = false;
                    }
                    _ => {}
                }
            }
            if let Some(effort) = body
                .pointer("/output_config/effort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                model.reasoning.enabled = true;
                model.reasoning.effort = Some(effort.to_owned());
            }
        }
    }
    if history.is_empty() {
        return Err(Error::Protocol(
            "at least one input message is required".into(),
        ));
    }
    Ok(ParsedRequest {
        public_model_id,
        request: ModelRequest::new(prompt, model, history),
        stream,
        custom_tools,
    })
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| Error::Protocol(format!("{field} is required")))
}

fn text_message(index: usize, role: Role, text: &str) -> ProjectedMessage {
    ProjectedMessage {
        message_id: format!("external:{index}"),
        role,
        content: ProjectedContent::Parts(vec![ContentPart::Text { text: text.into() }]),
    }
}

fn append_instruction(prompt: &mut PromptSpec, text: &str) {
    if text.is_empty() {
        return;
    }
    if !prompt.instructions.is_empty() {
        prompt.instructions.push_str("\n\n");
    }
    prompt.instructions.push_str(text);
}

fn parse_tool_arguments(raw: Option<&Value>) -> Value {
    match raw {
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                json!({})
            } else {
                serde_json::from_str(trimmed).unwrap_or_else(|_| json!({ "raw": text }))
            }
        }
        Some(Value::Null) | None => json!({}),
        Some(other) => other.clone(),
    }
}

fn parse_custom_tool_input(raw: Option<&Value>) -> Value {
    match raw {
        Some(Value::String(text)) => json!({ "input": text }),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(Value::Null) | None => json!({ "input": "" }),
        Some(other) => json!({ "input": other.to_string() }),
    }
}

fn push_assistant_tool_call(
    history: &mut Vec<ProjectedMessage>,
    index: usize,
    call_id: String,
    name: String,
    arguments: Value,
) {
    if let Some(last) = history.last_mut() {
        if last.role == Role::Assistant {
            if let ProjectedContent::Assistant { calls, .. } = &mut last.content {
                let call_index = calls.len();
                calls.push(ToolCallContent {
                    index: call_index,
                    call_id,
                    name,
                    arguments,
                });
                return;
            }
        }
    }
    history.push(ProjectedMessage {
        message_id: format!("external:{index}"),
        role: Role::Assistant,
        content: ProjectedContent::Assistant {
            text: String::new(),
            thinking: String::new(),
            replay_state: None,
            calls: vec![ToolCallContent {
                index: 0,
                call_id,
                name,
                arguments,
            }],
        },
    });
}

fn text_content(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(|part| {
                    part.as_str()
                        .or_else(|| part.get("text").and_then(Value::as_str))
                        .or_else(|| part.get("refusal").and_then(Value::as_str))
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn parse_parts(value: Option<&Value>) -> Result<Vec<ContentPart>> {
    let value = value.ok_or_else(|| Error::Protocol("message content is required".into()))?;
    if let Some(text) = value.as_str() {
        return Ok(vec![ContentPart::Text { text: text.into() }]);
    }
    let array = value
        .as_array()
        .ok_or_else(|| Error::Protocol("message content must be text or an array".into()))?;
    let mut parts = Vec::with_capacity(array.len());
    for part in array {
        let kind = part.get("type").and_then(Value::as_str).unwrap_or("text");
        match kind {
            "text" | "input_text" | "output_text" => {
                let text = part
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::Protocol("text is required".into()))?;
                parts.push(ContentPart::Text { text: text.into() });
            }
            "refusal" => {
                let text = part
                    .get("refusal")
                    .or_else(|| part.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !text.is_empty() {
                    parts.push(ContentPart::Text { text: text.into() });
                }
            }
            "thinking" | "redacted_thinking" => {}
            "image_url" | "input_image" | "image" => {
                let url = part
                    .pointer("/image_url/url")
                    .or_else(|| part.get("image_url"))
                    .or_else(|| part.pointer("/source/data"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::Protocol("image data URL is required".into()))?;
                let data_url = if url.starts_with("data:") {
                    url.to_owned()
                } else if let Some(mime) =
                    part.pointer("/source/media_type").and_then(Value::as_str)
                {
                    format!("data:{mime};base64,{url}")
                } else {
                    return Err(Error::Protocol(
                        "only base64 image data URLs are supported".into(),
                    ));
                };
                let (prefix, encoded) = data_url
                    .split_once(',')
                    .ok_or_else(|| Error::Protocol("invalid image data URL".into()))?;
                let mime_type = prefix
                    .strip_prefix("data:")
                    .and_then(|prefix| prefix.strip_suffix(";base64"))
                    .ok_or_else(|| Error::Protocol("invalid image data URL".into()))?;
                let data = base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map_err(|_| Error::Protocol("invalid base64 image".into()))?;
                parts.push(ContentPart::Image {
                    mime_type: mime_type.into(),
                    data,
                });
            }
            _ => return Err(Error::Protocol(format!("unsupported content type: {kind}"))),
        }
    }
    Ok(parts)
}

fn parse_chat_messages(
    value: Option<&Value>,
    prompt: &mut PromptSpec,
    history: &mut Vec<ProjectedMessage>,
) -> Result<()> {
    let messages = value
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Protocol("messages must be an array".into()))?;
    for (index, message) in messages.iter().enumerate() {
        let role = required_string(message, "role")?;
        match role {
            "system" | "developer" => {
                let text = text_content(message.get("content"))
                    .ok_or_else(|| Error::Protocol("system content must be text".into()))?;
                if history.is_empty() {
                    append_instruction(prompt, &text);
                } else if !text.is_empty() {
                    history.push(text_message(index, Role::User, &text));
                }
            }
            "user" => history.push(ProjectedMessage {
                message_id: format!("external:{index}"),
                role: Role::User,
                content: ProjectedContent::Parts(parse_parts(message.get("content"))?),
            }),
            "assistant" => {
                let text = text_content(message.get("content")).unwrap_or_default();
                let calls = message
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .map(|calls| {
                        calls
                            .iter()
                            .enumerate()
                            .map(|(index, call)| {
                                let function = call.get("function").ok_or_else(|| {
                                    Error::Protocol("tool function is required".into())
                                })?;
                                Ok(ToolCallContent {
                                    index,
                                    call_id: required_string(call, "id")?.into(),
                                    name: required_string(function, "name")?.into(),
                                    arguments: parse_tool_arguments(function.get("arguments")),
                                })
                            })
                            .collect::<Result<Vec<_>>>()
                    })
                    .transpose()?
                    .unwrap_or_default();
                history.push(ProjectedMessage {
                    message_id: format!("external:{index}"),
                    role: Role::Assistant,
                    content: ProjectedContent::Assistant {
                        text,
                        thinking: String::new(),
                        replay_state: None,
                        calls,
                    },
                });
            }
            "tool" => history.push(ProjectedMessage {
                message_id: format!("external:{index}"),
                role: Role::Tool,
                content: ProjectedContent::ToolResult(ToolResultContent {
                    call_id: required_string(message, "tool_call_id")?.into(),
                    name: message
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| {
                            tool_name(
                                history,
                                message
                                    .get("tool_call_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default(),
                            )
                        })
                        .unwrap_or_else(|| "tool".into()),
                    content: text_content(message.get("content")).unwrap_or_default(),
                    is_error: false,
                    image: None,
                    provider_parts: Vec::new(),
                }),
            }),
            _ => return Err(Error::Protocol(format!("unsupported role: {role}"))),
        }
    }
    Ok(())
}

fn parse_responses_input(
    value: &Value,
    prompt: &mut PromptSpec,
    history: &mut Vec<ProjectedMessage>,
) -> Result<()> {
    let items = value
        .as_array()
        .ok_or_else(|| Error::Protocol("input must be text or an array".into()))?;
    for (index, item) in items.iter().enumerate() {
        match item.get("type").and_then(Value::as_str) {
            Some("function_call_output") | Some("custom_tool_call_output") => {
                let call_id = required_string(item, "call_id")?;
                history.push(ProjectedMessage {
                    message_id: format!("external:{index}"),
                    role: Role::Tool,
                    content: ProjectedContent::ToolResult(ToolResultContent {
                        call_id: call_id.into(),
                        name: tool_name(history, call_id).unwrap_or_else(|| "tool".into()),
                        content: text_content(item.get("output")).unwrap_or_default(),
                        is_error: false,
                        image: None,
                        provider_parts: Vec::new(),
                    }),
                });
            }
            Some("function_call") => push_assistant_tool_call(
                history,
                index,
                required_string(item, "call_id")?.into(),
                required_string(item, "name")?.into(),
                parse_tool_arguments(item.get("arguments")),
            ),
            Some("custom_tool_call") => push_assistant_tool_call(
                history,
                index,
                required_string(item, "call_id")?.into(),
                required_string(item, "name")?.into(),
                parse_custom_tool_input(item.get("input")),
            ),
            // Non-message provider items emitted by Codex / OpenAI Responses (reasoning
            // traces, compaction markers, built-in server calls) cannot be replayed
            // verbatim to other providers and should be skipped safely.
            Some(
                "reasoning"
                | "web_search_call"
                | "compaction"
                | "item_reference"
                | "mcp_list_tools"
                | "mcp_approval_request"
                | "mcp_approval_response"
                | "image_generation_call"
                | "code_interpreter_call"
                | "file_search_call"
                | "computer_call"
                | "computer_call_output",
            ) => {}
            Some("message") | None => {
                let role = item.get("role").and_then(Value::as_str).unwrap_or("user");
                match role {
                    "system" | "developer" => {
                        let text = text_content(item.get("content")).unwrap_or_default();
                        if history.is_empty() {
                            append_instruction(prompt, &text);
                        } else if !text.is_empty() {
                            history.push(text_message(index, Role::User, &text));
                        }
                    }
                    "user" => {
                        let parts = parse_parts(item.get("content"))?;
                        if !parts.is_empty() {
                            history.push(ProjectedMessage {
                                message_id: format!("external:{index}"),
                                role: Role::User,
                                content: ProjectedContent::Parts(parts),
                            });
                        }
                    }
                    "assistant" => {
                        let parts = parse_parts(item.get("content"))?;
                        let all_text = parts
                            .iter()
                            .all(|part| matches!(part, ContentPart::Text { .. }));
                        if all_text {
                            let text = parts
                                .into_iter()
                                .filter_map(|part| match part {
                                    ContentPart::Text { text } => Some(text),
                                    ContentPart::Image { .. } => None,
                                })
                                .collect::<Vec<_>>()
                                .join("");
                            if !text.is_empty() {
                                history.push(ProjectedMessage {
                                    message_id: format!("external:{index}"),
                                    role: Role::Assistant,
                                    content: ProjectedContent::Assistant {
                                        text,
                                        thinking: String::new(),
                                        replay_state: None,
                                        calls: Vec::new(),
                                    },
                                });
                            }
                        } else {
                            history.push(ProjectedMessage {
                                message_id: format!("external:{index}"),
                                role: Role::Assistant,
                                content: ProjectedContent::Parts(parts),
                            });
                        }
                    }
                    _ => return Err(Error::Protocol(format!("unsupported role: {role}"))),
                }
            }
            Some(other) => {
                return Err(Error::Protocol(format!(
                    "unsupported input item type: {other}"
                )));
            }
        }
    }
    Ok(())
}

fn parse_anthropic_messages(
    value: Option<&Value>,
    prompt: &mut PromptSpec,
    history: &mut Vec<ProjectedMessage>,
) -> Result<()> {
    let messages = value
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Protocol("messages must be an array".into()))?;
    for (index, message) in messages.iter().enumerate() {
        let role = required_string(message, "role")?;
        if matches!(role, "system" | "developer") {
            let text = text_content(message.get("content")).unwrap_or_default();
            if history.is_empty() {
                append_instruction(prompt, &text);
            } else if !text.is_empty() {
                history.push(text_message(index, Role::User, &text));
            }
            continue;
        }
        let content = message
            .get("content")
            .ok_or_else(|| Error::Protocol("content is required".into()))?;
        if let Some(blocks) = content.as_array() {
            let mut text_parts = Vec::new();
            let mut thinking = String::new();
            let mut calls = Vec::new();
            for (block_index, block) in blocks.iter().enumerate() {
                match block.get("type").and_then(Value::as_str) {
                    Some("thinking") => {
                        if let Some(thought) = block.get("thinking").and_then(Value::as_str) {
                            if !thinking.is_empty() && !thought.is_empty() {
                                thinking.push('\n');
                            }
                            thinking.push_str(thought);
                        }
                    }
                    Some(
                        "redacted_thinking"
                        | "server_tool_use"
                        | "web_search_tool_result"
                        | "document"
                        | "mcp_tool_use"
                        | "mcp_tool_result"
                        | "container_upload"
                        | "code_execution_tool_result"
                        | "web_fetch_tool_result"
                        | "bash_code_execution_tool_result"
                        | "text_editor_code_execution_tool_result",
                    ) => {}
                    Some("tool_use") => calls.push(ToolCallContent {
                        index: calls.len(),
                        call_id: required_string(block, "id")?.into(),
                        name: required_string(block, "name")?.into(),
                        arguments: block
                            .get("input")
                            .cloned()
                            .unwrap_or(Value::Object(Default::default())),
                    }),
                    Some("tool_result") => {
                        if role != "user" {
                            return Err(Error::Protocol(
                                "tool_result must be in a user message".into(),
                            ));
                        }
                        if !text_parts.is_empty() {
                            history.push(ProjectedMessage {
                                message_id: format!("external:{index}:{block_index}:text"),
                                role: Role::User,
                                content: ProjectedContent::Parts(std::mem::take(&mut text_parts)),
                            });
                        }
                        let call_id = required_string(block, "tool_use_id")?;
                        history.push(ProjectedMessage {
                            message_id: format!("external:{index}:{block_index}:tool"),
                            role: Role::Tool,
                            content: ProjectedContent::ToolResult(ToolResultContent {
                                call_id: call_id.into(),
                                name: tool_name(history, call_id).unwrap_or_else(|| "tool".into()),
                                content: text_content(block.get("content")).unwrap_or_default(),
                                is_error: block
                                    .get("is_error")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                                image: None,
                                provider_parts: Vec::new(),
                            }),
                        });
                    }
                    Some(
                        "text" | "input_text" | "output_text" | "refusal" | "image" | "image_url"
                        | "input_image",
                    )
                    | None => {
                        text_parts.extend(parse_parts(Some(&Value::Array(vec![block.clone()])))?)
                    }
                    // Future Anthropic / Claude Desktop content blocks: extract fallback text if present,
                    // otherwise skip cleanly instead of rejecting the entire turn with 400.
                    Some(_) => {
                        if let Some(text) = block
                            .get("text")
                            .and_then(Value::as_str)
                            .filter(|text| !text.is_empty())
                        {
                            text_parts.push(ContentPart::Text { text: text.into() });
                        }
                    }
                }
            }
            if role == "assistant" {
                let text = text_parts
                    .iter()
                    .filter_map(|part| {
                        if let ContentPart::Text { text } = part {
                            Some(text.as_str())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("");
                history.push(ProjectedMessage {
                    message_id: format!("external:{index}"),
                    role: Role::Assistant,
                    content: ProjectedContent::Assistant {
                        text,
                        thinking,
                        replay_state: None,
                        calls,
                    },
                });
            } else if !text_parts.is_empty() {
                history.push(ProjectedMessage {
                    message_id: format!("external:{index}"),
                    role: Role::User,
                    content: ProjectedContent::Parts(text_parts),
                });
            }
        } else {
            let role = match role {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => return Err(Error::Protocol(format!("unsupported role: {role}"))),
            };
            history.push(ProjectedMessage {
                message_id: format!("external:{index}"),
                role,
                content: ProjectedContent::Parts(parse_parts(Some(content))?),
            });
        }
    }
    Ok(())
}

fn parse_tools(
    value: Option<&Value>,
    protocol: Protocol,
    prompt: &mut PromptSpec,
    custom_tools: &mut HashSet<String>,
) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    let tools = value
        .as_array()
        .ok_or_else(|| Error::Protocol("tools must be an array".into()))?;
    for tool in tools {
        let tool_type = tool.get("type").and_then(Value::as_str).unwrap_or_default();
        let function = if matches!(protocol, Protocol::Chat) {
            tool.get("function").unwrap_or(tool)
        } else {
            tool
        };
        let Some(name) = function
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
        else {
            // Built-in server tools (e.g. `web_search`, `web_search_preview`,
            // `local_shell`, `code_interpreter`) carry only a `type` field.
            if !tool_type.is_empty() && tool_type != "function" && tool_type != "custom" {
                continue;
            }
            return Err(Error::Protocol("name is required".into()));
        };
        // Anthropic built-in server tools (e.g. `web_search_20250305`, `computer_20250124`,
        // `text_editor_*`, `bash_*`) carry a versioned `type` without `input_schema` and
        // cannot be translated to generic OpenAI/Gemini function tools.
        if matches!(protocol, Protocol::Messages)
            && !tool_type.is_empty()
            && tool_type != "custom"
            && tool_type != "function"
            && function.get("input_schema").is_none()
            && function.get("parameters").is_none()
        {
            continue;
        }
        let is_custom = matches!(protocol, Protocol::Responses) && tool_type == "custom";
        if is_custom {
            custom_tools.insert(name.to_owned());
        }
        let parameters = function
            .get("parameters")
            .or_else(|| function.get("input_schema"))
            .cloned()
            .unwrap_or_else(|| {
                if is_custom {
                    json!({
                        "type": "object",
                        "properties": {
                            "input": { "type": "string" }
                        },
                        "required": ["input"]
                    })
                } else {
                    json!({"type":"object","properties":{}})
                }
            });
        prompt.tools.push(ToolDefinition {
            name: name.into(),
            description: function
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            parameters,
        });
    }
    Ok(())
}

fn tool_name(history: &[ProjectedMessage], call_id: &str) -> Option<String> {
    history
        .iter()
        .rev()
        .find_map(|message| match &message.content {
            ProjectedContent::Assistant { calls, .. } => calls
                .iter()
                .find(|call| call.call_id == call_id)
                .map(|call| call.name.clone()),
            _ => None,
        })
}
