//! Compiles non-interrupting runtime information into append-only Messages.
use std::collections::BTreeMap;

use crate::{cursor::protocol::proto::agent::v1 as pb, Error, Result};

pub(super) const FOLLOW_UP: &str = concat!(
    "Perform any necessary follow-up actions in response to the subagent completion above. ",
    "If no follow-up work is needed, no further action is required. ",
    "If you mention an agent or subagent in your response, link it with the `[Name](id)` ",
    "Don't use generic label such as `[agent]`, `[worker]`, or `[subagent]`. ",
    "For cloud subagents, when the agent has edited code, link to `[Review](bc-id#changes)`, ",
    "or, if you know the exact added and deleted line counts, `[Review +A −D](bc-id#changes)`, ",
    "replacing A and D with those counts. Never write A or D literally. ",
    "Use `[Try Live](bc-id#desktop)` only when the agent used computer use. ",
    "Don't repeat the same confirmation every time."
);

pub(super) const SHELL_FOLLOW_UP: &str = concat!(
    "Briefly inform the user about the task result and perform any follow-up actions (if needed). ",
    "If there's no follow-ups needed, don't explicitly say that."
);

#[derive(Debug)]
pub(super) struct Projection {
    pub context: String,
    pub turn_user: pb::UserMessage,
}

pub(super) fn project(
    action: &pb::BackgroundTaskCompletionAction,
    mode: i32,
) -> Result<Projection> {
    if action.completions.is_empty() {
        return Err(Error::Protocol(
            "background task completion action contains no completion".into(),
        ));
    }

    let mut completions = BTreeMap::new();
    let mut has_shell = false;
    let mut has_subagent = false;
    for completion in &action.completions {
        let kind = pb::BackgroundTaskKind::try_from(completion.kind).map_err(|_| {
            Error::Protocol(format!("unknown background task kind: {}", completion.kind))
        })?;
        if kind == pb::BackgroundTaskKind::Unspecified {
            return Err(Error::Protocol(format!(
                "background task completion has invalid kind: {}",
                kind.as_str_name()
            )));
        }
        let reason =
            pb::BackgroundTaskCompletionReason::try_from(completion.reason).map_err(|_| {
                Error::Protocol(format!(
                    "unknown background task completion reason: {}",
                    completion.reason
                ))
            })?;
        if reason != pb::BackgroundTaskCompletionReason::TaskFinished {
            // Progress and reparenting notifications are informational; the
            // client batches them together with the real finish notification.
            continue;
        }
        if completion.task_id.is_empty() {
            return Err(Error::Protocol(
                "background task completion requires task_id".into(),
            ));
        }
        let agent_id = match kind {
            pb::BackgroundTaskKind::Shell => {
                has_shell = true;
                None
            }
            pb::BackgroundTaskKind::Subagent => {
                has_subagent = true;
                Some(
                    completion
                        .subagent_id
                        .as_deref()
                        .filter(|id| !id.is_empty())
                        .unwrap_or(&completion.task_id),
                )
            }
            pb::BackgroundTaskKind::Unspecified => unreachable!(),
        };
        let tool_call_id = completion
            .tool_call_id
            .as_deref()
            .filter(|id| !id.is_empty());
        let task_identity = agent_id.unwrap_or(&completion.task_id);
        let identity = match tool_call_id {
            Some(tool_call_id) => format!("{}:{task_identity}:{tool_call_id}", kind.as_str_name()),
            None => format!("{}:{task_identity}", kind.as_str_name()),
        };
        let context = completion_context(completion, kind, agent_id)?;
        if completions
            .insert(identity.clone(), (completion, context))
            .is_some()
        {
            return Err(Error::Protocol(format!(
                "duplicate background task completion: {identity}"
            )));
        }
    }

    let (first, _) = completions.values().next().ok_or_else(|| {
        Error::Protocol("background task notification contains no finished task".into())
    })?;
    let text = match (has_shell, has_subagent) {
        (true, false) => SHELL_FOLLOW_UP.into(),
        (false, true) => FOLLOW_UP.into(),
        (true, true) => format!("{SHELL_FOLLOW_UP}\n\n{FOLLOW_UP}"),
        (false, false) => unreachable!(),
    };
    Ok(Projection {
        context: completions
            .values()
            .map(|(_, context)| context.as_str())
            .collect::<Vec<_>>()
            .join("\n\n"),
        turn_user: pb::UserMessage {
            text,
            message_id: format!(
                "background-completed:{}",
                completions.keys().cloned().collect::<Vec<_>>().join(":")
            ),
            mode,
            is_simulated_msg: Some(true),
            simulated_msg_reason: Some(pb::SimulatedMsgReason::BackgroundTaskCompletion as i32),
            simulated_message_metadata: Some(pb::user_message::SimulatedMessageMetadata {
                title: Some(effective_title(first).to_owned()),
                task_id: Some(first.task_id.clone()),
                ..Default::default()
            }),
            ..Default::default()
        },
    })
}

fn status(completion: &pb::BackgroundTaskCompletion) -> Result<pb::BackgroundTaskStatus> {
    let status = pb::BackgroundTaskStatus::try_from(completion.status).map_err(|_| {
        Error::Protocol(format!(
            "unknown background task status: {}",
            completion.status
        ))
    })?;
    if status == pb::BackgroundTaskStatus::Unspecified {
        return Err(Error::Protocol(
            "background task completion has unspecified status".into(),
        ));
    }
    Ok(status)
}

fn completion_context(
    completion: &pb::BackgroundTaskCompletion,
    kind: pb::BackgroundTaskKind,
    agent_id: Option<&str>,
) -> Result<String> {
    let status = status(completion)?;
    let mut fields = vec![
        format!(
            "kind: {}",
            match kind {
                pb::BackgroundTaskKind::Shell => "shell",
                pb::BackgroundTaskKind::Subagent => "subagent",
                pb::BackgroundTaskKind::Unspecified => unreachable!(),
            }
        ),
        format!("status: {}", status_name(status)),
        format!("task_id: {}", completion.task_id),
        format!("title: {}", effective_title(completion)),
    ];
    optional_field(
        &mut fields,
        "tool_call_id",
        completion.tool_call_id.as_deref(),
    );
    optional_field(&mut fields, "agent_id", agent_id);
    optional_field(&mut fields, "detail", completion.detail.as_deref());
    optional_field(
        &mut fields,
        "output_path",
        completion.output_path.as_deref(),
    );
    optional_field(&mut fields, "thread_id", completion.thread_id.as_deref());
    Ok(format!(
        "<system_notification>\nThe following task has finished. If you were already aware, ignore this notification and do not restate prior responses.\n\n<task>\n{}\n</task>\n</system_notification>",
        fields.join("\n")
    ))
}

fn optional_field(fields: &mut Vec<String>, name: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        fields.push(format!("{name}: {value}"));
    }
}

fn effective_title(completion: &pb::BackgroundTaskCompletion) -> &str {
    if completion.title.is_empty() {
        &completion.task_id
    } else {
        &completion.title
    }
}

fn status_name(status: pb::BackgroundTaskStatus) -> &'static str {
    match status {
        pb::BackgroundTaskStatus::Success => "success",
        pb::BackgroundTaskStatus::Error => "error",
        pb::BackgroundTaskStatus::Aborted => "aborted",
        pb::BackgroundTaskStatus::Unspecified => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subagent_completion(
        task_id: &str,
        subagent_id: Option<&str>,
        tool_call_id: Option<&str>,
        title: &str,
    ) -> pb::BackgroundTaskCompletionAction {
        pb::BackgroundTaskCompletionAction {
            completions: vec![pb::BackgroundTaskCompletion {
                task_id: task_id.into(),
                kind: pb::BackgroundTaskKind::Subagent as i32,
                status: pb::BackgroundTaskStatus::Success as i32,
                title: title.into(),
                detail: Some("done".into()),
                reason: pb::BackgroundTaskCompletionReason::TaskFinished as i32,
                subagent_id: subagent_id.map(str::to_owned),
                tool_call_id: tool_call_id.map(str::to_owned),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn subagent_with_explicit_ids_preserves_exact_identity_and_context() {
        let projection = project(
            &subagent_completion("task-1", Some("agent-1"), Some("tool-1"), "Inspect repo"),
            pb::AgentMode::Agent as i32,
        )
        .unwrap();
        assert_eq!(
            projection.turn_user.message_id,
            "background-completed:BACKGROUND_TASK_KIND_SUBAGENT:agent-1:tool-1"
        );
        assert_eq!(
            projection.context,
            concat!(
                "<system_notification>\n",
                "The following task has finished. If you were already aware, ignore this notification and do not restate prior responses.\n\n",
                "<task>\n",
                "kind: subagent\n",
                "status: success\n",
                "task_id: task-1\n",
                "title: Inspect repo\n",
                "tool_call_id: tool-1\n",
                "agent_id: agent-1\n",
                "detail: done\n",
                "</task>\n",
                "</system_notification>"
            )
        );
    }

    #[test]
    fn subagent_missing_or_empty_subagent_id_falls_back_to_task_id() {
        for subagent_id in [None, Some("")] {
            let projection = project(
                &subagent_completion("agent-fallback", subagent_id, Some("tool-1"), "Subtask"),
                pb::AgentMode::Agent as i32,
            )
            .unwrap();
            assert_eq!(
                projection.turn_user.message_id,
                "background-completed:BACKGROUND_TASK_KIND_SUBAGENT:agent-fallback:tool-1"
            );
            assert!(projection.context.contains("agent_id: agent-fallback\n"));
        }
    }

    #[test]
    fn subagent_without_tool_call_id_or_title_still_projects_cleanly() {
        let projection = project(
            &subagent_completion("task-only", None, None, ""),
            pb::AgentMode::Agent as i32,
        )
        .unwrap();
        assert_eq!(
            projection.turn_user.message_id,
            "background-completed:BACKGROUND_TASK_KIND_SUBAGENT:task-only"
        );
        assert!(projection.context.contains("title: task-only\n"));
        assert!(projection.context.contains("agent_id: task-only\n"));
        assert!(!projection.context.contains("tool_call_id:"));
        assert_eq!(
            projection
                .turn_user
                .simulated_message_metadata
                .as_ref()
                .and_then(|meta| meta.title.as_deref()),
            Some("task-only")
        );
    }
}
