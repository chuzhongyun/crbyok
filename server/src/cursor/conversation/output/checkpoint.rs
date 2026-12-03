//! Publishes checkpoint state derived from committed messages.
//!
//! The output actor never computes history: the Run engine commits a checkpoint
//! and hands its id to `CheckpointWorker`, which publishes the blob references
//! and the Cursor conversation state. These helpers only read the state that a
//! commit or compaction produced.

use crate::cursor::protocol::proto::agent::v1 as pb;

pub(super) fn has_pending_background_subagents(state: &pb::ConversationStateStructure) -> bool {
    state
        .subagent_runs_by_parent_tool_call_id
        .values()
        .any(|run| run.status == pb::SubagentRunStatus::Backgrounded as i32)
}

pub(super) fn checkpoint_context_tokens(
    checkpoint: &pb::ConversationStateStructure,
) -> Option<u64> {
    checkpoint
        .token_details
        .as_ref()
        .map(|details| u64::from(details.used_tokens))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compacted_checkpoint_replaces_the_in_memory_context_usage() {
        let compacted = pb::ConversationStateStructure {
            token_details: Some(pb::ConversationTokenDetails {
                used_tokens: 20_000,
                ..Default::default()
            }),
            ..Default::default()
        };

        assert_eq!(checkpoint_context_tokens(&compacted), Some(20_000));
        assert_eq!(
            checkpoint_context_tokens(&pb::ConversationStateStructure::default()),
            None
        );
    }

    #[test]
    fn backgrounded_subagents_keep_the_parent_turn_open_but_finished_ones_do_not() {
        let mut checkpoint = pb::ConversationStateStructure::default();
        checkpoint.subagent_runs_by_parent_tool_call_id.insert(
            "task-call".into(),
            pb::SubagentRunState {
                status: pb::SubagentRunStatus::Backgrounded as i32,
                ..Default::default()
            },
        );
        assert!(has_pending_background_subagents(&checkpoint));

        checkpoint
            .subagent_runs_by_parent_tool_call_id
            .get_mut("task-call")
            .unwrap()
            .status = pb::SubagentRunStatus::Success as i32;
        assert!(!has_pending_background_subagents(&checkpoint));
    }
}
