//! Compiles a Cursor request, runs the engine, and projects its output.
//!
//! One task owns one `PreparedRun` from `compile::prepare` through the terminal
//! `RunFinished` command. It waits for the previous generation to finish before
//! touching the conversation, and every early return still drops the
//! `FinishGeneration` guard so the transport actor can start the next Run.

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{
    cursor::{
        checkpoint::CheckpointBuilder,
        compile,
        protocol::{events, proto::agent::v1 as pb},
        services::{blob_sync::BlobSynchronizer, context_sync::RequestContextSynchronizer},
        tools::tool_call_result::ToolResultReceiver,
        transport::TransportHandle,
    },
    run::{CommandResult, RunEngine},
    tasks::TaskGroup,
};

use super::{generation::RunGeneration, session::FinishGeneration};
use crate::cursor::conversation::{
    CompiledMessages, ConversationDependencies, ConversationOutput, ConversationOutputDependencies,
    ConversationRegistry, MessageDelivery, RunFinish, TransportCommand, TransportFinish,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_run_request(
    registry: ConversationRegistry,
    handle: TransportHandle,
    request: pb::AgentRunRequest,
    dependencies: ConversationDependencies,
    blob_sync: BlobSynchronizer,
    context_sync: RequestContextSynchronizer,
    generation: RunGeneration,
    previous_finished: Option<CancellationToken>,
    results: ToolResultReceiver,
    runtime_actions: mpsc::Receiver<compile::RuntimeAction>,
    tasks: &TaskGroup,
) {
    let actor_tasks = tasks.clone();
    tasks.spawn("transport.run", async move {
        let _finished = FinishGeneration(generation.finished.clone());
        if let Some(previous_finished) = previous_finished {
            tokio::select! {
                biased;
                _ = generation.superseded.cancelled() => return,
                _ = previous_finished.cancelled() => {}
            }
        }
        if generation.superseded.is_cancelled() {
            return;
        }

        if let Some(model) = super::acp::selection(&request) {
            let finish =
                super::acp::run(&handle, &dependencies, blob_sync, &generation, model).await;
            if !generation.superseded.is_cancelled() {
                let _ = handle
                    .command(TransportCommand::RunFinished {
                        generation: generation.id,
                        finish,
                    })
                    .await;
            }
            return;
        }

        if handle.parent().is_none() && request.subagent_type_name.is_none() {
            if let Some(command) = crate::cursor::goal::control_request(&request) {
                let finish = goal_control(&handle, &request, command)
                    .unwrap_or_else(|error| RunFinish::Transport(TransportFinish::Failed(error)));
                let _ = handle
                    .command(TransportCommand::RunFinished {
                        generation: generation.id,
                        finish,
                    })
                    .await;
                return;
            }
        }
        let mut checkpoint = CheckpointBuilder::new(
            dependencies.store.clone(),
            blob_sync.clone(),
            handle.parent().map(|parent| parent.tool_call_id.clone()),
            request.conversation_state.clone(),
        );
        if let Some(pb::conversation_action::Action::BackgroundTaskCompletionAction(action)) =
            request
                .action
                .as_ref()
                .and_then(|action| action.action.as_ref())
        {
            checkpoint.record_background_completions(action);
        }
        let parent_model = registry.parent_model(&handle, &request);
        let prepared = tokio::select! {
            biased;
            _ = generation.superseded.cancelled() => return,
            prepared = compile::prepare(
                handle.request_id(),
                &request,
                compile::PrepareDependencies {
                    compiler: &dependencies.compiler,
                    plugins: dependencies.plugins.as_ref(),
                    store: &dependencies.store,
                    checkpoint: &checkpoint,
                    blob_sync: &blob_sync,
                    context_sync: &context_sync,
                    local_rules_dir: dependencies.local_rules_dir.as_deref(),
                    parent_model: parent_model.as_ref(),
                },
            ) => prepared,
        };
        let (mut prepared, context) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                if generation.superseded.is_cancelled() {
                    return;
                }
                handle
                    .diagnostics
                    .inference_event("prepare_failed", handle.request_id());
                tracing::error!(
                    kind = %error.kind(),
                    request_id = handle.request_id(),
                    %error,
                    "failed to prepare Cursor Run"
                );
                let _ = handle
                    .command(TransportCommand::RunFinished {
                        generation: generation.id,
                        finish: RunFinish::Transport(TransportFinish::Failed(error)),
                    })
                    .await;
                return;
            }
        };
        prepared.cursor_http_version = generation.http_version.map(str::to_owned);
        registry.record_transport_model(
            &handle,
            prepared.conversation_id.as_str(),
            prepared.model.clone(),
        );
        checkpoint.configure(
            prepared.model.model_id.clone(),
            prepared.model.context_window_tokens,
            context.checkpoint_prompt.instructions.clone(),
            context.checkpoint_prompt.tools.clone(),
            context.dynamic_tools.keys().cloned().collect(),
            context.turn_user.clone(),
        );
        if context.background_completion {
            let event_id = prepared
                .initial_messages
                .first()
                .and_then(|message| message.runtime_event_id.clone())
                .unwrap_or_else(|| format!("background:{}", prepared.run_id));
            match registry
                .deliver(
                    &prepared.conversation_id,
                    CompiledMessages {
                        event_id,
                        target_run_id: None,
                        messages: prepared.initial_messages.clone(),
                        delivery: MessageDelivery::InsertMessages,
                    },
                    request
                        .action
                        .as_ref()
                        .and_then(|action| match action.action.as_ref() {
                            Some(
                                pb::conversation_action::Action::BackgroundTaskCompletionAction(
                                    action,
                                ),
                            ) => Some(action.clone()),
                            _ => None,
                        }),
                )
                .await
            {
                CommandResult::Applied | CommandResult::Duplicate | CommandResult::StaleTarget => {
                    if !generation.superseded.is_cancelled() {
                        // Cursor's agent client treats a stream closing without
                        // `interactionUpdate.turnEnded` as a dropped transport and
                        // retries with exponential backoff, blocking follow-up turns.
                        let _ = handle.emit(&events::turn_ended(None));
                        let _ = handle
                            .command(TransportCommand::RunFinished {
                                generation: generation.id,
                                finish: RunFinish::Transport(TransportFinish::Success),
                            })
                            .await;
                    }
                    return;
                }
                CommandResult::RunClosing => {
                    prepared.initial_messages.clear();
                    tokio::select! {
                        biased;
                        _ = generation.superseded.cancelled() => return,
                        _ = registry.wait_until_idle(&prepared.conversation_id) => {}
                    }
                    if let Ok(checkpoint) = dependencies
                        .store
                        .ensure_conversation(&prepared.conversation_id)
                        .await
                    {
                        prepared.base_checkpoint_id = checkpoint;
                    }
                }
                CommandResult::RunEnded => {
                    prepared.initial_messages.clear();
                }
            }
        }
        let pending = registry.take_pending(&prepared.conversation_id).await;
        if !pending.is_empty() {
            let mut messages = pending
                .into_iter()
                .flat_map(|pending| pending.messages)
                .collect::<Vec<_>>();
            messages.extend(prepared.initial_messages);
            prepared.initial_messages = messages;
            if let Ok(checkpoint) = dependencies
                .store
                .ensure_conversation(&prepared.conversation_id)
                .await
            {
                prepared.base_checkpoint_id = checkpoint;
            }
        }
        if generation.superseded.is_cancelled() {
            return;
        }

        if handle.parent().is_none() && request.subagent_type_name.is_none() {
            checkpoint.begin_goal(&request, &prepared.conversation_id.to_string());
        }
        let run_id = prepared.run_id.clone();
        let conversation_id = prepared.conversation_id.clone();
        let (mut port, core, run_handle) = crate::run::channel(run_id.clone(), 256);
        let recorder = handle.diagnostics.clone();
        let request_id = handle.request_id().to_owned();
        port.on_model_attempt = Some(Box::new(move || {
            recorder.stage(&request_id, "model_attempt")
        }));
        *generation.run.lock() = Some(run_handle.clone());
        if generation.superseded.is_cancelled() {
            run_handle.cancel();
            *generation.run.lock() = None;
            return;
        }
        let background_completions = registry
            .activate(conversation_id.clone(), run_id.clone(), run_handle.clone())
            .await;
        let cancellation = run_handle.cancellation();
        handle.diagnostics.stage(handle.request_id(), "run_started");
        let engine = RunEngine::new(dependencies.store.clone(), dependencies.provider.clone());
        let core_run = tokio::spawn(async move { engine.run(prepared, port, cancellation).await });
        let output = ConversationOutput::new(
            handle.clone(),
            dependencies.store.clone(),
            context,
            core,
            run_handle,
            registry.clone(),
            ConversationOutputDependencies {
                superseded: generation.superseded.clone(),
                background_completions,
                tools: generation.tools.clone(),
                results,
                runtime_actions,
                compiler: dependencies.compiler.clone(),
                blob_sync,
                checkpoint,
                tool_runtime: generation.tool_runtime.clone(),
                tasks: actor_tasks,
            },
        );
        let finish = match output.run().await {
            Ok(finish) => finish,
            Err(error) => {
                if generation.superseded.is_cancelled() {
                    RunFinish::Transport(TransportFinish::Cancelled)
                } else {
                    tracing::error!(
                        kind = %error.kind(),
                        request_id = handle.request_id(),
                        %error,
                        "Cursor session failed"
                    );
                    RunFinish::Transport(TransportFinish::Failed(error))
                }
            }
        };
        let _ = core_run.await;
        if generation.superseded.is_cancelled() {
            handle.diagnostics.stage(handle.request_id(), "superseded");
        } else {
            let stage = match &finish {
                RunFinish::TurnCompleted { .. } => "completed",
                RunFinish::Transport(TransportFinish::Failed(_)) => "failed",
                RunFinish::Transport(TransportFinish::Cancelled) => "cancelled",
                RunFinish::Transport(TransportFinish::Success) => "transport_end",
            };
            handle
                .diagnostics
                .inference_event(stage, handle.request_id());
        }
        registry.release(&conversation_id, &run_id).await;
        if generation
            .run
            .lock()
            .as_ref()
            .is_some_and(|run| run.run_id() == &run_id)
        {
            *generation.run.lock() = None;
        }
        if !generation.superseded.is_cancelled() {
            let _ = handle
                .command(TransportCommand::RunFinished {
                    generation: generation.id,
                    finish,
                })
                .await;
        }
    });
}

/// Control commands are local: do not start a provider request or rewrite history.
fn goal_control(
    handle: &TransportHandle,
    request: &pb::AgentRunRequest,
    command: crate::cursor::goal::Command<'_>,
) -> crate::Result<RunFinish> {
    use crate::cursor::{events, goal, tools::runtime::now_ms};
    let mut state = request.conversation_state.clone().unwrap_or_default();
    let clearing = command == goal::Command::Clear && state.goal_state.is_some();
    goal::control(command, &mut state.goal_state, now_ms());
    let text = match state.goal_state.as_ref() {
        Some(goal) => format!("Goal {:?} · {}", goal.status(), goal.objective),
        None if clearing => "Goal cleared".into(),
        None => "/goal <objective>".into(),
    };
    handle.emit(&pb::AgentServerMessage {
        message: Some(
            pb::agent_server_message::Message::ConversationCheckpointUpdate(state.clone()),
        ),
        ..Default::default()
    })?;
    handle.emit(&events::server_interaction(
        pb::interaction_update::Message::TextDelta(pb::TextDeltaUpdate {
            text: text.clone(),
            is_server_notice: true,
        }),
    ))?;
    handle.emit(&events::turn_ended(None))?;
    Ok(RunFinish::TurnCompleted {
        background_pending: false,
        conversation_state: Box::new(state),
        final_text: text,
    })
}
