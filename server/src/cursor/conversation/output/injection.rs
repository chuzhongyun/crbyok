//! Projects injected context, queued user messages, and background wakes.
//!
//! These actions can arrive in the middle of a model or tool round. Delivering
//! one interrupts the round, publishes a recoverable checkpoint, and lets the
//! model continue in the same Bidi stream. A background completion uses the
//! same path but acknowledges acceptance to the transport actor, which retries
//! the wake when the Run could not take it.

use std::collections::{HashMap, HashSet};

use tokio::sync::oneshot;

use crate::{
    cursor::{
        compile::{compile_background_completion, compile_injection, compile_user_message_action},
        protocol::{events, proto::agent::v1 as pb},
        tools::{codec, tool_call_result::ToolCompletion},
    },
    model::{ConversationId, ToolRoundId},
    run::CommandResult,
    Error, Result,
};

use super::super::{CompiledMessages, MessageDelivery};
use super::ConversationOutput;

pub(super) struct PendingInjection {
    pub(super) user_message: Option<pb::UserMessage>,
    pub(super) delivery_batch_id: String,
    pub(super) background_completion: Option<pb::BackgroundTaskCompletionAction>,
}

pub(super) struct InjectionState<'a> {
    pub(super) active_round: Option<&'a ToolRoundId>,
    pub(super) active_tool_calls: &'a HashSet<String>,
    pub(super) completions: &'a HashMap<String, ToolCompletion>,
    pub(super) interrupted_rounds: &'a mut HashSet<ToolRoundId>,
    pub(super) interrupted_tool_calls: &'a mut HashSet<String>,
}

impl ConversationOutput {
    pub(super) async fn forward_user_message(
        &mut self,
        action: pb::UserMessageAction,
        active_round: Option<&ToolRoundId>,
        active_tool_calls: &HashSet<String>,
        completions: &HashMap<String, ToolCompletion>,
        interrupted_rounds: &mut HashSet<ToolRoundId>,
        interrupted_tool_calls: &mut HashSet<String>,
    ) -> Result<()> {
        let mut user_message = action.user_message.clone().ok_or_else(|| {
            Error::Protocol("Cursor user message action has no UserMessage".into())
        })?;
        crate::cursor::compile::synthesize_message_id(&mut user_message);
        let injection_id = format!("user-message:{}", user_message.message_id);
        let message = compile_user_message_action(
            &action,
            self.context.mode,
            &self.compiler,
            &self.blob_sync,
        )
        .await?;
        self.queue_injection(
            injection_id,
            Some(user_message),
            message,
            InjectionState {
                active_round,
                active_tool_calls,
                completions,
                interrupted_rounds,
                interrupted_tool_calls,
            },
            None,
        )
        .await
    }

    /// Delivers a background task completion that arrived while this Run was
    /// live.
    ///
    /// The completion breaks the current round exactly like a queued user
    /// message: Cursor keeps the model's turn open for it, so the model can
    /// continue from the notification in the same Bidi stream.
    pub(super) async fn forward_background_completion(
        &mut self,
        action: pb::BackgroundTaskCompletionAction,
        accepted: oneshot::Sender<bool>,
        state: InjectionState<'_>,
    ) -> Result<()> {
        let (message, user_message) =
            compile_background_completion(&action, self.context.mode, &self.blob_sync).await?;
        let injection_id = user_message.message_id.clone();
        self.queue_injection(
            injection_id,
            Some(user_message),
            message,
            state,
            Some((action, accepted)),
        )
        .await
    }

    pub(super) async fn forward_injection(
        &mut self,
        action: pb::InjectContextAction,
        active_round: Option<&ToolRoundId>,
        active_tool_calls: &HashSet<String>,
        completions: &HashMap<String, ToolCompletion>,
        interrupted_rounds: &mut HashSet<ToolRoundId>,
        interrupted_tool_calls: &mut HashSet<String>,
    ) -> Result<()> {
        if action.injection_id.is_empty() {
            return Err(Error::Protocol(
                "InjectContextAction has no injection_id".into(),
            ));
        }
        if self.injection_ids.contains(&action.injection_id) {
            return Ok(());
        }
        if action.expected_run_id != self.context.request_id {
            let reason = format!(
                "InjectContextAction expected run {}, active run is {}",
                action.expected_run_id, self.context.request_id
            );
            self.handle.emit(&events::context_injection_rejected(
                action.injection_id.clone(),
                reason,
            ))?;
            self.injection_ids.insert(action.injection_id);
            return Ok(());
        }
        let user_message = match action.payload.as_ref() {
            Some(pb::inject_context_action::Payload::UserContext(context)) => {
                context.user_message.clone()
            }
            _ => None,
        };
        let message =
            compile_injection(&action, self.context.mode, &self.compiler, &self.blob_sync).await?;
        self.queue_injection(
            action.injection_id,
            user_message,
            message,
            InjectionState {
                active_round,
                active_tool_calls,
                completions,
                interrupted_rounds,
                interrupted_tool_calls,
            },
            None,
        )
        .await
    }

    pub(super) async fn queue_injection(
        &mut self,
        injection_id: String,
        user_message: Option<pb::UserMessage>,
        message: crate::model::CanonicalMessage,
        state: InjectionState<'_>,
        background: Option<(pb::BackgroundTaskCompletionAction, oneshot::Sender<bool>)>,
    ) -> Result<()> {
        let delivery_batch_id = injection_id.clone();
        self.injection_ids.insert(injection_id.clone());
        self.pending_injections.insert(
            injection_id.clone(),
            PendingInjection {
                user_message,
                delivery_batch_id,
                background_completion: background.as_ref().map(|(action, _)| action.clone()),
            },
        );
        self.handle
            .emit(&events::context_injection_queued(injection_id.clone()))?;
        state.interrupted_tool_calls.extend(
            state
                .active_tool_calls
                .iter()
                .filter(|call_id| !state.completions.contains_key(*call_id))
                .cloned(),
        );
        if let Some(round_id) = state.active_round {
            state.interrupted_rounds.insert(round_id.clone());
        }
        self.interrupt_execs().await;
        let event_id = message
            .runtime_event_id
            .clone()
            .ok_or_else(|| Error::Protocol("runtime message has no event identity".into()))?;
        if let Some((_, accepted)) = background {
            // The transport actor owns retries for background wakes. Deliver to
            // this Run only; the registry's general pending queue would give the
            // same completion a second retry owner during finalization.
            let run = self.run.clone();
            self.tasks
                .spawn("transport.injection_delivery", async move {
                    let result = run.break_messages(event_id, vec![message]).await;
                    let _ = accepted.send(matches!(
                        result,
                        CommandResult::Applied | CommandResult::Duplicate
                    ));
                });
        } else {
            let registry = self.registry.clone();
            let conversation_id = ConversationId::new(&self.context.exec.conversation_id);
            self.tasks
                .spawn("transport.injection_delivery", async move {
                    let _ = registry
                        .deliver(
                            &conversation_id,
                            CompiledMessages {
                                event_id,
                                target_run_id: None,
                                messages: vec![message],
                                delivery: MessageDelivery::BreakMessages,
                            },
                            None,
                        )
                        .await;
                });
        }
        Ok(())
    }

    pub(super) async fn interrupt_execs(&self) {
        for id in self.tools.interrupt_for_message().await {
            let _ = self.handle.emit(&codec::abort(id));
        }
    }
}
