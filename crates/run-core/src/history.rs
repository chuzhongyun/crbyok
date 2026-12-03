//! Applies checkpoint message deltas to one in-memory provider projection.
use crate::{
    project_messages, CanonicalMessage, ContentPart, MessageContent, ProjectedContent,
    ProjectedMessage, Role,
};

/// The committed history of one Run generation, projected in memory.
///
/// Appends are applied to the existing projection instead of reloading and
/// re-projecting the whole checkpoint. The suffix fast path is only valid when
/// the additions cannot merge with the last projected message: tool-round
/// parts and results do merge, so those fall back to a full reprojection of the
/// canonical history. Everything else extends the projection untouched.
#[derive(Clone, Debug)]
pub struct ProjectedHistory {
    messages: Vec<CanonicalMessage>,
    projected: Vec<ProjectedMessage>,
}

impl ProjectedHistory {
    pub fn new(messages: Vec<CanonicalMessage>) -> crate::Result<Self> {
        let projected = project_messages(&messages)?;
        Ok(Self {
            messages,
            projected,
        })
    }

    pub fn from_projected(
        messages: Vec<CanonicalMessage>,
        projected: Vec<ProjectedMessage>,
    ) -> Self {
        Self {
            messages,
            projected,
        }
    }

    pub fn messages(&self) -> &[CanonicalMessage] {
        &self.messages
    }

    pub fn projected(&self) -> &[ProjectedMessage] {
        &self.projected
    }

    pub fn projected_owned(&self) -> Vec<ProjectedMessage> {
        self.projected.clone()
    }

    /// Applies additions that extend the current history by one checkpoint.
    pub fn append(&mut self, additions: &[CanonicalMessage]) -> crate::Result<()> {
        if additions.is_empty() {
            return Ok(());
        }
        let merges = self.merges_with_tail(additions);
        self.messages.extend_from_slice(additions);
        if merges {
            self.projected = project_messages(&self.messages)?;
        } else {
            self.projected.extend(project_messages(additions)?);
        }
        Ok(())
    }

    /// Replaces the whole history, as compaction does.
    pub fn replace(&mut self, messages: &[CanonicalMessage]) -> crate::Result<()> {
        self.messages.clear();
        self.messages.extend_from_slice(messages);
        self.projected = project_messages(&self.messages)?;
        Ok(())
    }

    fn merges_with_tail(&self, additions: &[CanonicalMessage]) -> bool {
        let Some(first) = additions.first() else {
            return false;
        };
        if matches!(first.content, MessageContent::ToolResult(_)) {
            return true;
        }
        let MessageContent::Assistant {
            tool_round_id: Some(new_round),
            ..
        } = &first.content
        else {
            return false;
        };
        self.messages
            .last()
            .is_some_and(|last| match &last.content {
                MessageContent::Assistant {
                    tool_round_id: Some(tail_round),
                    ..
                } => tail_round == new_round,
                MessageContent::ToolResult(_) => true,
                _ => false,
            })
    }
}

/// Appends a transient user message when the history ends with the assistant.
///
/// Providers read an assistant-terminated history as a prefill request, and
/// Anthropic refuses it outright: "This model does not support assistant
/// message prefill. The conversation must end with a user message." The
/// appended message is provider-visible only; it is never persisted, so the
/// committed checkpoint stays an exact prefix of the next turn.
pub fn user_terminated(
    mut history: Vec<ProjectedMessage>,
    message_id: &str,
    text: &str,
) -> Vec<ProjectedMessage> {
    if history
        .last()
        .is_none_or(|message| message.role != Role::Assistant)
    {
        return history;
    }
    history.push(ProjectedMessage {
        message_id: message_id.into(),
        role: Role::User,
        content: ProjectedContent::Parts(vec![ContentPart::Text { text: text.into() }]),
    });
    history
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, ToolCallContent, ToolResultContent, ToolRoundId};

    fn message(id: &str, role: Role, content: MessageContent) -> CanonicalMessage {
        CanonicalMessage {
            message_id: id.into(),
            role,
            origin: Origin::Assistant,
            content,
            runtime_event_id: None,
        }
    }

    fn user(id: &str) -> CanonicalMessage {
        message(
            id,
            Role::User,
            MessageContent::Parts {
                parts: vec![ContentPart::Text { text: id.into() }],
            },
        )
    }

    fn assistant_call(round: &str, call: &str) -> CanonicalMessage {
        message(
            &format!("a-{call}"),
            Role::Assistant,
            MessageContent::Assistant {
                text: String::new(),
                thinking: String::new(),
                tool_round_id: Some(ToolRoundId::new(round)),
                replay_state: None,
                tool_calls: vec![ToolCallContent {
                    index: 0,
                    call_id: call.into(),
                    name: "read".into(),
                    arguments: serde_json::json!({}),
                }],
            },
        )
    }

    fn tool_result(call: &str) -> CanonicalMessage {
        message(
            &format!("t-{call}"),
            Role::Tool,
            MessageContent::ToolResult(ToolResultContent {
                call_id: call.into(),
                name: "read".into(),
                content: "ok".into(),
                is_error: false,
                image: None,
                provider_parts: Vec::new(),
            }),
        )
    }

    fn appended(
        base: &[CanonicalMessage],
        additions: &[CanonicalMessage],
    ) -> Vec<ProjectedMessage> {
        let mut history = ProjectedHistory::new(base.to_vec()).unwrap();
        history.append(additions).unwrap();
        assert_eq!(history.messages(), [base, additions].concat());
        let full = project_messages(history.messages()).unwrap();
        assert_eq!(history.projected(), full.as_slice());
        full
    }

    #[test]
    fn suffix_projection_matches_a_full_projection_for_plain_messages() {
        let projected = appended(&[user("u1")], &[user("u2")]);
        assert_eq!(projected.len(), 2);
        assert!(matches!(projected[1].content, ProjectedContent::Parts(_)));
    }

    #[test]
    fn tool_rounds_merge_across_incremental_appends() {
        let projected = appended(
            &[user("u1")],
            &[assistant_call("round-1", "call-1"), tool_result("call-1")],
        );
        assert_eq!(projected.len(), 3);
        let ProjectedContent::Assistant { calls, .. } = &projected[1].content else {
            panic!("expected the tool round assistant projection");
        };
        assert_eq!(calls.len(), 1);

        let projected = appended(
            &[
                user("u1"),
                assistant_call("round-1", "call-1"),
                tool_result("call-1"),
            ],
            &[assistant_call("round-1", "call-2"), tool_result("call-2")],
        );
        let ProjectedContent::Assistant { calls, .. } = &projected[1].content else {
            panic!("expected the merged tool round projection");
        };
        assert_eq!(calls.len(), 2);
    }

    #[test]
    fn replace_discards_the_previous_projection() {
        let mut history = ProjectedHistory::new(vec![user("u1")]).unwrap();
        history.replace(&[user("u2")]).unwrap();
        assert_eq!(history.messages(), [user("u2")]);
        assert_eq!(history.projected().len(), 1);
        assert_eq!(history.projected()[0].message_id, "u2");
    }
}
