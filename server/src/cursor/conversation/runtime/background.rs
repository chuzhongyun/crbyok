//! Tracks background task completions that must wake a Run.
//!
//! A completion can arrive while a Run is live or after its turn ended. The
//! actor delivers at most one batch at a time and keeps the rest queued, so a
//! rejected delivery cannot lose a completion that arrived concurrently. The
//! `seen` set makes retries idempotent using the completion's typed identity.

use std::collections::HashSet;

use crate::cursor::protocol::proto::agent::v1 as pb;

#[derive(Default)]
pub(super) struct BackgroundWakes {
    pub(super) pending: Vec<pb::BackgroundTaskCompletion>,
    seen: HashSet<(i32, String, String)>,
    pub(super) in_flight: Option<BackgroundDelivery>,
    pub(super) next_delivery: u64,
    pub(super) unavailable_generation: Option<u64>,
}

pub(super) struct BackgroundDelivery {
    pub(super) id: u64,
    pub(super) generation: u64,
    pub(super) completions: Vec<pb::BackgroundTaskCompletion>,
}

impl BackgroundWakes {
    pub(super) fn push(&mut self, action: pb::BackgroundTaskCompletionAction) {
        for completion in action.completions {
            if self.remember(&completion) {
                self.pending.push(completion);
            }
        }
    }

    pub(super) fn remember(&mut self, completion: &pb::BackgroundTaskCompletion) -> bool {
        completion.reason == pb::BackgroundTaskCompletionReason::TaskFinished as i32
            && self.seen.insert((
                completion.kind,
                completion
                    .subagent_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .unwrap_or(&completion.task_id)
                    .to_owned(),
                completion.tool_call_id.clone().unwrap_or_default(),
            ))
    }

    pub(super) fn delivered(&mut self, generation: u64, delivery: u64, accepted: bool) {
        if !self
            .in_flight
            .as_ref()
            .is_some_and(|pending| pending.generation == generation && pending.id == delivery)
        {
            return;
        }
        let pending = self.in_flight.take().expect("delivery checked above");
        if !accepted {
            let mut completions = pending.completions;
            completions.append(&mut self.pending);
            self.pending = completions;
            self.unavailable_generation = Some(generation);
        }
    }
}

#[cfg(test)]
mod background_wake_tests {
    use super::super::generation::request_with_background_completions;
    use super::*;

    fn completion(task_id: &str, tool_call_id: &str) -> pb::BackgroundTaskCompletion {
        pb::BackgroundTaskCompletion {
            task_id: task_id.into(),
            kind: pb::BackgroundTaskKind::Subagent as i32,
            status: pb::BackgroundTaskStatus::Success as i32,
            title: task_id.into(),
            reason: pb::BackgroundTaskCompletionReason::TaskFinished as i32,
            subagent_id: Some(format!("agent-{task_id}")),
            tool_call_id: Some(tool_call_id.into()),
            ..Default::default()
        }
    }

    #[test]
    fn continuations_only_include_new_completions() {
        let first = completion("first", "tool-1");
        let mut previous = pb::AgentRunRequest {
            conversation_id: Some("conversation-1".into()),
            conversation_state: Some(pb::ConversationStateStructure {
                mode: Some(pb::AgentMode::Agent as i32),
                ..Default::default()
            }),
            action: Some(pb::ConversationAction {
                action: Some(
                    pb::conversation_action::Action::BackgroundTaskCompletionAction(
                        pb::BackgroundTaskCompletionAction {
                            completions: vec![first.clone()],
                        },
                    ),
                ),
                ..Default::default()
            }),
            ..Default::default()
        };
        previous.pre_fetched_blobs.push(Default::default());

        let request = request_with_background_completions(
            &previous,
            vec![
                completion("second", "tool-2"),
                completion("third", "tool-3"),
            ],
        );
        let Some(pb::conversation_action::Action::BackgroundTaskCompletionAction(action)) = request
            .action
            .as_ref()
            .and_then(|action| action.action.as_ref())
        else {
            panic!("completion action expected");
        };
        assert_eq!(
            action
                .completions
                .iter()
                .map(|completion| completion.task_id.as_str())
                .collect::<Vec<_>>(),
            ["second", "third"]
        );
        assert!(request.conversation_state.is_some());
        assert!(request.pre_fetched_blobs.is_empty());
        assert_eq!(request.conversation_id.as_deref(), Some("conversation-1"));
    }

    #[test]
    fn failed_delivery_preserves_concurrent_wakes_and_ignores_stale_acknowledgments() {
        let first = completion("first", "tool-1");
        let second = completion("second", "tool-2");
        let mut wakes = BackgroundWakes {
            in_flight: Some(BackgroundDelivery {
                id: 3,
                generation: 7,
                completions: vec![first.clone()],
            }),
            pending: vec![second.clone()],
            ..Default::default()
        };
        wakes.delivered(6, 3, true);
        assert!(wakes.in_flight.is_some());
        wakes.delivered(7, 3, false);
        assert!(wakes.in_flight.is_none());
        assert_eq!(wakes.pending, [first, second]);
        assert_eq!(wakes.unavailable_generation, Some(7));
    }

    #[test]
    fn empty_and_missing_subagent_ids_deduplicate_by_task_id() {
        let mut wakes = BackgroundWakes::default();
        let mut first_empty = completion("task-a", "tool-1");
        first_empty.subagent_id = Some(String::new());
        let mut first_none = completion("task-a", "tool-1");
        first_none.subagent_id = None;
        let mut second_empty = completion("task-b", "tool-1");
        second_empty.subagent_id = Some(String::new());

        assert!(wakes.remember(&first_empty));
        assert!(!wakes.remember(&first_none));
        assert!(wakes.remember(&second_empty));
    }
}
