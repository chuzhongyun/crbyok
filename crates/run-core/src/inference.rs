//! Defines provider-independent model requests and streaming responses.
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{ModelSpec, ProjectedContent, ProjectedMessage, ToolDefinition};

const PROVIDER_TOOL_CALL_ID_MAX_CHARS: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PromptSpec {
    pub instructions: String,
    pub tools: Vec<ToolDefinition>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelRequest {
    pub prompt: PromptSpec,
    pub model: ModelSpec,
    /// Shared, immutable provider history.
    ///
    /// Retries, routing changes, and external API fan-out hand the same
    /// snapshot to more than one provider stream. `Arc` keeps that from
    /// copying the whole conversation for every attempt.
    pub history: Arc<[ProjectedMessage]>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelInvocation {
    pub call_id: String,
    pub run_id: String,
    pub conversation_id: String,
    pub provider_call_index: u64,
    /// Shared request snapshot. Only the per-attempt `call_id` differs between
    /// retries; routing replaces `model` without touching `history`.
    pub request: Arc<ModelRequest>,
}

impl ModelRequest {
    pub fn new(
        prompt: PromptSpec,
        model: ModelSpec,
        history: impl Into<Arc<[ProjectedMessage]>>,
    ) -> Self {
        Self {
            prompt,
            model,
            history: history.into(),
        }
    }

    pub fn with_model(&self, model: ModelSpec) -> Self {
        Self {
            prompt: self.prompt.clone(),
            model,
            history: self.history.clone(),
        }
    }
}

impl ModelInvocation {
    pub fn with_model(&self, model: ModelSpec) -> Self {
        Self {
            call_id: self.call_id.clone(),
            run_id: self.run_id.clone(),
            conversation_id: self.conversation_id.clone(),
            provider_call_index: self.provider_call_index,
            request: Arc::new(self.request.with_model(model)),
        }
    }
}

/// True when any tool call id would be truncated for a provider request.
///
/// Normalization is provider-visible only: checkpoints keep the original ids.
/// Keeping the check cheap lets the provider wrapper skip cloning the shared
/// history for the common case where every id already fits.
pub fn provider_tool_call_ids_need_normalization(history: &[ProjectedMessage]) -> bool {
    history.iter().any(|message| match &message.content {
        ProjectedContent::Assistant { calls, .. } => {
            calls.iter().any(|call| exceeds_limit(&call.call_id))
        }
        ProjectedContent::ToolResult(result) => exceeds_limit(&result.call_id),
        ProjectedContent::Parts(_) => false,
    })
}

pub fn normalize_provider_tool_call_ids(history: &mut [ProjectedMessage]) {
    for message in history {
        match &mut message.content {
            ProjectedContent::Assistant { calls, .. } => {
                for call in calls {
                    truncate_tool_call_id(&mut call.call_id);
                }
            }
            ProjectedContent::ToolResult(result) => {
                truncate_tool_call_id(&mut result.call_id);
            }
            ProjectedContent::Parts(_) => {}
        }
    }
}

fn exceeds_limit(call_id: &str) -> bool {
    call_id
        .chars()
        .nth(PROVIDER_TOOL_CALL_ID_MAX_CHARS)
        .is_some()
}

fn truncate_tool_call_id(call_id: &mut String) {
    if let Some((end, _)) = call_id.char_indices().nth(PROVIDER_TOOL_CALL_ID_MAX_CHARS) {
        call_id.truncate(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContentPart, ProjectedContent, Role, ToolCallContent, ToolResultContent};

    fn assistant(id: &str) -> ProjectedMessage {
        ProjectedMessage {
            message_id: "a".into(),
            role: Role::Assistant,
            content: ProjectedContent::Assistant {
                text: String::new(),
                thinking: String::new(),
                replay_state: None,
                calls: vec![ToolCallContent {
                    index: 0,
                    call_id: id.into(),
                    name: "read".into(),
                    arguments: serde_json::json!({}),
                }],
            },
        }
    }

    fn result(id: &str) -> ProjectedMessage {
        ProjectedMessage {
            message_id: "r".into(),
            role: Role::Tool,
            content: ProjectedContent::ToolResult(ToolResultContent {
                call_id: id.into(),
                name: "read".into(),
                content: "ok".into(),
                is_error: false,
                image: None,
                provider_parts: Vec::new(),
            }),
        }
    }

    #[test]
    fn normalization_is_skipped_for_ids_that_already_fit() {
        let history = [assistant("short"), result("short")];
        assert!(!provider_tool_call_ids_need_normalization(&history));
    }

    #[test]
    fn both_assistant_calls_and_results_trigger_normalization() {
        let long = "x".repeat(PROVIDER_TOOL_CALL_ID_MAX_CHARS + 1);
        assert!(provider_tool_call_ids_need_normalization(&[assistant(
            &long
        )]));
        assert!(provider_tool_call_ids_need_normalization(&[result(&long)]));
    }

    #[test]
    fn normalization_truncates_by_characters_not_bytes() {
        let long = "é".repeat(PROVIDER_TOOL_CALL_ID_MAX_CHARS + 3);
        let mut history = vec![assistant(&long)];
        normalize_provider_tool_call_ids(&mut history);
        let ProjectedContent::Assistant { calls, .. } = &history[0].content else {
            panic!("expected assistant projection");
        };
        assert_eq!(calls[0].call_id.chars().count(), 64);
    }

    #[test]
    fn routing_reuses_the_history_allocation() {
        let invocation = ModelInvocation {
            call_id: "call".into(),
            run_id: "run".into(),
            conversation_id: "conversation".into(),
            provider_call_index: 0,
            request: Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: "be brief".into(),
                    tools: Vec::new(),
                },
                ModelSpec::new("first-model"),
                vec![ProjectedMessage {
                    message_id: "m".into(),
                    role: Role::User,
                    content: ProjectedContent::Parts(vec![ContentPart::Text { text: "hi".into() }]),
                }],
            )),
        };
        let routed = invocation.with_model(ModelSpec::new("second-model"));
        assert!(Arc::ptr_eq(
            &routed.request.history,
            &invocation.request.history
        ));
        assert_eq!(routed.request.model.model_id, "second-model");
        assert_eq!(invocation.request.model.model_id, "first-model");
    }
}
