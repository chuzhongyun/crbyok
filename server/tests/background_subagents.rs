//! Exercises background child completion through live transport actors and checkpoint barriers.

#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;

use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use crbyok_server::{
    cursor::{
        prompting::{PromptAssets, PromptCompiler},
        protocol::{connect, proto::agent::v1 as pb},
        TransportCommand, TransportHandle, TransportParent, TransportRegistry,
    },
    model::ConversationId,
    provider::{FinishReason, ModelEvent},
    storage::Store,
};
use prost::Message;

const WAIT: Duration = Duration::from_secs(8);

#[tokio::test]
async fn late_local_child_wakes_parent_after_the_normal_continuation_window() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push(task_response(true));
    provider.push(text_response("Waiting for the child"));
    provider.push(text_response("The child found the answer"));
    provider.push(text_response("The parent used the child result"));
    let registry = registry(store.clone(), provider.clone());
    let mut parent = Client::start(&registry, "parent", "parent-conversation", None).await;
    let exec = parent.task_exec().await;
    parent.send(task_success(exec, "child-agent", true)).await;
    parent.final_checkpoint_after("Waiting for the child").await;
    assert_eq!(parent.turn_ended, 0, "background work keeps the turn open");
    assert_eq!(
        parent.state().subagent_runs_by_parent_tool_call_id["task-call"].status,
        pb::SubagentRunStatus::Backgrounded as i32
    );

    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert!(
        registry.local("parent").await.is_some(),
        "parent closed before the child finished"
    );
    let mut child = Client::start(
        &registry,
        "child-request",
        "child-agent",
        Some(TransportParent {
            request_id: "parent".into(),
            tool_call_id: "task-call".into(),
        }),
    )
    .await;
    let ((), ()) = tokio::join!(child.finish(), parent.finish());

    assert_eq!(parent.turn_ended, 1);
    let state = &parent.state().subagent_runs_by_parent_tool_call_id["task-call"];
    assert_eq!(state.status, pb::SubagentRunStatus::Success as i32);
    assert_eq!(state.detail.as_deref(), Some("The child found the answer"));
    assert!(state.completed_timestamp_ms.is_some());
    let requests = provider.requests();
    assert_eq!(requests.len(), 4);
    let history = serde_json::to_string(&requests[3].history).unwrap();
    assert!(history.contains("The child found the answer"));
    assert_eq!(
        completion_messages(&store, "parent-conversation", "child-agent").await,
        1
    );
    assert_eq!(
        run_statuses(&store, "parent").await,
        ["completed", "completed"]
    );
}

#[tokio::test]
async fn active_concurrent_completions_do_not_block_kv_or_replay_duplicates() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push_pending();
    provider.push_pending();
    provider.push(text_response("Both children completed"));
    let registry = registry(store.clone(), provider.clone());
    let mut parent = Client::start_with_state(&registry, "parent", background_state()).await;

    // The output actor is waiting for this initial checkpoint's KV barrier.
    // The transport must keep accepting KV results while a wake is unacknowledged.
    let kv = parent.next_kv().await;
    parent.send(completion_action("first", "task-first")).await;
    parent
        .send(completion_action("second", "task-second"))
        .await;
    parent.send(completion_action("first", "task-first")).await;
    parent.ack(kv).await;
    parent.finish().await;

    assert_eq!(parent.turn_ended, 1);
    assert_completed_children(parent.state());
    assert_eq!(
        completion_messages(&store, "parent-conversation", "first").await,
        1
    );
    assert_eq!(
        completion_messages(&store, "parent-conversation", "second").await,
        1
    );
    assert_eq!(run_statuses(&store, "parent").await, ["completed"]);
    assert_eq!(provider.requests().len(), 3);
}

#[tokio::test]
async fn subagent_completion_without_subagent_id_falls_back_to_task_id_and_wakes_parent() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push_pending();
    provider.push_pending();
    provider.push(text_response("Both fallback children completed"));
    let registry = registry(store.clone(), provider.clone());
    let mut parent =
        Client::start_with_state(&registry, "parent-fallback", background_state()).await;

    let kv = parent.next_kv().await;
    let mut first = completion_action("first", "task-first");
    if let Some(pb::agent_client_message::Message::ConversationAction(ref mut conv)) = first.message
    {
        if let Some(pb::conversation_action::Action::BackgroundTaskCompletionAction(ref mut act)) =
            conv.action
        {
            act.completions[0].subagent_id = None;
        }
    }
    let mut second = completion_action("second", "task-second");
    if let Some(pb::agent_client_message::Message::ConversationAction(ref mut conv)) =
        second.message
    {
        if let Some(pb::conversation_action::Action::BackgroundTaskCompletionAction(ref mut act)) =
            conv.action
        {
            act.completions[0].subagent_id = Some(String::new());
            act.completions[0].tool_call_id = None;
        }
    }
    parent.send(first).await;
    parent.send(second).await;
    parent.ack(kv).await;
    parent.finish().await;

    assert_eq!(parent.turn_ended, 1);
    assert_completed_children(parent.state());
    assert_eq!(
        completion_messages(&store, "parent-conversation", "first").await,
        1
    );
    assert_eq!(
        completion_messages(&store, "parent-conversation", "second").await,
        1
    );
    assert_eq!(run_statuses(&store, "parent-fallback").await, ["completed"]);
}

#[tokio::test]
async fn completions_during_finalization_resume_once_with_terminal_statuses() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push(text_response("Waiting during finalization"));
    provider.push(text_response("Processed the queued results"));
    let registry = registry(store.clone(), provider.clone());
    let mut parent = Client::start_with_state(&registry, "parent", background_state()).await;
    parent.text("Waiting during finalization").await;
    // This KV belongs to the final checkpoint, after RunPhase became Finalizing.
    let kv = parent.next_kv().await;
    parent.send(completion_action("first", "task-first")).await;
    parent
        .send(completion_action("second", "task-second"))
        .await;
    parent.ack(kv).await;
    parent.finish().await;

    assert_eq!(parent.turn_ended, 1);
    assert_completed_children(parent.state());
    assert_eq!(
        completion_messages(&store, "parent-conversation", "first").await,
        1
    );
    assert_eq!(
        completion_messages(&store, "parent-conversation", "second").await,
        1
    );
    assert_eq!(
        run_statuses(&store, "parent").await,
        ["completed", "completed"]
    );
    assert_eq!(provider.requests().len(), 2);
}

#[tokio::test]
async fn forwarded_completion_finishes_the_active_parents_background_checkpoint() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    let release = provider.push_gated(text_response("Parent completed its current cycle"));
    provider.push(text_response("Parent used the forwarded result"));
    let registry = registry(store.clone(), provider.clone());
    let mut state = background_state();
    state
        .subagent_runs_by_parent_tool_call_id
        .retain(|tool_call_id, _| tool_call_id == "task-first");
    let mut parent = Client::start_with_state(&registry, "parent", state).await;
    while parent.checkpoint.is_none() {
        parent
            .next()
            .await
            .expect("parent ended before its initial checkpoint");
    }

    let handle = registry
        .get_or_create("forwarded-completion")
        .await
        .unwrap();
    let mut completion = Client {
        output: handle.subscribe(),
        handle,
        seqno: 0,
        checkpoint: None,
        turn_ended: 0,
    };
    let mut request = run_request("forwarded-completion", "parent-conversation", None);
    let Some(pb::agent_client_message::Message::RunRequest(request)) = request.message.as_mut()
    else {
        panic!("expected RunRequest");
    };
    let Some(pb::agent_client_message::Message::ConversationAction(action)) =
        completion_action("first", "task-first").message
    else {
        panic!("expected completion action");
    };
    request.action = Some(action);
    completion
        .send(pb::AgentClientMessage {
            message: Some(pb::agent_client_message::Message::RunRequest(
                request.clone(),
            )),
        })
        .await;
    let forwarded = tokio::spawn(async move { completion.finish().await });
    // InsertMessages waits for the current model cycle; keep the parent live
    // while the second transport prepares and submits the completion.
    tokio::time::sleep(Duration::from_millis(100)).await;
    release.notify_one();
    parent
        .final_checkpoint_after("Parent used the forwarded result")
        .await;

    let state = &parent.state().subagent_runs_by_parent_tool_call_id["task-first"];
    assert_eq!(state.status, pb::SubagentRunStatus::Success as i32);
    assert_eq!(state.detail.as_deref(), Some("first finished its work"));
    assert!(state.completed_timestamp_ms.is_some());
    parent.finish().await;
    forwarded.await.unwrap();
    assert_eq!(parent.turn_ended, 1);
    assert_eq!(provider.requests().len(), 2);
    assert_eq!(run_statuses(&store, "parent").await, ["completed"]);
    assert!(run_statuses(&store, "forwarded-completion")
        .await
        .is_empty());
    assert_eq!(
        completion_messages(&store, "parent-conversation", "first").await,
        1
    );
}

#[tokio::test]
async fn child_finishing_before_background_task_result_is_not_lost() {
    child_finishes_before_task_result(true).await;
}

#[tokio::test]
async fn synchronous_child_does_not_wake_parent_a_second_time() {
    child_finishes_before_task_result(false).await;
}

async fn child_finishes_before_task_result(background: bool) {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push(task_response(background));
    provider.push(text_response("Early child result"));
    if background {
        provider.push_pending();
    }
    provider.push(text_response("Parent finished"));
    let registry = registry(store.clone(), provider.clone());
    let mut parent = Client::start(&registry, "parent", "parent-conversation", None).await;
    let exec = parent.task_exec().await;
    let mut child = Client::start(
        &registry,
        "child-request",
        "child-agent",
        Some(TransportParent {
            request_id: "parent".into(),
            tool_call_id: "task-call".into(),
        }),
    )
    .await;
    child.finish().await;
    parent
        .send(task_success(exec, "child-agent", background))
        .await;
    parent.finish().await;

    assert_eq!(parent.turn_ended, 1);
    assert_eq!(
        completion_messages(&store, "parent-conversation", "child-agent").await,
        usize::from(background)
    );
    assert_eq!(run_statuses(&store, "parent").await, ["completed"]);
    assert_eq!(provider.requests().len(), if background { 4 } else { 3 });
    if background {
        let state = &parent.state().subagent_runs_by_parent_tool_call_id["task-call"];
        assert_eq!(state.status, pb::SubagentRunStatus::Success as i32);
        assert_eq!(state.detail.as_deref(), Some("Early child result"));
    } else {
        assert!(parent
            .state()
            .subagent_runs_by_parent_tool_call_id
            .is_empty());
    }
}

fn registry(store: Store, provider: fake_provider::FakeProvider) -> TransportRegistry {
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    TransportRegistry::new(store, Arc::new(provider), PromptCompiler::new(assets))
}

struct Client {
    handle: TransportHandle,
    output: tokio::sync::mpsc::Receiver<Bytes>,
    seqno: i64,
    checkpoint: Option<pb::ConversationStateStructure>,
    turn_ended: usize,
}

impl Client {
    async fn start(
        registry: &TransportRegistry,
        request_id: &str,
        conversation_id: &str,
        parent: Option<TransportParent>,
    ) -> Self {
        let handle = registry.get_or_create(request_id).await.unwrap();
        if let Some(parent) = parent {
            handle.set_parent(parent).unwrap();
        }
        let mut client = Self {
            output: handle.subscribe(),
            handle,
            seqno: 0,
            checkpoint: None,
            turn_ended: 0,
        };
        client
            .send(run_request(request_id, conversation_id, None))
            .await;
        client
    }

    async fn start_with_state(
        registry: &TransportRegistry,
        request_id: &str,
        state: pb::ConversationStateStructure,
    ) -> Self {
        let handle = registry.get_or_create(request_id).await.unwrap();
        let mut client = Self {
            output: handle.subscribe(),
            handle,
            seqno: 0,
            checkpoint: None,
            turn_ended: 0,
        };
        client
            .send(run_request(request_id, "parent-conversation", Some(state)))
            .await;
        client
    }

    async fn send(&mut self, message: pb::AgentClientMessage) {
        tokio::time::timeout(
            WAIT,
            self.handle.command(TransportCommand::Append {
                http_version: None,
                seqno: self.seqno,
                message: Box::new(message),
            }),
        )
        .await
        .expect("transport stopped accepting commands")
        .unwrap();
        self.seqno += 1;
    }

    async fn raw(&mut self) -> Option<pb::AgentServerMessage> {
        let frame = tokio::time::timeout(WAIT, self.output.recv())
            .await
            .expect("transport made no progress")
            .expect("transport closed before EndStream");
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            assert_eq!(payload.as_ref(), b"{}", "transport failed");
            return None;
        }
        let message = pb::AgentServerMessage::decode(payload).unwrap();
        match message.message.as_ref() {
            Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(state)) => {
                self.checkpoint = Some(state.clone());
            }
            Some(pb::agent_server_message::Message::InteractionUpdate(update))
                if matches!(
                    update.message,
                    Some(pb::interaction_update::Message::TurnEnded(_))
                ) =>
            {
                self.turn_ended += 1;
            }
            _ => {}
        }
        Some(message)
    }

    async fn next(&mut self) -> Option<pb::AgentServerMessage> {
        let message = self.raw().await?;
        match message.message.as_ref() {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => self.ack(kv.id).await,
            Some(pb::agent_server_message::Message::ExecServerMessage(exec))
                if matches!(
                    exec.message,
                    Some(pb::exec_server_message::Message::RequestContextArgs(_))
                ) =>
            {
                self.send(pb::AgentClientMessage {
                    message: Some(pb::agent_client_message::Message::ExecClientMessage(
                        pb::ExecClientMessage {
                            id: exec.id,
                            message: Some(pb::exec_client_message::Message::RequestContextResult(
                                pb::RequestContextResult {
                                    result: Some(pb::request_context_result::Result::Success(
                                        pb::RequestContextSuccess {
                                            request_context: Some(pb::RequestContext::default()),
                                            ..Default::default()
                                        },
                                    )),
                                },
                            )),
                            ..Default::default()
                        },
                    )),
                })
                .await;
            }
            _ => {}
        }
        Some(message)
    }

    async fn ack(&mut self, id: u32) {
        self.send(pb::AgentClientMessage {
            message: Some(pb::agent_client_message::Message::KvClientMessage(
                pb::KvClientMessage {
                    id,
                    message: Some(pb::kv_client_message::Message::SetBlobResult(
                        pb::SetBlobResult { error: None },
                    )),
                },
            )),
        })
        .await;
    }

    async fn next_kv(&mut self) -> u32 {
        tokio::time::timeout(WAIT, async {
            loop {
                let message = self
                    .raw()
                    .await
                    .expect("transport ended before KV checkpoint");
                if let Some(pb::agent_server_message::Message::KvServerMessage(kv)) =
                    message.message
                {
                    return kv.id;
                }
            }
        })
        .await
        .expect("KV checkpoint never arrived")
    }

    async fn task_exec(&mut self) -> u32 {
        tokio::time::timeout(WAIT, async {
            loop {
                let message = self.next().await.expect("transport ended before Task exec");
                if let Some(pb::agent_server_message::Message::ExecServerMessage(exec)) =
                    message.message
                {
                    if matches!(
                        exec.message,
                        Some(pb::exec_server_message::Message::SubagentArgs(_))
                    ) {
                        return exec.id;
                    }
                }
            }
        })
        .await
        .expect("Task exec never arrived")
    }

    async fn text(&mut self, expected: &str) {
        tokio::time::timeout(WAIT, async {
            loop {
                let message = self.next().await.expect("transport ended before response");
                if let Some(pb::agent_server_message::Message::InteractionUpdate(update)) = message.message {
                    if matches!(update.message, Some(pb::interaction_update::Message::TextDelta(delta)) if delta.text.contains(expected)) {
                        return;
                    }
                }
            }
        }).await.expect("response never arrived");
    }

    async fn final_checkpoint_after(&mut self, expected: &str) {
        self.text(expected).await;
        tokio::time::timeout(WAIT, async {
            loop {
                let message = self.next().await.expect("transport ended before final checkpoint");
                if matches!(message.message, Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(state)) if state.pending_tool_calls.is_empty()) {
                    return;
                }
            }
        }).await.expect("final checkpoint never arrived");
    }

    async fn finish(&mut self) {
        tokio::time::timeout(WAIT, async { while self.next().await.is_some() {} })
            .await
            .expect("transport did not finish");
    }

    fn state(&self) -> &pb::ConversationStateStructure {
        self.checkpoint
            .as_ref()
            .expect("transport emitted no checkpoint")
    }
}

fn run_request(
    request_id: &str,
    conversation_id: &str,
    state: Option<pb::ConversationStateStructure>,
) -> pb::AgentClientMessage {
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                conversation_id: Some(conversation_id.into()),
                run_id: Some(request_id.into()),
                requested_model: Some(pb::RequestedModel {
                    model_id: "test-model".into(),
                    ..Default::default()
                }),
                conversation_state: state,
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::UserMessageAction(
                        pb::UserMessageAction {
                            user_message: Some(pb::UserMessage {
                                text: "Start the work".into(),
                                message_id: format!("user-{request_id}"),
                                mode: pb::AgentMode::Multitask as i32,
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    }
}

fn task_response(background: bool) -> Vec<ModelEvent> {
    vec![
        ModelEvent::Start {
            model_call_id: "task-model-call".into(),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "task-call".into(),
            name: "Task".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: serde_json::json!({
                "description": "Inspect the child task",
                "prompt": "Find the answer",
                "subagent_type": "generalPurpose",
                "run_in_background": background,
            })
            .to_string(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]
}

fn text_response(text: &str) -> Vec<ModelEvent> {
    vec![
        ModelEvent::Start {
            model_call_id: text.into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta(text.into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]
}

fn task_success(id: u32, agent_id: &str, background: bool) -> pb::AgentClientMessage {
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::ExecClientMessage(
            pb::ExecClientMessage {
                id,
                message: Some(pb::exec_client_message::Message::SubagentResult(
                    pb::SubagentResult {
                        result: Some(pb::subagent_result::Result::Success(pb::SubagentSuccess {
                            agent_id: agent_id.into(),
                            background_reason: if background {
                                pb::SubagentBackgroundReason::AgentRequest as i32
                            } else {
                                pb::SubagentBackgroundReason::Unspecified as i32
                            },
                            ..Default::default()
                        })),
                    },
                )),
                ..Default::default()
            },
        )),
    }
}

fn completion_action(agent_id: &str, tool_call_id: &str) -> pb::AgentClientMessage {
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::ConversationAction(
            pb::ConversationAction {
                action: Some(
                    pb::conversation_action::Action::BackgroundTaskCompletionAction(
                        pb::BackgroundTaskCompletionAction {
                            completions: vec![pb::BackgroundTaskCompletion {
                                task_id: agent_id.into(),
                                kind: pb::BackgroundTaskKind::Subagent as i32,
                                status: pb::BackgroundTaskStatus::Success as i32,
                                title: format!("Result from {agent_id}"),
                                detail: Some(format!("{agent_id} finished its work")),
                                reason: pb::BackgroundTaskCompletionReason::TaskFinished as i32,
                                subagent_id: Some(agent_id.into()),
                                tool_call_id: Some(tool_call_id.into()),
                                ..Default::default()
                            }],
                        },
                    ),
                ),
                ..Default::default()
            },
        )),
    }
}

fn background_state() -> pb::ConversationStateStructure {
    pb::ConversationStateStructure {
        subagent_runs_by_parent_tool_call_id: [("first", "task-first"), ("second", "task-second")]
            .into_iter()
            .map(|(agent_id, tool_call_id)| {
                (
                    tool_call_id.into(),
                    pb::SubagentRunState {
                        parent_tool_call_id: tool_call_id.into(),
                        subagent_id: Some(agent_id.into()),
                        status: pb::SubagentRunStatus::Backgrounded as i32,
                        ..Default::default()
                    },
                )
            })
            .collect(),
        ..Default::default()
    }
}

fn assert_completed_children(state: &pb::ConversationStateStructure) {
    for tool_call_id in ["task-first", "task-second"] {
        let run = &state.subagent_runs_by_parent_tool_call_id[tool_call_id];
        assert_eq!(run.status, pb::SubagentRunStatus::Success as i32);
        assert!(run.completed_timestamp_ms.is_some());
        assert_eq!(
            run.completion_reason,
            Some(pb::BackgroundTaskCompletionReason::TaskFinished as i32)
        );
    }
}

async fn completion_messages(store: &Store, conversation_id: &str, agent_id: &str) -> usize {
    store
        .load_current_messages(&ConversationId::new(conversation_id))
        .await
        .unwrap()
        .iter()
        .filter(|message| {
            message
                .runtime_event_id
                .as_deref()
                .is_some_and(|id| id.starts_with("background-completed:"))
                && serde_json::to_string(&message.content)
                    .unwrap()
                    .contains(&format!("agent_id: {agent_id}"))
        })
        .count()
}

async fn run_statuses(store: &Store, request_id: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT status FROM runs WHERE cursor_request_id = ? ORDER BY created_at_ms, run_id",
    )
    .bind(request_id)
    .fetch_all(store.pool())
    .await
    .unwrap()
}
