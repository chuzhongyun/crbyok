//! Owns the transport actor and routes its commands to Run generations.
//!
//! The actor is the only writer of `RunGeneration` state for one Bidi stream.
//! Starting a Run, superseding it, and finishing the transport are separate
//! modules: `generation` builds the next Run, `run_task` owns the compile →
//! engine → output lifecycle, `background` tracks completion wake-ups that must
//! survive turn boundaries, and `session` terminates the Connect stream.
mod acp;
mod background;
mod generation;
mod run_task;
mod session;

use background::{BackgroundDelivery, BackgroundWakes};
use generation::{request_with_background_completions, start_generation, RunGeneration};
use session::{finish_pending, runtime_action_name, TransportActorGuard};

use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::{
    cursor::{
        compile,
        protocol::{events, proto::agent::v1 as pb},
        services::{blob_sync::BlobSynchronizer, context_sync::RequestContextSynchronizer},
        tools::{codec, compat, runtime::CursorToolRuntime, ClientToolEvent},
        transport::{OrderedInbox, TransportHandle},
    },
    run::RunPhase,
    tasks::TaskGroup,
};

use super::{ConversationRegistry, RunFinish, TransportCommand, TransportFinish};

pub struct ConversationRuntime;

/// How many runtime actions may wait for the active Run.
///
/// A runtime action is an interruption the Run must observe: an injected
/// context, a queued user message, or a background completion. Dropping one
/// silently changes what the model is asked to do, so the sender waits for
/// room. The bound is far above any real burst — a turn produces at most a
/// handful — and exists so a stalled Run cannot grow the queue without limit.
pub(super) const RUNTIME_ACTION_CAPACITY: usize = 32;

const CONTINUATION_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
const BACKGROUND_CONTINUATION_TIMEOUT: std::time::Duration =
    std::time::Duration::from_secs(15 * 60);
/// Watchdog guarding background-completion replay generations and in-flight
/// wake deliveries so a stalled replay cannot hang the transport indefinitely.
const REPLAY_WATCHDOG_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

impl ConversationRuntime {
    pub(crate) fn spawn(
        registry: ConversationRegistry,
        handle: TransportHandle,
        mut receiver: mpsc::Receiver<TransportCommand>,
        transport_id: u64,
        tasks: TaskGroup,
    ) {
        let actor_tasks = tasks.clone();
        tasks.spawn("transport.actor", async move {
            let _actor_guard = TransportActorGuard {
                handle: handle.clone(),
                registry: registry.clone(),
                id: transport_id,
            };
            let dependencies = registry.dependencies().clone();
            let blob_sync = BlobSynchronizer::new(
                handle.request_id().into(),
                dependencies.store.clone(),
                handle.clone(),
            );
            let mut inbox = OrderedInbox::starting_at(0);
            let tool_runtime_factory = CursorToolRuntime::default();
            let context_sync =
                RequestContextSynchronizer::new(handle.clone(), dependencies.store.clone());
            let mut current = None::<RunGeneration>;
            let mut request_http_version = None;
            let mut next_generation = 1_u64;
            let mut pending_finish = None::<(u64, TransportFinish)>;
            let mut draining = false;
            let mut input_closed = false;
            let mut waiting_for_action = false;
            let mut waiting_for_background_completion = false;
            let mut wakes = BackgroundWakes::default();
            loop {
                if input_closed && waiting_for_action {
                    super::finish_success(&handle);
                    break;
                }
                if !wakes.pending.is_empty()
                    && wakes.in_flight.is_none()
                    && !wakes.cancelled
                    && !draining
                {
                    if let Some(generation) = current.as_ref() {
                        if waiting_for_action {
                            let request = request_with_background_completions(
                                &generation.request,
                                std::mem::take(&mut wakes.pending),
                            );
                            waiting_for_action = false;
                            waiting_for_background_completion = false;
                            start_generation(
                                &registry,
                                &handle,
                                &dependencies,
                                &blob_sync,
                                &context_sync,
                                &tool_runtime_factory,
                                &mut current,
                                &mut next_generation,
                                request_http_version,
                                request,
                                true,
                                &actor_tasks,
                            )
                            .await;
                        } else if wakes.unavailable_generation != Some(generation.id) {
                            let delivery = wakes.next_delivery;
                            wakes.next_delivery = wakes.next_delivery.saturating_add(1);
                            let completions = std::mem::take(&mut wakes.pending);
                            let (accepted, receiver) = tokio::sync::oneshot::channel();
                            wakes.in_flight = Some(BackgroundDelivery {
                                id: delivery,
                                generation: generation.id,
                                completions: completions.clone(),
                                started_at: Instant::now(),
                            });
                            if generation
                                .runtime_actions
                                .send(compile::RuntimeAction::BackgroundCompletion {
                                    action: pb::BackgroundTaskCompletionAction { completions },
                                    accepted,
                                })
                                .await
                                .is_err()
                            {
                                wakes.delivered(generation.id, delivery, false);
                            } else {
                                let handle = handle.clone();
                                let generation = generation.id;
                                actor_tasks.spawn("transport.background_delivery", async move {
                                    let accepted = matches!(receiver.await, Ok(true));
                                    let _ = handle
                                        .command(TransportCommand::BackgroundCompletionDelivered {
                                            generation,
                                            delivery,
                                            accepted,
                                        })
                                        .await;
                                });
                            }
                        }
                    }
                }
                let command = if draining {
                    if !handle.admissions_drained() {
                        tokio::select! {
                            command = receiver.recv() => match command {
                                Some(command) => command,
                                None => {
                                    finish_pending(
                                        &handle,
                                        &dependencies.store,
                                        &current,
                                        pending_finish.take(),
                                    )
                                    .await;
                                    break;
                                }
                            },
                            _ = handle.wait_admissions_drained() => continue,
                        }
                    } else {
                        handle.mark_draining();
                        match receiver.try_recv() {
                            Ok(command) => command,
                            Err(mpsc::error::TryRecvError::Empty)
                            | Err(mpsc::error::TryRecvError::Disconnected) => {
                                finish_pending(
                                    &handle,
                                    &dependencies.store,
                                    &current,
                                    pending_finish.take(),
                                )
                                .await;
                                break;
                            }
                        }
                    }
                } else if waiting_for_action {
                    tokio::select! {
                        command = receiver.recv() => match command {
                            Some(command) => command,
                            None => {
                                handle.mark_disconnected();
                                super::finish_success(&handle);
                                break;
                            }
                        },
                        _ = tokio::time::sleep(if waiting_for_background_completion {
                            BACKGROUND_CONTINUATION_TIMEOUT
                        } else {
                            CONTINUATION_IDLE_TIMEOUT
                        }) => {
                            let Some(generation) = current.as_ref() else {
                                super::finish_success(&handle);
                                break;
                            };
                            handle.begin_close();
                            pending_finish = Some((generation.id, TransportFinish::Success));
                            draining = true;
                            waiting_for_action = false;
                            continue;
                        }
                    }
                } else {
                    let watchdog_deadline = [
                        wakes
                            .in_flight
                            .as_ref()
                            .map(|delivery| delivery.started_at + REPLAY_WATCHDOG_TIMEOUT),
                        current
                            .as_ref()
                            .filter(|generation| generation.background_replay)
                            .map(|generation| generation.started_at + REPLAY_WATCHDOG_TIMEOUT),
                    ]
                    .into_iter()
                    .flatten()
                    .min();

                    if let Some(deadline) = watchdog_deadline {
                        tokio::select! {
                            command = receiver.recv() => match command {
                                Some(command) => command,
                                None => {
                                    handle.mark_disconnected();
                                    if let Some(generation) = current.as_ref() {
                                        generation.superseded.cancel();
                                        if let Some(run) = generation.run.lock().clone() {
                                            run.cancel();
                                        }
                                    }
                                    super::finish_cancelled(&handle).ok();
                                    break;
                                }
                            },
                            _ = tokio::time::sleep_until(deadline) => {
                                let now = Instant::now();
                                if let Some(in_flight) = wakes.in_flight.as_ref() {
                                    if now.saturating_duration_since(in_flight.started_at) >= REPLAY_WATCHDOG_TIMEOUT {
                                        let gen_id = in_flight.generation;
                                        let del_id = in_flight.id;
                                        tracing::warn!(
                                            request_id = handle.request_id(),
                                            generation = gen_id,
                                            delivery = del_id,
                                            "background completion delivery watchdog expired after 120s"
                                        );
                                        wakes.delivered(gen_id, del_id, false);
                                    }
                                }
                                if let Some(generation) = current.as_ref() {
                                    if generation.background_replay
                                        && now.saturating_duration_since(generation.started_at) >= REPLAY_WATCHDOG_TIMEOUT
                                    {
                                        tracing::warn!(
                                            request_id = handle.request_id(),
                                            generation = generation.id,
                                            "background completion replay watchdog expired after 120s; aborting stalled replay"
                                        );
                                        generation.superseded.cancel();
                                        if let Some(run) = generation.run.lock().clone() {
                                            run.cancel();
                                        }
                                        for id in generation.tool_runtime.drain_running().await {
                                            let _ = handle.emit(&codec::abort(id));
                                        }
                                        handle.begin_close();
                                        pending_finish = Some((
                                            generation.id,
                                            TransportFinish::Failed(crate::Error::Protocol(
                                                "background completion replay timed out after 120s".into(),
                                            )),
                                        ));
                                        draining = true;
                                        waiting_for_action = false;
                                        waiting_for_background_completion = false;
                                    }
                                }
                                continue;
                            }
                        }
                    } else {
                        match receiver.recv().await {
                            Some(command) => command,
                            None => {
                                handle.mark_disconnected();
                                if let Some(generation) = current.as_ref() {
                                    generation.superseded.cancel();
                                    if let Some(run) = generation.run.lock().clone() {
                                        run.cancel();
                                    }
                                }
                                super::finish_cancelled(&handle).ok();
                                break;
                            }
                        }
                    }
                };
                match command {
                    TransportCommand::BackgroundCompletion { action } => wakes.push(action),
                    TransportCommand::BackgroundCompletionDelivered {
                        generation,
                        delivery,
                        accepted,
                    } => wakes.delivered(generation, delivery, accepted),
                    TransportCommand::InputClosed => input_closed = true,
                    TransportCommand::Disconnect => {
                        handle.mark_disconnected();
                        if let Some(generation) = current.as_ref() {
                            generation.superseded.cancel();
                            if let Some(run) = generation.run.lock().clone() {
                                run.cancel();
                            }
                            for id in generation.tool_runtime.drain_running().await {
                                let _ = handle.emit(&codec::abort(id));
                            }
                        }
                        let turn_completed = waiting_for_action
                            || current.as_ref().is_some_and(|generation| {
                                generation
                                    .run
                                    .lock()
                                    .as_ref()
                                    .is_none_or(|run| run.phase() != RunPhase::Running)
                            });
                        if turn_completed {
                            super::finish_success(&handle);
                        } else {
                            super::finish_cancelled(&handle).ok();
                        }
                        break;
                    }
                    TransportCommand::RunFinished { generation, finish } => {
                        if current
                            .as_ref()
                            .is_none_or(|current| current.id != generation)
                        {
                            continue;
                        }
                        registry.child_finished(&handle, &finish);
                        match finish {
                            RunFinish::TurnCompleted {
                                background_pending,
                                conversation_state,
                                ..
                            } => {
                                pending_finish = None;
                                draining = false;
                                waiting_for_action = true;
                                waiting_for_background_completion = background_pending;
                                if let Some(current) = current.as_mut() {
                                    current.request.conversation_state = Some(*conversation_state);
                                }
                            }
                            RunFinish::Transport(finish) => {
                                waiting_for_action = false;
                                waiting_for_background_completion = false;
                                handle.begin_close();
                                pending_finish = Some((generation, finish));
                                draining = true;
                            }
                        }
                    }
                    TransportCommand::Append { seqno, message, http_version } => {
                        let ready = match inbox.push(seqno, (*message, http_version)) {
                            Ok(ready) => ready,
                            Err(error) => {
                                let error = crate::Error::Protocol(error.to_string());
                                let settings = dependencies
                                    .store
                                    .cursor_error_settings()
                                    .await
                                    .unwrap_or_default();
                                let _ = super::finish_failed(&handle, &error, settings);
                                break;
                            }
                        };
                        for (_seqno, (message, http_version)) in ready {
                            {
                                match message.message {
                                    Some(pb::agent_client_message::Message::RunRequest(
                                        request,
                                    )) => {
                                        request_http_version = http_version;
                                        let is_background_action = matches!(
                                            request
                                                .action
                                                .as_ref()
                                                .and_then(|action| action.action.as_ref()),
                                            Some(pb::conversation_action::Action::BackgroundTaskCompletionAction(_))
                                        );
                                        if let Some(pb::conversation_action::Action::BackgroundTaskCompletionAction(action)) =
                                            request.action.as_ref().and_then(|action| action.action.as_ref())
                                        {
                                            for completion in &action.completions {
                                                wakes.remember(completion);
                                            }
                                        } else {
                                            wakes.clear_cancelled();
                                        }
                                        waiting_for_action = false;
                                        waiting_for_background_completion = false;
                                        if draining {
                                            handle.reopen();
                                            draining = false;
                                            pending_finish = None;
                                        }
                                        if let Some(conversation_id) =
                                            request.conversation_id.as_deref()
                                        {
                                            if let Err(error) =
                                                handle.set_conversation_id(conversation_id)
                                            {
                                                tracing::error!(
                                                    request_id = handle.request_id(),
                                                    %error,
                                                    "invalid Cursor conversation id"
                                                );
                                                let settings = dependencies
                                                    .store
                                                    .cursor_error_settings()
                                                    .await
                                                    .unwrap_or_default();
                                                let _ =
                                                    super::finish_failed(&handle, &error, settings);
                                                return;
                                            }
                                            registry.bind_conversation(
                                                handle.request_id(),
                                                conversation_id,
                                            );
                                        }
                                        start_generation(
                                            &registry,
                                            &handle,
                                            &dependencies,
                                            &blob_sync,
                                            &context_sync,
                                            &tool_runtime_factory,
                                            &mut current,
                                            &mut next_generation,
                                            request_http_version,
                                            request,
                                            is_background_action,
                                            &actor_tasks,
                                        )
                                        .await;
                                    }
                                    Some(pb::agent_client_message::Message::ExecClientMessage(
                                        message,
                                    )) => {
                                        if context_sync.handle_client(&message).await {
                                            continue;
                                        }
                                        let Some(generation) = current.as_ref() else {
                                            continue;
                                        };
                                        match codec::client_event(
                                            &message,
                                            &generation.tool_runtime,
                                        )
                                        .await
                                        {
                                            Ok(codec::ClientExecEvent::Delta(message)) => {
                                                let _ = handle.emit(&message);
                                            }
                                            Ok(codec::ClientExecEvent::Message(message)) => {
                                                let _ = handle.emit(&message);
                                            }
                                            Ok(codec::ClientExecEvent::Completed(result)) => {
                                                generation.results.send(*result).await
                                            }
                                            Ok(codec::ClientExecEvent::Pending) => {}
                                            Err(error) => {
                                                generation.results.send_error(error).await
                                            }
                                        }
                                    }
                                    Some(
                                        pb::agent_client_message::Message::ExecClientControlMessage(
                                            message,
                                        ),
                                    ) => {
                                        use pb::exec_client_control_message::Message;
                                        match message.message {
                                            Some(Message::StreamClose(close)) => {
                                                if context_sync.handle_stream_close(close.id).await
                                                {
                                                    continue;
                                                }
                                                let Some(generation) = current.as_ref() else {
                                                    continue;
                                                };
                                                match codec::stream_closed(
                                                    close.id,
                                                    &generation.tool_runtime,
                                                )
                                                .await
                                                {
                                                    Ok(Some(completion)) => {
                                                        generation.results.send(completion).await
                                                    }
                                                    Ok(None) => {}
                                                    Err(error) => {
                                                        generation.results.send_error(error).await
                                                    }
                                                }
                                            }
                                            Some(Message::Throw(throw)) => {
                                                if context_sync
                                                    .handle_throw(
                                                        throw.id,
                                                        format!(
                                                            "Cursor request context failed: {}",
                                                            throw.error
                                                        ),
                                                    )
                                                    .await
                                                {
                                                    continue;
                                                }
                                                let Some(generation) = current.as_ref() else {
                                                    continue;
                                                };
                                                if generation
                                                    .tool_runtime
                                                    .is_interrupted(throw.id)
                                                    .await
                                                {
                                                    generation
                                                        .tool_runtime
                                                        .discard_exec(throw.id)
                                                        .await;
                                                    continue;
                                                }
                                                match generation
                                                    .tool_runtime
                                                    .take_exec(throw.id)
                                                    .await
                                                {
                                                    // Dropping the write receipt sender wakes the image task.
                                                    // It alone submits the final (possibly billed) tool result.
                                                    Some(pending) if matches!(pending.stage, crate::cursor::tools::runtime::ExecStage::ImageWrite(_)) => {}
                                                    Some(pending) => {
                                                        generation
                                                            .results
                                                            .send(compat::failure_with_message(
                                                                &pending.call,
                                                                format!(
                                                                    "Exec {} failed: {}",
                                                                    pending.call.call_id,
                                                                    throw.error
                                                                ),
                                                            ))
                                                            .await
                                                    }
                                                    None => tracing::warn!(
                                                        id = throw.id,
                                                        "ignoring failure for unknown tool execution"
                                                    ),
                                                }
                                            }
                                            Some(Message::Heartbeat(_)) | None => {}
                                        }
                                    }
                                    Some(
                                        pb::agent_client_message::Message::InteractionResponse(
                                            message,
                                        ),
                                    ) => {
                                        let Some(generation) = current.as_ref() else {
                                            continue;
                                        };
                                        match generation.tools.interaction_response(&message).await
                                        {
                                            Ok(ClientToolEvent::Completed(completion)) => {
                                                generation.results.send(*completion).await
                                            }
                                            Ok(ClientToolEvent::Pending) => {}
                                            Err(error) => {
                                                generation.results.send_error(error).await
                                            }
                                        }
                                    }
                                    Some(pb::agent_client_message::Message::KvClientMessage(
                                        message,
                                    )) => {
                                        let _ = blob_sync.handle_client(message).await;
                                    }
                                    // TODO: ConversationAction has two different delivery paths that
                                    // must not be conflated:
                                    //
                                    // 1. AgentRunRequest.action starts/resumes a Run. compile::prepare
                                    //    currently consumes UserMessageAction,
                                    //    BackgroundTaskCompletionAction, SummarizeAction and
                                    //    ExecutePlanAction. ResumeAction only works indirectly through
                                    //    the absence of a new runtime event and still needs an explicit
                                    //    implementation that consumes ResumeAction.request_context.
                                    // 2. AgentClientMessage::ConversationAction arrives while a Bidi Run
                                    //    is already active and needs a runtime dispatcher here. Supporting
                                    //    an Action in compile::prepare does not mean this path supports it.
                                    //
                                    // Cursor 3.16 sends a queued follow-up as InjectContextAction.
                                    // It targets expected_run_id and asks the active Run to yield to the
                                    // queued message. The session owns this path because interruption must
                                    // abort active execs and publish a recoverable checkpoint before the
                                    // old Run ends. It must not be reduced to handle.cancel() here.
                                    //
                                    // BackgroundTaskCompletionAction is dispatched below: a
                                    // completion that arrives on a live stream breaks the
                                    // current round, and one that arrives after the turn ended
                                    // replays the request so the model can continue.
                                    //
                                    // The remaining unimplemented Action variants are
                                    // ShellCommandAction, StartPlanAction,
                                    // AsyncAskQuestionCompletionAction, BackgroundShellAction,
                                    // BackgroundSubagentAction,
                                    // and SubscriptionNotificationAction.
                                    // Variants whose wire behavior is not captured yet need evidence
                                    // before assigning semantics. Every unsupported runtime Action must
                                    // return an explicit Protocol Error rather than falling through silently.
                                    Some(
                                        pb::agent_client_message::Message::ConversationAction(
                                            conversation_action,
                                        ),
                                    ) => match conversation_action.action.clone() {
                                        Some(pb::conversation_action::Action::GoalContinuationAction(_)) => {
                                            // A duplicate idle notification must never replace a live run.
                                            let Some(previous) = current.as_ref() else { continue; };
                                            if !waiting_for_action || waiting_for_background_completion
                                                || crate::cursor::goal::active(&previous.request).is_none()
                                            {
                                                continue;
                                            }
                                            let mut request = previous.request.clone();
                                            request.action = Some(conversation_action);
                                            request.pre_fetched_blobs.clear();
                                            waiting_for_action = false;
                                            start_generation(&registry, &handle, &dependencies, &blob_sync,
                                                &context_sync, &tool_runtime_factory, &mut current,
                                                &mut next_generation, request_http_version, request, false, &actor_tasks).await;
                                        }
                                        Some(
                                            pb::conversation_action::Action::UserMessageAction(
                                                action,
                                            ),
                                        ) => {
                                            wakes.clear_cancelled();
                                            let delivered_to_active_run = match current.as_ref() {
                                                Some(generation)
                                                    if generation
                                                        .run
                                                        .lock()
                                                        .as_ref()
                                                        .is_some_and(|run| {
                                                            run.phase() == RunPhase::Running
                                                        }) =>
                                                {
                                                    generation
                                                        .runtime_actions
                                                        .send(compile::RuntimeAction::UserMessage(
                                                            action.clone(),
                                                        ))
                                                        .await
                                                        .is_ok()
                                                }
                                                _ => false,
                                            };
                                            if delivered_to_active_run {
                                                continue;
                                            }
                                            let Some(previous) = current.as_ref() else {
                                                continue;
                                            };
                                            let mut request = previous.request.clone();
                                            request.action = Some(conversation_action);
                                            // Local controls must return the existing roots verbatim.
                                            // Ordinary runtime messages load history from the store.
                                            if acp::selection(&request).is_none() && crate::cursor::goal::control_request(&request).is_none() {
                                                request.conversation_state = request.conversation_state.take()
                                                    .and_then(|state| state.goal_state)
                                                    .map(|goal| pb::ConversationStateStructure {
                                                        goal_state: Some(goal),
                                                        ..Default::default()
                                                    });
                                            }
                                            request.pre_fetched_blobs.clear();
                                            waiting_for_action = false;
                                            start_generation(
                                                &registry,
                                                &handle,
                                                &dependencies,
                                                &blob_sync,
                                                &context_sync,
                                                &tool_runtime_factory,
                                                &mut current,
                                                &mut next_generation,
                                                request_http_version,
                                                request,
                                                false,
                                                &actor_tasks,
                                            )
                                            .await;
                                        }
                                        Some(
                                            pb::conversation_action::Action::BackgroundTaskCompletionAction(
                                                action,
                                            ),
                                        ) => {
                                            wakes.push(action);
                                        }
                                        Some(pb::conversation_action::Action::CancelAction(_)) => {
                                            wakes.cancel_pending();
                                            registry.cancel_transport_subagents(handle.request_id());
                                            if let Some(generation) = current.as_ref() {
                                                generation.acp_cancel.cancel();
                                                if let Some(run) = generation.run.lock().clone() {
                                                    run.cancel();
                                                }
                                                for id in
                                                    generation.tool_runtime.drain_running().await
                                                {
                                                    let _ = handle.emit(&codec::abort(id));
                                                }
                                            }
                                            if waiting_for_action {
                                                if waiting_for_background_completion {
                                                    let _ = handle.emit(&events::turn_ended(None));
                                                }
                                                waiting_for_action = false;
                                                waiting_for_background_completion = false;
                                                if let Some(generation) = current.as_ref() {
                                                    handle.begin_close();
                                                    pending_finish = Some((
                                                        generation.id,
                                                        TransportFinish::Cancelled,
                                                    ));
                                                    draining = true;
                                                }
                                            }
                                        }
                                        Some(
                                            pb::conversation_action::Action::InjectContextAction(
                                                action,
                                            ),
                                        ) => {
                                            let Some(generation) = current.as_ref() else {
                                                continue;
                                            };
                                            if acp::selection(&generation.request).is_some() {
                                                let _ = handle.emit(&events::context_injection_rejected(
                                                    action.injection_id,
                                                    "Antigravity ACP 请等待当前回复结束后再发送。".into(),
                                                ));
                                                continue;
                                            }
                                            if generation
                                                .runtime_actions
                                                .send(compile::RuntimeAction::Inject(action))
                                                .await
                                                .is_err()
                                            {
                                                generation
                                                    .results
                                                    .send_error(crate::Error::Protocol(
                                                        "InjectContextAction arrived without an active Run"
                                                            .into(),
                                                    ))
                                                    .await;
                                            }
                                        }
                                        Some(
                                            pb::conversation_action::Action::CancelSubagentAction(
                                                action,
                                            ),
                                        ) => {
                                            if let Some(generation) = current.as_ref() {
                                                if let Some(id) = generation
                                                    .tool_runtime
                                                    .running_task_exec_id(&action.subagent_id)
                                                    .await
                                                {
                                                    let _ = handle.emit(&codec::abort(id));
                                                }
                                            }
                                        }
                                        Some(action) => {
                                            tracing::warn!(
                                                request_id = handle.request_id(),
                                                action = runtime_action_name(&action),
                                                "ignoring unsupported runtime ConversationAction"
                                            );
                                        }
                                        None => {
                                            if let Some(generation) = current.as_ref() {
                                                generation
                                                    .results
                                                    .send_error(crate::Error::Protocol(
                                                        "runtime ConversationAction has no action"
                                                            .into(),
                                                    ))
                                                    .await;
                                            }
                                        }
                                    },
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        });
    }
}
