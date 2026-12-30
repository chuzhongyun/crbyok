//! Cursor owns the goal controls. The current checkpoint carries the goal
//! across transports; no process-global goal or independent retry loop.
use super::protocol::proto::agent::v1::{self as pb, conversation_action::Action, GoalStatus};
use crate::{model::ToolDefinition, storage::BlobId, Error, Result};
use uuid::Uuid;

#[derive(Debug, PartialEq)]
pub(super) enum Command<'a> {
    Start(&'a str),
    Status,
    Pause,
    Resume,
    Clear,
}

pub(super) fn command(user: &pb::UserMessage) -> Option<Command<'_>> {
    if user.is_simulated_msg == Some(true) {
        return None;
    }
    let mut parts = user.text.trim().splitn(2, char::is_whitespace);
    if !parts.next()?.eq_ignore_ascii_case("/goal") {
        return None;
    }
    let arg = parts.next().unwrap_or_default().trim();
    Some(match arg {
        "" => Command::Status,
        _ if arg.eq_ignore_ascii_case("status") => Command::Status,
        _ if arg.eq_ignore_ascii_case("pause") => Command::Pause,
        _ if arg.eq_ignore_ascii_case("resume") => Command::Resume,
        _ if arg.eq_ignore_ascii_case("clear") => Command::Clear,
        _ => Command::Start(arg),
    })
}

pub(super) fn objective(user: &pb::UserMessage) -> Option<&str> {
    match command(user)? {
        Command::Start(text) => Some(text),
        _ => None,
    }
}

pub(super) fn control(command: Command<'_>, goal: &mut Option<pb::GoalState>, now: u64) {
    let Some(current) = goal.as_mut() else {
        return;
    };
    match command {
        Command::Pause => stop(current, GoalStatus::Paused, now),
        Command::Resume if current.status() == GoalStatus::Paused => {
            current.status = GoalStatus::Active as i32;
            current.idle_continuations_without_tool_calls = 0;
            current.last_accrued_at_ms = Some(now);
        }
        Command::Clear => *goal = None,
        _ => {}
    }
}

pub(super) fn control_request(request: &pb::AgentRunRequest) -> Option<Command<'_>> {
    let Action::UserMessageAction(action) = request.action.as_ref()?.action.as_ref()? else {
        return None;
    };
    let cmd = command(action.user_message.as_ref()?)?;
    (!matches!(cmd, Command::Start(_))).then_some(cmd)
}

pub(super) fn active(request: &pb::AgentRunRequest) -> Option<&pb::GoalState> {
    let goal = request.conversation_state.as_ref()?.goal_state.as_ref()?;
    let owner_matches = match goal.agent_session_id.as_deref() {
        Some(id) => !id.is_empty() && Some(id) == request.agent_session_id.as_deref(),
        None => {
            !goal.conversation_id.is_empty()
                && Some(&goal.conversation_id) == request.conversation_id.as_ref()
        }
    };
    (owner_matches
        && request.subagent_type_name.is_none()
        && goal.status() == GoalStatus::Active
        && !goal.objective.trim().is_empty()
        && Uuid::parse_str(&goal.goal_id).is_ok())
    .then_some(goal)
}

pub(super) fn continuation(request: &pb::AgentRunRequest, mode: i32) -> Result<pb::UserMessage> {
    let goal = active(request).ok_or_else(|| {
        Error::Protocol("Cursor goal is missing, inactive or belongs to another session".into())
    })?;
    if request
        .conversation_state
        .as_ref()
        .is_some_and(|state| !state.pending_tool_calls.is_empty())
    {
        return Err(Error::Protocol(
            "Cursor goal cannot continue with an unsettled tool round".into(),
        ));
    }
    let next = goal
        .continuation_count
        .checked_add(1)
        .ok_or_else(|| Error::Protocol("Cursor goal continuation counter exhausted".into()))?;
    Ok(pb::UserMessage {
        message_id: format!("goal:{}:{next}", goal.goal_id),
        text: format!("Continue the active goal from the existing work. Verify progress before repeating actions.\n\n{}", goal.objective),
        mode,
        is_simulated_msg: Some(true),
        simulated_msg_reason: Some(pb::SimulatedMsgReason::GoalContinuation as i32),
        ..Default::default()
    })
}

pub(super) fn create(
    user: &pb::UserMessage,
    conversation_id: &str,
    session: Option<&str>,
    now: u64,
) -> Option<pb::GoalState> {
    let objective = objective(user)?;
    let digest = BlobId::digest(
        &serde_json::to_vec(&(conversation_id, session, &user.message_id, objective)).ok()?,
    );
    let mut id = [0; 16];
    id.copy_from_slice(&digest.as_bytes()[..16]);
    // Match the UUID variant/version accepted by Cursor's goal validator.
    id[6] = (id[6] & 0x0f) | 0x50;
    id[8] = (id[8] & 0x3f) | 0x80;
    Some(pb::GoalState {
        conversation_id: conversation_id.into(),
        agent_session_id: session.filter(|s| !s.is_empty()).map(str::to_owned),
        goal_id: Uuid::from_bytes(id).to_string(),
        objective: objective.to_owned(),
        status: GoalStatus::Active as i32,
        active_duration_ms: Some(0),
        last_accrued_at_ms: Some(now),
        ..Default::default()
    })
}

pub(super) fn is_continuation(request: &pb::AgentRunRequest) -> bool {
    matches!(
        request.action.as_ref().and_then(|a| a.action.as_ref()),
        Some(Action::GoalContinuationAction(_))
    )
}

pub(super) fn update_tool() -> ToolDefinition {
    ToolDefinition {
        name: "UpdateGoal".into(),
        description: "Mark the active /goal complete only after verifying the entire objective. Continue working while requirements remain. Only the user may pause or resume a goal.".into(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {"status": {"type": "string", "enum": ["complete"]}},
            "required": ["status"],
            "additionalProperties": false
        }),
    }
}

fn stop(goal: &mut pb::GoalState, status: GoalStatus, now: u64) {
    if goal.status() != GoalStatus::Active {
        return;
    }
    let elapsed = now.saturating_sub(goal.last_accrued_at_ms.take().unwrap_or(now));
    goal.active_duration_ms = Some(
        goal.active_duration_ms
            .unwrap_or_default()
            .saturating_add(elapsed),
    );
    goal.status = status as i32;
}

pub(super) fn finish(goal: &mut pb::GoalState, used_tools: bool, now: u64) {
    if goal.status() != GoalStatus::Active {
        return;
    }
    if used_tools {
        goal.idle_continuations_without_tool_calls = 0;
    } else if goal.continuation_count > 0 {
        goal.idle_continuations_without_tool_calls =
            goal.idle_continuations_without_tool_calls.saturating_add(1);
    }
    // An answer alone is not proof of completion. Leave a resumable goal
    // after three idle continuations, or at each eight-continuation review point.
    if goal.idle_continuations_without_tool_calls >= 3
        || (goal.continuation_count > 0 && goal.continuation_count.is_multiple_of(8))
    {
        stop(goal, GoalStatus::Paused, now);
        goal.idle_continuations_without_tool_calls = 0;
    }
}

pub(super) fn apply_update(goal: &mut pb::GoalState, call: &pb::ToolCall) {
    let Some(pb::tool_call::Tool::UpdateGoalToolCall(tool)) = &call.tool else {
        return;
    };
    let Some(pb::update_goal_result::Result::Success(success)) =
        tool.result.as_ref().and_then(|r| r.result.as_ref())
    else {
        return;
    };
    if success.status() == GoalStatus::Complete {
        stop(goal, success.status(), super::tools::runtime::now_ms());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cursor::tools::tool_call_result, model::ToolCall};
    use prost::Message;

    fn user(text: &str) -> pb::UserMessage {
        pb::UserMessage {
            text: text.into(),
            message_id: "message".into(),
            ..Default::default()
        }
    }

    #[test]
    fn goal_creation_is_anchored_replayable_and_session_scoped() {
        for text in ["/goal", "/goals a", "explain /goal foo", "/goal    "] {
            assert!(objective(&user(text)).is_none());
        }
        let user = user(" /goal  fix failures\nthen verify ");
        let goal = create(&user, "thread", Some("a"), 100).unwrap();
        assert_eq!(goal.objective, "fix failures\nthen verify");
        assert_eq!(
            goal.goal_id,
            create(&user, "thread", Some("a"), 400).unwrap().goal_id
        );
        let state = pb::ConversationStateStructure {
            goal_state: Some(goal),
            ..Default::default()
        };
        let mut req = pb::AgentRunRequest {
            agent_session_id: Some("b".into()),
            conversation_state: Some(
                pb::ConversationStateStructure::decode(state.encode_to_vec().as_slice()).unwrap(),
            ),
            ..Default::default()
        };
        assert!(continuation(&req, 1).is_err());
        req.agent_session_id = Some("a".into());
        assert!(continuation(&req, 1).is_ok());
        req.conversation_state
            .as_mut()
            .unwrap()
            .goal_state
            .as_mut()
            .unwrap()
            .status = GoalStatus::Paused as i32;
        assert!(continuation(&req, 1).is_err());
    }

    #[test]
    fn idle_goals_pause_with_elapsed_time_and_progress_resets_the_counter() {
        let mut goal = create(&user("/goal check"), "thread", None, 100).unwrap();
        goal.continuation_count = 1;
        finish(&mut goal, false, 110);
        finish(&mut goal, true, 120);
        finish(&mut goal, false, 130);
        assert_eq!(goal.status(), GoalStatus::Active);
        finish(&mut goal, false, 135);
        finish(&mut goal, false, 140);
        assert_eq!(goal.status(), GoalStatus::Paused);
        assert_eq!(goal.active_duration_ms, Some(40));
        assert_eq!(goal.last_accrued_at_ms, None);
    }

    #[test]
    fn controls_preserve_identity_and_only_accrue_active_time() {
        let mut goal = create(&user("/GOAL do work"), "thread", None, 100);
        let before = goal.clone();
        for (text, now) in [
            ("/goal pause", 120),
            ("/goal status", 150),
            ("/goal resume", 200),
            ("/goal pause", 210),
        ] {
            let msg = user(text);
            assert!(objective(&msg).is_none());
            control(command(&msg).unwrap(), &mut goal, now);
        }
        assert_eq!(goal.as_ref().unwrap().active_duration_ms, Some(30));
        assert_eq!(goal.as_ref().unwrap().goal_id, before.unwrap().goal_id);
        control(command(&user("/goal clear")).unwrap(), &mut goal, 300);
        assert!(goal.is_none());
    }

    #[test]
    fn only_successful_goal_tools_change_the_checkpoint() {
        let mut goal = create(&user("/goal check"), "thread", None, 100).unwrap();
        for (status, expected) in [
            ("unexpected", GoalStatus::Active),
            ("complete", GoalStatus::Complete),
        ] {
            let args = serde_json::json!({"status":status});
            let call = ToolCall {
                index: 0,
                call_id: "test".into(),
                model_call_id: "model".into(),
                name: update_tool().name,
                arguments_text: args.to_string(),
                arguments: args,
                argument_error: None,
            };
            let completion = tool_call_result::local(&call, 0).unwrap();
            apply_update(&mut goal, completion.tool_call());
            assert_eq!(goal.status(), expected);
        }
    }
}
