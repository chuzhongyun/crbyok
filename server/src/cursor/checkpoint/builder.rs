//! Coordinates construction of a complete Cursor checkpoint.
use std::collections::HashSet;

use prost::Message;

use crate::{
    cursor::{
        checkpoint::{messages, PendingSteps},
        protocol::proto::agent::v1 as pb,
        services::blob_sync::BlobSynchronizer,
        transport::TransportHandle,
    },
    model::{CanonicalMessage, ToolCall, ToolDefinition, ToolRoundAssistant},
    storage::Store,
    Result,
};

use super::{derived, roots::RootFrontier, turns::TurnFrontier};

#[derive(Clone)]
pub struct CheckpointBuilder {
    pub(super) store: Store,
    pub(super) sync: BlobSynchronizer,
    pub(super) parent_tool_call_id: Option<String>,
    pub(super) initial_base: pb::ConversationStateStructure,
    pub(super) base: pb::ConversationStateStructure,
    pub(super) model: String,
    pub(super) max_context_tokens: Option<u64>,
    pub(super) instructions: String,
    pub(super) tool_definitions: Vec<ToolDefinition>,
    pub(super) allowed_tools: Vec<String>,
    pub(super) dynamic_tools: HashSet<String>,
    pub(super) turn_user: Option<pb::UserMessage>,
    pub(super) roots: Option<RootFrontier>,
    pub(super) turn: Option<TurnFrontier>,
    pub(super) turns_initialized: bool,
}

impl CheckpointBuilder {
    pub fn new(
        store: Store,
        sync: BlobSynchronizer,
        parent_tool_call_id: Option<String>,
        base: Option<pb::ConversationStateStructure>,
    ) -> Self {
        let base = base.unwrap_or_default();
        let mut initial_base = base.clone();
        initial_base.pending_tool_calls.clear();
        Self {
            store,
            sync,
            parent_tool_call_id,
            initial_base,
            base,
            model: String::new(),
            max_context_tokens: None,
            instructions: String::new(),
            tool_definitions: Vec::new(),
            allowed_tools: Vec::new(),
            dynamic_tools: HashSet::new(),
            turn_user: None,
            roots: None,
            turn: None,
            turns_initialized: false,
        }
    }

    pub fn configure(
        &mut self,
        model: String,
        max_context_tokens: Option<u64>,
        instructions: String,
        tool_definitions: Vec<ToolDefinition>,
        dynamic_tools: HashSet<String>,
        turn_user: Option<pb::UserMessage>,
    ) {
        self.model = model;
        self.max_context_tokens = max_context_tokens;
        self.instructions = instructions;
        self.allowed_tools = tool_definitions
            .iter()
            .map(|tool| tool.name.clone())
            .collect();
        self.tool_definitions = tool_definitions;
        self.dynamic_tools = dynamic_tools;
        self.turn_user = turn_user;
    }

    pub(crate) fn begin_goal(&mut self, request: &pb::AgentRunRequest, conversation: &str) {
        use crate::cursor::{goal, tools::runtime::now_ms};
        if let Some(goal) = self.turn_user.as_ref().and_then(|user| {
            goal::create(
                user,
                conversation,
                request.agent_session_id.as_deref(),
                now_ms(),
            )
        }) {
            self.base.goal_state = Some(goal);
        } else if let Some(mut goal) = goal::active(request).cloned() {
            if goal::is_continuation(request) {
                goal.continuation_count = goal.continuation_count.saturating_add(1);
            }
            goal.last_accrued_at_ms.get_or_insert_with(now_ms);
            self.base.goal_state = Some(goal);
        }
    }

    pub(crate) fn record_context_tokens(&mut self, used_tokens: Option<u64>) {
        let previous = self
            .base
            .token_details
            .as_ref()
            .map(|details| details.max_tokens as u64);
        let max_tokens = context_limit(self.max_context_tokens, previous);
        let Some(max_tokens) = max_tokens else {
            return;
        };
        let details = self.base.token_details.get_or_insert_with(Default::default);
        if let Some(used_tokens) = used_tokens {
            details.used_tokens = used_tokens.min(u32::MAX as u64) as u32;
        }
        details.max_tokens = max_tokens.min(u32::MAX as u64) as u32;
        details.prompt_context_usage_tree = None;
        details.prompt_context_usage_snapshot_blob_id = None;
    }

    pub async fn settled(
        &mut self,
        messages: &[CanonicalMessage],
        mode: i32,
        presentation: &PendingSteps,
    ) -> Result<pb::ConversationStateStructure> {
        self.build_state(messages, mode, Vec::new(), presentation)
            .await
    }

    pub async fn staged_tool_round(
        &mut self,
        stable_messages: &[CanonicalMessage],
        mode: i32,
        assistant: &ToolRoundAssistant,
        calls: &[ToolCall],
        started_at_ms: u64,
        presentation: &PendingSteps,
    ) -> Result<pb::ConversationStateStructure> {
        let pending = messages::staged_tool_round(
            assistant,
            calls,
            &self.model,
            &self.allowed_tools,
            &self.dynamic_tools,
            started_at_ms,
        )?;
        self.build_state(stable_messages, mode, vec![pending], presentation)
            .await
    }

    pub async fn staged_final(
        &mut self,
        stable_messages: &[CanonicalMessage],
        mode: i32,
        assistant: &CanonicalMessage,
        started_at_ms: u64,
        presentation: &PendingSteps,
    ) -> Result<pb::ConversationStateStructure> {
        let pending = messages::staged_final(
            assistant,
            &self.model,
            &self.allowed_tools,
            &self.dynamic_tools,
            started_at_ms,
        )?;
        self.build_state(stable_messages, mode, vec![pending], presentation)
            .await
    }

    async fn build_state(
        &mut self,
        messages: &[CanonicalMessage],
        mode: i32,
        pending_tool_calls: Vec<String>,
        presentation: &PendingSteps,
    ) -> Result<pb::ConversationStateStructure> {
        self.record_background_subagents(presentation);
        let root_ids = self.project_roots(messages).await?;
        let turn_ids = self.project_turns(mode, presentation).await?;
        let todo_ids = self.build_derived_state(messages).await?;
        self.base.todos = todo_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
        let communicate_update_states_by_parent_tool_call_id = self
            .parent_tool_call_id
            .as_ref()
            .and_then(|parent| {
                derived::update_current_step_state(messages).map(|state| (parent.clone(), state))
            })
            .into_iter()
            .collect();

        for path in &presentation.read_paths {
            if !self.base.read_paths.contains(path) {
                self.base.read_paths.push(path.clone());
            }
        }
        let mut checkpoint = self.base.clone();
        checkpoint.root_prompt_messages_json =
            root_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
        checkpoint.turns = turn_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
        checkpoint.pending_tool_calls = pending_tool_calls;
        checkpoint.mode = Some(mode);
        checkpoint.communicate_update_states_by_parent_tool_call_id =
            communicate_update_states_by_parent_tool_call_id;
        if let Some(details) = checkpoint.token_details.as_mut() {
            details.breakdown = Some(crate::cursor::services::usage::breakdown(
                details.used_tokens,
                details.max_tokens,
                details.breakdown.as_ref(),
                &self.instructions,
                &self.tool_definitions,
                &self.dynamic_tools,
                messages,
            )?);
        }
        Ok(checkpoint)
    }

    pub(crate) fn record_background_completions(
        &mut self,
        action: &pb::BackgroundTaskCompletionAction,
    ) {
        Self::record_background_completions_in(&mut self.base, action);
    }

    pub(crate) fn record_background_completions_in(
        checkpoint: &mut pb::ConversationStateStructure,
        action: &pb::BackgroundTaskCompletionAction,
    ) {
        record_background_completions(
            &mut checkpoint.subagent_runs_by_parent_tool_call_id,
            action,
            crate::cursor::tools::runtime::now_ms(),
        );
    }

    fn record_background_subagents(&mut self, presentation: &PendingSteps) {
        for step in &presentation.steps {
            if let Some(pb::conversation_step::Message::ToolCall(call)) = step.message.as_ref() {
                self.record_background_subagent(call);
            }
        }
    }

    pub(crate) fn record_background_subagent(&mut self, call: &pb::ToolCall) {
        Self::record_background_subagent_in(&mut self.base, call);
    }

    fn record_background_subagent_in(
        state: &mut pb::ConversationStateStructure,
        call: &pb::ToolCall,
    ) {
        let Some(pb::tool_call::Tool::TaskToolCall(task)) = call.tool.as_ref() else {
            return;
        };
        let (Some(args), Some(result)) = (task.args.as_ref(), task.result.as_ref()) else {
            return;
        };
        let Some(pb::task_result::Result::Success(success)) = result.result.as_ref() else {
            return;
        };
        if !success.is_background {
            return;
        }
        let Some(agent_id) = success.agent_id.as_ref().filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(tool_call_id) = call.tool_call_id.as_ref().filter(|id| !id.is_empty()) else {
            return;
        };
        let started_at_ms = call
            .started_at_ms
            .unwrap_or_else(crate::cursor::tools::runtime::now_ms);
        let last_used_timestamp_ms = call.completed_at_ms.unwrap_or(started_at_ms);
        state
            .subagent_states
            .entry(agent_id.clone())
            .and_modify(|state| state.last_used_timestamp_ms = last_used_timestamp_ms)
            .or_insert_with(|| pb::SubagentPersistedState {
                conversation_state: None,
                created_timestamp_ms: started_at_ms,
                last_used_timestamp_ms,
                subagent_type: args.subagent_type.clone(),
                model_id: args.model.clone(),
                environment: args.environment,
                cloud_subagent: None,
                first_class_bc_id: None,
                cloud_requested_environment_build_id: None,
                machine: args.machine.clone(),
            });
        if state
            .subagent_runs_by_parent_tool_call_id
            .get(tool_call_id)
            .is_some_and(|state| {
                state.subagent_id.as_ref() == Some(agent_id)
                    && terminal_subagent_status(state.status)
            })
        {
            return;
        }
        state.subagent_runs_by_parent_tool_call_id.insert(
            tool_call_id.clone(),
            pb::SubagentRunState {
                parent_tool_call_id: tool_call_id.clone(),
                subagent_id: Some(agent_id.clone()),
                environment: args.environment,
                status: pb::SubagentRunStatus::Backgrounded as i32,
                title: Some(args.description.clone()),
                detail: success.result_suffix.clone(),
                transcript_path: success.transcript_path.clone(),
                output_path: None,
                completed_timestamp_ms: None,
                completion_reason: None,
            },
        );
    }

    pub async fn publish(
        &self,
        handle: &TransportHandle,
        checkpoint: &pb::ConversationStateStructure,
    ) -> Result<()> {
        tracing::debug!(
            request_id = self.sync.request_id(),
            stable_roots = checkpoint.root_prompt_messages_json.len(),
            pending_assistants = checkpoint.pending_tool_calls.len(),
            "publishing Cursor checkpoint"
        );
        let result = handle.emit(&pb::AgentServerMessage {
            ttft_breakdown: None,
            message: Some(
                pb::agent_server_message::Message::ConversationCheckpointUpdate(checkpoint.clone()),
            ),
        });
        if let Some(trace) = handle.trace() {
            trace.artifact(
                "checkpoint",
                "byok_server",
                &checkpoint.encode_to_vec(),
                serde_json::json!({
                    "root_message_count": checkpoint.root_prompt_messages_json.len(),
                    "turn_count": checkpoint.turns.len(),
                    "pending_tool_call_count": checkpoint.pending_tool_calls.len(),
                    "emit_status": if result.is_ok() { "sent" } else { "error" },
                }),
            );
        }
        result
    }
}

fn record_background_completions(
    states: &mut std::collections::HashMap<String, pb::SubagentRunState>,
    action: &pb::BackgroundTaskCompletionAction,
    completed_at_ms: u64,
) {
    for completion in &action.completions {
        let Ok(kind) = pb::BackgroundTaskKind::try_from(completion.kind) else {
            continue;
        };
        let Ok(reason) = pb::BackgroundTaskCompletionReason::try_from(completion.reason) else {
            continue;
        };
        if kind != pb::BackgroundTaskKind::Subagent
            || reason != pb::BackgroundTaskCompletionReason::TaskFinished
        {
            continue;
        }
        let completion_agent_id = completion
            .subagent_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .or((!completion.task_id.is_empty()).then_some(completion.task_id.as_str()));
        let state = if let Some(tool_call_id) = completion
            .tool_call_id
            .as_deref()
            .filter(|id| !id.is_empty())
        {
            let Some(state) = states.get_mut(tool_call_id) else {
                continue;
            };
            if terminal_subagent_status(state.status)
                || state.subagent_id.as_deref() != completion_agent_id
            {
                continue;
            }
            state
        } else {
            let Some(agent_id) = completion_agent_id else {
                continue;
            };
            let mut matched_key = None;
            let mut multiple = false;
            for (key, candidate) in states.iter() {
                if !terminal_subagent_status(candidate.status)
                    && candidate.subagent_id.as_deref() == Some(agent_id)
                {
                    if matched_key.is_some() {
                        multiple = true;
                        break;
                    }
                    matched_key = Some(key.clone());
                }
            }
            if multiple {
                continue;
            }
            let Some(key) = matched_key else {
                continue;
            };
            states.get_mut(&key).expect("matched key exists")
        };
        let status = match pb::BackgroundTaskStatus::try_from(completion.status) {
            Ok(pb::BackgroundTaskStatus::Success) => pb::SubagentRunStatus::Success,
            Ok(pb::BackgroundTaskStatus::Error) => pb::SubagentRunStatus::Error,
            Ok(pb::BackgroundTaskStatus::Aborted) => pb::SubagentRunStatus::Aborted,
            Ok(pb::BackgroundTaskStatus::Unspecified) | Err(_) => continue,
        };
        state.status = status as i32;
        state.detail = completion.detail.clone();
        state.output_path = completion.output_path.clone();
        state.completed_timestamp_ms = Some(completed_at_ms);
        state.completion_reason = Some(completion.reason);
    }
}

fn terminal_subagent_status(status: i32) -> bool {
    matches!(
        pb::SubagentRunStatus::try_from(status),
        Ok(pb::SubagentRunStatus::Success
            | pb::SubagentRunStatus::Error
            | pb::SubagentRunStatus::Aborted)
    )
}

fn context_limit(selected: Option<u64>, previous: Option<u64>) -> Option<u64> {
    selected.or(previous.filter(|tokens| *tokens != 0))
}

#[cfg(test)]
mod background_completion_tests {
    use super::*;

    fn background_state() -> pb::SubagentRunState {
        pb::SubagentRunState {
            parent_tool_call_id: "tool-call-1".into(),
            subagent_id: Some("agent-1".into()),
            status: pb::SubagentRunStatus::Backgrounded as i32,
            ..Default::default()
        }
    }

    fn completion(
        status: pb::BackgroundTaskStatus,
        reason: pb::BackgroundTaskCompletionReason,
    ) -> pb::BackgroundTaskCompletionAction {
        pb::BackgroundTaskCompletionAction {
            completions: vec![pb::BackgroundTaskCompletion {
                task_id: "task-1".into(),
                kind: pb::BackgroundTaskKind::Subagent as i32,
                status: status as i32,
                title: "Explore the code".into(),
                detail: Some("Finished".into()),
                output_path: Some("/tmp/result.md".into()),
                reason: reason as i32,
                subagent_id: Some("agent-1".into()),
                tool_call_id: Some("tool-call-1".into()),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn finished_subagent_status_is_written_to_the_checkpoint() {
        let mut states =
            std::collections::HashMap::from([("tool-call-1".to_string(), background_state())]);
        record_background_completions(
            &mut states,
            &completion(
                pb::BackgroundTaskStatus::Success,
                pb::BackgroundTaskCompletionReason::TaskFinished,
            ),
            1234,
        );
        let state = &states["tool-call-1"];
        assert_eq!(state.status, pb::SubagentRunStatus::Success as i32);
        assert_eq!(state.completed_timestamp_ms, Some(1234));
        assert_eq!(state.detail.as_deref(), Some("Finished"));
        assert_eq!(state.output_path.as_deref(), Some("/tmp/result.md"));
    }

    #[test]
    fn progress_updates_and_non_subagent_completions_do_not_close_background_runs() {
        let mut states =
            std::collections::HashMap::from([("tool-call-1".to_string(), background_state())]);
        record_background_completions(
            &mut states,
            &completion(
                pb::BackgroundTaskStatus::Success,
                pb::BackgroundTaskCompletionReason::TaskProgress,
            ),
            1234,
        );
        assert_eq!(
            states["tool-call-1"].status,
            pb::SubagentRunStatus::Backgrounded as i32
        );
        assert_eq!(states["tool-call-1"].completed_timestamp_ms, None);
    }

    #[test]
    fn replayed_task_results_and_notifications_preserve_terminal_statuses() {
        let call = pb::ToolCall {
            tool_call_id: Some("tool-call-1".into()),
            tool: Some(pb::tool_call::Tool::TaskToolCall(pb::TaskToolCall {
                args: Some(pb::TaskArgs::default()),
                result: Some(pb::TaskResult {
                    result: Some(pb::task_result::Result::Success(pb::TaskSuccess {
                        agent_id: Some("agent-1".into()),
                        is_background: true,
                        ..Default::default()
                    })),
                }),
                ..Default::default()
            })),
            ..Default::default()
        };
        for status in [
            pb::BackgroundTaskStatus::Success,
            pb::BackgroundTaskStatus::Error,
            pb::BackgroundTaskStatus::Aborted,
        ] {
            let mut checkpoint = pb::ConversationStateStructure::default();
            CheckpointBuilder::record_background_subagent_in(&mut checkpoint, &call);
            record_background_completions(
                &mut checkpoint.subagent_runs_by_parent_tool_call_id,
                &completion(status, pb::BackgroundTaskCompletionReason::TaskFinished),
                1234,
            );
            let terminal = checkpoint.subagent_runs_by_parent_tool_call_id["tool-call-1"].clone();
            CheckpointBuilder::record_background_subagent_in(&mut checkpoint, &call);
            record_background_completions(
                &mut checkpoint.subagent_runs_by_parent_tool_call_id,
                &completion(
                    pb::BackgroundTaskStatus::Error,
                    pb::BackgroundTaskCompletionReason::TaskFinished,
                ),
                5678,
            );
            assert_eq!(
                checkpoint.subagent_runs_by_parent_tool_call_id["tool-call-1"],
                terminal
            );
        }
    }

    #[test]
    fn completion_must_match_the_parent_tool_call_and_subagent() {
        let mut states =
            std::collections::HashMap::from([("tool-call-1".to_string(), background_state())]);
        let mut action = completion(
            pb::BackgroundTaskStatus::Error,
            pb::BackgroundTaskCompletionReason::TaskFinished,
        );
        action.completions[0].subagent_id = Some("different-agent".into());
        record_background_completions(&mut states, &action, 1234);
        assert_eq!(
            states["tool-call-1"].status,
            pb::SubagentRunStatus::Backgrounded as i32
        );
    }

    #[test]
    fn missing_subagent_id_falls_back_to_task_id_and_optional_tool_call_id() {
        for (subagent_id, tool_call_id) in [
            (None, Some("tool-call-1")),
            (Some(""), Some("tool-call-1")),
            (None, None),
        ] {
            let mut states =
                std::collections::HashMap::from([("tool-call-1".to_string(), background_state())]);
            let mut action = completion(
                pb::BackgroundTaskStatus::Success,
                pb::BackgroundTaskCompletionReason::TaskFinished,
            );
            action.completions[0].task_id = "agent-1".into();
            action.completions[0].subagent_id = subagent_id.map(str::to_owned);
            action.completions[0].tool_call_id = tool_call_id.map(str::to_owned);
            record_background_completions(&mut states, &action, 1234);
            assert_eq!(
                states["tool-call-1"].status,
                pb::SubagentRunStatus::Success as i32
            );
            assert_eq!(states["tool-call-1"].completed_timestamp_ms, Some(1234));
        }
    }

    #[test]
    fn missing_tool_call_id_skips_ambiguous_subagent_matches() {
        let mut second = background_state();
        second.parent_tool_call_id = "tool-call-2".into();
        let mut states = std::collections::HashMap::from([
            ("tool-call-1".to_string(), background_state()),
            ("tool-call-2".to_string(), second),
        ]);
        let mut action = completion(
            pb::BackgroundTaskStatus::Success,
            pb::BackgroundTaskCompletionReason::TaskFinished,
        );
        action.completions[0].task_id = "agent-1".into();
        action.completions[0].subagent_id = None;
        action.completions[0].tool_call_id = None;
        record_background_completions(&mut states, &action, 1234);
        assert_eq!(
            states["tool-call-1"].status,
            pb::SubagentRunStatus::Backgrounded as i32
        );
        assert_eq!(
            states["tool-call-2"].status,
            pb::SubagentRunStatus::Backgrounded as i32
        );
    }
}
