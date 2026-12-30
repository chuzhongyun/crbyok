//! Verifies Conversation recovery and resumable checkpoint state.
#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crbyok_server::{
    cursor::{
        prompting::{PromptAssets, PromptCompiler},
        protocol::{connect, proto::agent::v1 as pb},
        TransportCommand, TransportRegistry,
    },
    model::ToolRoundId,
    provider::{FinishReason, ModelEvent},
    storage::BlobId,
};
use prost::Message;

#[tokio::test]
async fn checkpoint_dependencies_are_content_addressed_without_a_persistent_stream_outbox() {
    let (_directory, store) = fixtures::temp_store().await;
    let child = store.put_blob(b"message").await.unwrap();
    let root = store.put_blob(b"checkpoint").await.unwrap();
    assert_eq!(child, BlobId::digest(b"message"));
    assert_eq!(root, BlobId::digest(b"checkpoint"));
    assert_eq!(store.get_blob(&child).await.unwrap().unwrap(), b"message");
    assert_eq!(store.get_blob(&root).await.unwrap().unwrap(), b"checkpoint");

    let outbox: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'outbox'",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(outbox, 0);
}

#[tokio::test]
async fn eligible_pending_checkpoint_resumes_tools_before_the_next_model_call() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "model-1".into(),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "read-1".into(),
            name: "Read".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"path\":\"/tmp/a\"}".into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "model-2".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("resumed".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );

    let first = registry.get_or_create("first-run").await.unwrap();
    let mut first_output = first.subscribe();
    first
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(start_request()),
        })
        .await
        .unwrap();
    let mut first_seqno = 1;
    let mut sent_blob_ids = HashSet::new();
    let mut set_blobs = HashMap::new();
    let staged = loop {
        let server = next_message(&mut first_output).await;
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                if let Some(pb::kv_server_message::Message::SetBlobArgs(args)) = &kv.message {
                    sent_blob_ids.insert(args.blob_id.clone());
                    set_blobs.insert(args.blob_id.clone(), args.blob_data.clone());
                }
                acknowledge(&first, &mut first_seqno, kv.id).await;
            }
            Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(state))
                if state.pending_tool_calls.len() == 1 =>
            {
                break state;
            }
            _ => {}
        }
    };
    assert!(
        !sent_blob_ids.contains(
            BlobId::digest(&staged.encode_to_vec())
                .as_bytes()
                .as_slice()
        ),
        "ConversationStateStructure is inline and must not be sent as a Blob"
    );
    let staged_started_at_ms =
        serde_json::from_str::<serde_json::Value>(staged.pending_tool_calls.first().unwrap())
            .unwrap()["providerOptions"]["cursor"]["pendingToolCallStartedAtMs"]
            .as_u64()
            .unwrap();
    assert_eq!(provider.requests().len(), 1);
    first.disconnect().await;

    let resumed = registry.get_or_create("resumed-run").await.unwrap();
    let mut resumed_output = resumed.subscribe();
    let mut resumed_checkpoints = Vec::new();
    let mut resumed_set_blob_ids = HashSet::new();
    resumed
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(resume_request(staged.clone())),
        })
        .await
        .unwrap();
    let mut resumed_seqno = 1;
    let exec_id = loop {
        let server = next_message(&mut resumed_output).await;
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                if let Some(pb::kv_server_message::Message::SetBlobArgs(args)) = &kv.message {
                    resumed_set_blob_ids.insert(args.blob_id.clone());
                    set_blobs.insert(args.blob_id.clone(), args.blob_data.clone());
                }
                acknowledge(&resumed, &mut resumed_seqno, kv.id).await;
            }
            Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(state)) => {
                resumed_checkpoints.push(state);
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => break exec.id,
            _ => {}
        }
    };
    assert_eq!(
        provider.requests().len(),
        1,
        "resume must execute the pending batch before calling the model"
    );
    let resumed_run_id = store
        .active_run_for_cursor_request("resumed-run")
        .await
        .unwrap()
        .unwrap();
    let resumed_round = store
        .tool_round(&ToolRoundId::new(format!(
            "{}:round:resume",
            resumed_run_id.as_str()
        )))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed_round.created_at_ms, staged_started_at_ms);
    resumed
        .command(TransportCommand::Append {
            http_version: None,
            seqno: resumed_seqno,
            message: Box::new(read_result(exec_id)),
        })
        .await
        .unwrap();
    resumed_seqno += 1;

    let mut saw_settled_barrier_blob = false;
    let mut saw_settled_checkpoint = false;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), resumed_output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            break;
        }
        let server = pb::AgentServerMessage::decode(payload).unwrap();
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                if let Some(pb::kv_server_message::Message::SetBlobArgs(args)) = &kv.message {
                    resumed_set_blob_ids.insert(args.blob_id.clone());
                    set_blobs.insert(args.blob_id.clone(), args.blob_data.clone());
                }
                if !saw_settled_barrier_blob {
                    assert_eq!(
                        provider.requests().len(),
                        1,
                        "the next model call must wait for the settled Blob barrier"
                    );
                    saw_settled_barrier_blob = true;
                }
                acknowledge(&resumed, &mut resumed_seqno, kv.id).await;
            }
            Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(state)) => {
                if state.pending_tool_calls.is_empty() {
                    saw_settled_checkpoint = true;
                }
                resumed_checkpoints.push(state);
            }
            Some(pb::agent_server_message::Message::InteractionUpdate(update))
                if matches!(
                    update.message,
                    Some(pb::interaction_update::Message::TextDelta(_))
                ) =>
            {
                assert!(
                    saw_settled_checkpoint,
                    "the next model round must not become visible before settled checkpoint"
                );
            }
            _ => {}
        }
    }
    assert!(saw_settled_barrier_blob);
    assert!(saw_settled_checkpoint);
    assert!(staged
        .root_prompt_messages_json
        .iter()
        .all(|id| !resumed_set_blob_ids.contains(id)));
    assert_eq!(provider.requests().len(), 2);
    assert!(resumed_checkpoints
        .last()
        .unwrap()
        .read_paths
        .iter()
        .any(|path| path == "/tmp/a"));

    let mut previous_steps = Vec::new();
    let mut saw_completed_read = false;
    let mut turn_ids = Vec::new();
    let mut step_ids = Vec::new();
    for state in &resumed_checkpoints {
        let Some(turn_id) = state.turns.last() else {
            continue;
        };
        turn_ids.push(turn_id.clone());
        let turn = pb::ConversationTurnStructure::decode(set_blobs[turn_id].as_slice()).unwrap();
        let pb::conversation_turn_structure::Turn::AgentConversationTurn(turn) = turn.turn.unwrap()
        else {
            panic!("expected agent turn");
        };
        assert!(turn.steps.len() >= previous_steps.len());
        assert_eq!(
            previous_steps,
            turn.steps[..previous_steps.len()],
            "published Step BlobIDs must be an immutable prefix"
        );
        previous_steps = turn.steps.clone();
        for step_id in &turn.steps {
            step_ids.push(step_id.clone());
            let step = pb::ConversationStep::decode(set_blobs[step_id].as_slice()).unwrap();
            if let Some(pb::conversation_step::Message::ToolCall(call)) = step.message {
                if call.tool_call_id.as_deref() == Some("read-1") {
                    assert!(call.started_at_ms.is_some());
                    assert!(call.completed_at_ms.is_some());
                    saw_completed_read = true;
                }
            }
        }
    }
    assert!(
        saw_completed_read,
        "settled Turn must keep the typed result"
    );
    let staged_turn_id = staged.turns.last().unwrap();
    let final_turn_id = turn_ids.last().unwrap();
    assert!(
        store
            .get_blob(&BlobId::from_bytes(final_turn_id).unwrap())
            .await
            .unwrap()
            .is_some(),
        "latest Turn blob must remain persisted for resume"
    );
    for superseded_turn_id in turn_ids
        .iter()
        .filter(|id| *id != final_turn_id && *id != staged_turn_id)
    {
        assert!(
            store
                .get_blob(&BlobId::from_bytes(superseded_turn_id).unwrap())
                .await
                .unwrap()
                .is_none(),
            "superseded intermediate Turn blobs must be replaced"
        );
    }
    for step_id in step_ids {
        assert!(
            store
                .get_blob(&BlobId::from_bytes(&step_id).unwrap())
                .await
                .unwrap()
                .is_none(),
            "write-only ConversationStep blobs must not be persisted to SQLite"
        );
    }
}

#[tokio::test]
async fn recovery_rejects_a_kv_get_payload_whose_hash_does_not_match_the_blob_id() {
    let (_directory, store) = fixtures::temp_store().await;
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(fake_provider::FakeProvider::default()),
        PromptCompiler::new(assets),
    );
    let handle = registry.get_or_create("bad-blob-run").await.unwrap();
    let mut output = handle.subscribe();
    let expected = BlobId::digest(b"expected");
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(resume_request(pb::ConversationStateStructure {
                root_prompt_messages_json: vec![expected.as_bytes().to_vec()],
                mode: Some(pb::AgentMode::Agent as i32),
                ..Default::default()
            })),
        })
        .await
        .unwrap();

    let get_id = loop {
        let server = next_message(&mut output).await;
        if let Some(pb::agent_server_message::Message::KvServerMessage(kv)) = server.message {
            if matches!(
                kv.message,
                Some(pb::kv_server_message::Message::GetBlobArgs(_))
            ) {
                break kv.id;
            }
        }
    };
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 1,
            message: Box::new(pb::AgentClientMessage {
                message: Some(pb::agent_client_message::Message::KvClientMessage(
                    pb::KvClientMessage {
                        id: get_id,
                        message: Some(pb::kv_client_message::Message::GetBlobResult(
                            pb::GetBlobResult {
                                blob_data: Some(b"corrupt".to_vec()),
                                error: None,
                            },
                        )),
                    },
                )),
            }),
        })
        .await
        .unwrap();

    let error = loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            break serde_json::from_slice::<serde_json::Value>(&payload).unwrap();
        }
    };
    assert_eq!(error["error"]["code"], "invalid_argument");
    assert!(error["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Blob hash mismatch"));
}

#[tokio::test]
async fn turns_record_pre_turn_conversation_state_blob_and_role_first_root_json() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "model-turn-1".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("answer 1".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "model-turn-2".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("answer 2".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );

    let mut set_blobs = HashMap::new();
    let turn1_final = run_simple_turn(
        &registry,
        "rollback-turn-1",
        "rollback-conv",
        "msg-1",
        "first question",
        None,
        &mut set_blobs,
    )
    .await;
    assert_eq!(turn1_final.turns.len(), 1);

    let turn2_final = run_simple_turn(
        &registry,
        "rollback-turn-2",
        "rollback-conv",
        "msg-2",
        "second question",
        Some(turn1_final.clone()),
        &mut set_blobs,
    )
    .await;
    assert_eq!(turn2_final.turns.len(), 2);

    // Turn 0 UserMessage must point to an empty pre-turn ConversationStateStructure
    let turn0 =
        pb::ConversationTurnStructure::decode(set_blobs[&turn2_final.turns[0]].as_slice()).unwrap();
    let pb::conversation_turn_structure::Turn::AgentConversationTurn(turn0) = turn0.turn.unwrap()
    else {
        panic!("expected agent turn 0");
    };
    let user0 = pb::UserMessage::decode(set_blobs[&turn0.user_message].as_slice()).unwrap();
    assert_eq!(user0.conversation_state_blob_id.len(), 32);
    let state_before_turn0 = pb::ConversationStateStructure::decode(
        set_blobs[&user0.conversation_state_blob_id].as_slice(),
    )
    .unwrap();
    assert!(state_before_turn0.turns.is_empty());
    assert!(state_before_turn0.root_prompt_messages_json.is_empty());

    // Turn 1 UserMessage must point to turn1_final (matching molten's jpe() fast path)
    let turn1 =
        pb::ConversationTurnStructure::decode(set_blobs[&turn2_final.turns[1]].as_slice()).unwrap();
    let pb::conversation_turn_structure::Turn::AgentConversationTurn(turn1) = turn1.turn.unwrap()
    else {
        panic!("expected agent turn 1");
    };
    let user1 = pb::UserMessage::decode(set_blobs[&turn1.user_message].as_slice()).unwrap();
    assert_eq!(user1.conversation_state_blob_id.len(), 32);
    let state_before_turn1 = pb::ConversationStateStructure::decode(
        set_blobs[&user1.conversation_state_blob_id].as_slice(),
    )
    .unwrap();
    assert_eq!(state_before_turn1.turns, turn1_final.turns);
    assert_eq!(
        state_before_turn1.root_prompt_messages_json,
        turn1_final.root_prompt_messages_json
    );
    assert!(state_before_turn1.pending_tool_calls.is_empty());

    // Every root prompt message JSON blob must start with {"role":"..."
    assert!(turn2_final.root_prompt_messages_json.len() >= 5);
    for root_id in &turn2_final.root_prompt_messages_json {
        let raw = &set_blobs[root_id];
        let root: serde_json::Value = serde_json::from_slice(raw).unwrap();
        if root["role"] == "system" {
            assert!(root["content"].is_string());
        }
        assert!(
            raw.starts_with(br#"{"role":""#),
            "root prompt message must serialize role first: {}",
            String::from_utf8_lossy(raw)
        );
    }
}

async fn run_simple_turn(
    registry: &TransportRegistry,
    run_id: &str,
    conversation_id: &str,
    message_id: &str,
    text: &str,
    base_state: Option<pb::ConversationStateStructure>,
    set_blobs: &mut HashMap<Vec<u8>, Vec<u8>>,
) -> pb::ConversationStateStructure {
    let handle = registry.get_or_create(run_id).await.unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(pb::AgentClientMessage {
                message: Some(pb::agent_client_message::Message::RunRequest(
                    pb::AgentRunRequest {
                        action: Some(pb::ConversationAction {
                            action: Some(pb::conversation_action::Action::UserMessageAction(
                                pb::UserMessageAction {
                                    user_message: Some(pb::UserMessage {
                                        text: text.into(),
                                        message_id: message_id.into(),
                                        mode: pb::AgentMode::Agent as i32,
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                },
                            )),
                            ..Default::default()
                        }),
                        conversation_state: base_state,
                        conversation_id: Some(conversation_id.into()),
                        run_id: Some(run_id.into()),
                        requested_model: Some(pb::RequestedModel {
                            model_id: "test-model".into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )),
            }),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    let mut last_checkpoint = None;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            break;
        }
        let server = pb::AgentServerMessage::decode(payload).unwrap();
        match server.message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                if let Some(pb::kv_server_message::Message::SetBlobArgs(args)) = &kv.message {
                    set_blobs.insert(args.blob_id.clone(), args.blob_data.clone());
                }
                acknowledge(&handle, &mut seqno, kv.id).await;
            }
            Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(state)) => {
                last_checkpoint = Some(state);
            }
            _ => {}
        }
    }
    last_checkpoint.expect("turn should emit at least one checkpoint")
}

fn start_request() -> pb::AgentClientMessage {
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::UserMessageAction(
                        pb::UserMessageAction {
                            user_message: Some(pb::UserMessage {
                                text: "read".into(),
                                message_id: "user-1".into(),
                                mode: pb::AgentMode::Agent as i32,
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                }),
                conversation_id: Some("conversation".into()),
                run_id: Some("first-run".into()),
                requested_model: Some(pb::RequestedModel {
                    model_id: "test-model".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    }
}

fn resume_request(state: pb::ConversationStateStructure) -> pb::AgentClientMessage {
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::ResumeAction(
                        pb::ResumeAction::default(),
                    )),
                    ..Default::default()
                }),
                conversation_state: Some(state),
                conversation_id: Some("conversation".into()),
                run_id: Some("resumed-run".into()),
                requested_model: Some(pb::RequestedModel {
                    model_id: "test-model".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    }
}

fn read_result(id: u32) -> pb::AgentClientMessage {
    pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::ExecClientMessage(
            pb::ExecClientMessage {
                id,
                message: Some(pb::exec_client_message::Message::ReadResult(
                    pb::ReadResult {
                        result: Some(pb::read_result::Result::Success(pb::ReadSuccess {
                            path: "/tmp/a".into(),
                            output: Some(pb::read_success::Output::Content("value".into())),
                            ..Default::default()
                        })),
                    },
                )),
                ..Default::default()
            },
        )),
    }
}

async fn next_message(
    output: &mut tokio::sync::mpsc::Receiver<bytes::Bytes>,
) -> pb::AgentServerMessage {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), output.recv())
        .await
        .unwrap()
        .unwrap();
    let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
    assert_eq!(
        flags & connect::END_STREAM_FLAG,
        0,
        "unexpected EndStream: {}",
        String::from_utf8_lossy(&payload)
    );
    pb::AgentServerMessage::decode(payload).unwrap()
}

async fn acknowledge(handle: &crbyok_server::cursor::TransportHandle, seqno: &mut i64, id: u32) {
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: *seqno,
            message: Box::new(pb::AgentClientMessage {
                message: Some(pb::agent_client_message::Message::KvClientMessage(
                    pb::KvClientMessage {
                        id,
                        message: Some(pb::kv_client_message::Message::SetBlobResult(
                            pb::SetBlobResult { error: None },
                        )),
                    },
                )),
            }),
        })
        .await
        .unwrap();
    *seqno += 1;
}

#[tokio::test]
async fn native_goal_is_active_before_first_token_and_completes_on_the_resumed_stream() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    let ready = provider.push_gated(vec![
        ModelEvent::Start {
            model_call_id: "initial".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("checking".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "verify".into(),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "done".into(),
            name: "UpdateGoal".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: r#"{"status":"complete"}"#.into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "final".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("verified".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let mut state = None;
    for run in ["initial", "continue"] {
        let handle = registry.get_or_create(run).await.unwrap();
        let mut output = handle.subscribe();
        let mut client = start_request();
        let Some(pb::agent_client_message::Message::RunRequest(request)) = &mut client.message
        else {
            unreachable!()
        };
        request.agent_session_id = Some("session".into());
        request.run_id = Some(run.into());
        request.conversation_state = state.take();
        let action = request.action.as_mut().unwrap();
        if run == "initial" {
            let Some(pb::conversation_action::Action::UserMessageAction(user)) = &mut action.action
            else {
                unreachable!()
            };
            user.user_message.as_mut().unwrap().text = "/goal verify storage".into();
        } else {
            action.action = Some(pb::conversation_action::Action::GoalContinuationAction(
                Default::default(),
            ));
            action.request_context_parts = Some(Default::default());
        }
        handle
            .command(TransportCommand::Append {
                http_version: None,
                seqno: 0,
                message: Box::new(client),
            })
            .await
            .unwrap();
        let mut seqno = 1;
        loop {
            let frame = tokio::time::timeout(std::time::Duration::from_secs(5), output.recv())
                .await
                .unwrap()
                .unwrap();
            let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
            if flags & connect::END_STREAM_FLAG != 0 {
                assert_eq!(payload.as_ref(), b"{}");
                break;
            }
            match pb::AgentServerMessage::decode(payload).unwrap().message {
                Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                    acknowledge(&handle, &mut seqno, kv.id).await
                }
                Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(next)) => {
                    let goal = next.goal_state.as_ref().unwrap();
                    assert_eq!(goal.objective, "verify storage");
                    assert_eq!(goal.agent_session_id.as_deref(), Some("session"));
                    if run == "initial" && state.is_none() {
                        assert_eq!(goal.status(), pb::GoalStatus::Active);
                        assert!(goal.last_accrued_at_ms.is_some());
                        ready.notify_one();
                    }
                    state = Some(next);
                }
                _ => {}
            }
        }
    }
    let goal = state.unwrap().goal_state.unwrap();
    assert_eq!(goal.status(), pb::GoalStatus::Complete);
    assert_eq!(goal.continuation_count, 1);
    let requests = provider.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].prompt, requests[1].prompt);
    assert!(requests[0]
        .prompt
        .tools
        .iter()
        .any(|t| t.name == "UpdateGoal"));
    assert!(requests[1].history.starts_with(&requests[0].history));
}

#[tokio::test]
async fn goal_controls_preserve_the_original_roots_without_calling_a_provider() {
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let mut state = pb::ConversationStateStructure {
        root_prompt_messages_json: vec![vec![8; 32]],
        turns: vec![vec![9; 32]],
        goal_state: Some(pb::GoalState {
            conversation_id: "controls".into(),
            goal_id: uuid::Uuid::new_v4().to_string(),
            objective: "verify".into(),
            status: pb::GoalStatus::Active as i32,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut blobs = HashMap::new();
    for (action, status) in [
        ("pause", Some(pb::GoalStatus::Paused)),
        ("status", Some(pb::GoalStatus::Paused)),
        ("resume", Some(pb::GoalStatus::Active)),
        ("clear", None),
    ] {
        let next = run_simple_turn(
            &registry,
            action,
            "controls",
            action,
            &format!("/goal {action}"),
            Some(state.clone()),
            &mut blobs,
        )
        .await;
        assert_eq!(
            next.root_prompt_messages_json,
            state.root_prompt_messages_json
        );
        assert_eq!(next.turns, state.turns);
        assert_eq!(next.goal_state.as_ref().map(pb::GoalState::status), status);
        state = next;
    }
    assert!(provider.requests().is_empty());
}

#[tokio::test]
async fn repeated_input_with_committed_roots_keeps_provider_history() {
    let (_dir, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    for answer in ["first", "continued"] {
        provider.push(vec![
            ModelEvent::Start {
                model_call_id: answer.into(),
            },
            ModelEvent::TextStart,
            ModelEvent::TextDelta(answer.into()),
            ModelEvent::TextEnd,
            ModelEvent::Done(FinishReason::Stop),
        ]);
    }
    let assets =
        PromptAssets::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"))
            .unwrap();
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let mut blobs = HashMap::new();
    let mut first = run_simple_turn(
        &registry,
        "retry-one",
        "retry-conv",
        "same",
        "question",
        None,
        &mut blobs,
    )
    .await;
    // Extend the committed turn to the incident's 171 roots. Each pair
    // is a settled tool, never a pending action to be dispatched again.
    while first.root_prompt_messages_json.len() + 1 < 171 {
        let n = first.root_prompt_messages_json.len();
        let call = format!("read-{n}");
        for root in [
            serde_json::json!({"role":"assistant","id":format!("assistant-{n}"),"content":[{"type":"tool-call","toolCallId":call,"toolName":"Read","args":{"path":"fixture"}}]}),
            serde_json::json!({"role":"tool","id":call,"content":[{"type":"tool-result","toolCallId":call,"toolName":"Read","result":"done"}]}),
        ] {
            let blob = store
                .put_blob(&serde_json::to_vec(&root).unwrap())
                .await
                .unwrap();
            first
                .root_prompt_messages_json
                .push(blob.as_bytes().to_vec());
        }
    }
    if first.root_prompt_messages_json.len() < 171 {
        let blob = store
            .put_blob(
                br#"{"role":"assistant","id":"tail","content":[{"type":"text","text":"summary"}]}"#,
            )
            .await
            .unwrap();
        first
            .root_prompt_messages_json
            .push(blob.as_bytes().to_vec());
    }
    assert_eq!(first.root_prompt_messages_json.len(), 171);
    registry.shutdown().await;
    drop(registry);
    let config_path = store.configuration_path().to_owned();
    let runtime_path = store.database_path().to_owned();
    store.pool().close().await;
    store.configuration_pool().close().await;
    drop(store);
    // No actor, in-memory input binding, or live connection survives this point.
    let reopened = crbyok_server::storage::Store::connect_databases_with_vault(
        &format!("sqlite://{}", config_path.display()),
        &format!("sqlite://{}", runtime_path.display()),
        Arc::new(crbyok_server::secrets::MemoryVault::default()),
    )
    .await
    .unwrap();
    let registry = TransportRegistry::new(
        reopened,
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let second = run_simple_turn(
        &registry,
        "retry-two",
        "retry-conv",
        "same",
        "question",
        Some(first.clone()),
        &mut blobs,
    )
    .await;
    assert!(second
        .root_prompt_messages_json
        .starts_with(&first.root_prompt_messages_json));
    assert!(second.root_prompt_messages_json.len() > first.root_prompt_messages_json.len());
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].history.starts_with(&requests[0].history));
    registry.shutdown().await;
}

#[tokio::test]
async fn six_roots_only_request_the_four_missing_blobs_in_order() {
    let (_dir, store) = fixtures::temp_store().await;
    let mut roots = Vec::new();
    let mut missing = Vec::new();
    for index in 0..6 {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "role":if index==0 {"system"} else {"user"},
            "content":format!("ordered-root-{index}")
        }))
        .unwrap();
        let digest = BlobId::digest(&bytes).as_bytes().to_vec();
        roots.push(digest.clone());
        if matches!(index, 0 | 3) {
            store.put_blob(&bytes).await.unwrap();
        } else {
            missing.push((digest, bytes));
        }
    }
    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "ordered".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("answer".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let assets =
        PromptAssets::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"))
            .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(assets),
    );
    let handle = registry.get_or_create("missing-four").await.unwrap();
    let mut output = handle.subscribe();
    let mut request = start_request();
    let Some(pb::agent_client_message::Message::RunRequest(run)) = &mut request.message else {
        unreachable!()
    };
    run.conversation_state = Some(pb::ConversationStateStructure {
        root_prompt_messages_json: roots,
        ..Default::default()
    });
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(request),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    let mut expected = missing.into_iter();
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        if frame[0] == 2 {
            assert_eq!(std::str::from_utf8(&frame[5..]).unwrap(), "{}");
            break;
        }
        if let Some(pb::agent_server_message::Message::KvServerMessage(kv)) =
            pb::AgentServerMessage::decode(&frame[5..]).unwrap().message
        {
            if let Some(pb::kv_server_message::Message::GetBlobArgs(args)) = kv.message {
                let (digest, bytes) = expected.next().expect("unexpected KV GET");
                assert_eq!(args.blob_id, digest);
                handle
                    .command(TransportCommand::Append {
                        http_version: None,
                        seqno,
                        message: Box::new(pb::AgentClientMessage {
                            message: Some(pb::agent_client_message::Message::KvClientMessage(
                                pb::KvClientMessage {
                                    id: kv.id,
                                    message: Some(pb::kv_client_message::Message::GetBlobResult(
                                        pb::GetBlobResult {
                                            blob_data: Some(bytes),
                                            error: None,
                                        },
                                    )),
                                },
                            )),
                        }),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            } else {
                acknowledge(&handle, &mut seqno, kv.id).await;
            }
        }
    }
    assert_eq!(expected.len(), 0);
    let requests = provider.requests();
    assert_eq!(requests.len(), 1);
    let history = serde_json::to_string(&requests[0].history).unwrap();
    let positions = (1..6)
        .map(|n| history.find(&format!("ordered-root-{n}")).unwrap())
        .collect::<Vec<_>>();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    registry.shutdown().await;
}

#[tokio::test]
async fn forked_images_and_multiple_signatures_survive_restart_and_text_follow_up() {
    use crbyok_server::model::{ContentPart, ProjectedContent};
    use serde_json::json;
    let (_directory, store) = fixtures::temp_store().await;
    let provider = fake_provider::FakeProvider::default();
    for answer in ["first reply", "second reply"] {
        provider.push(vec![
            ModelEvent::Start {
                model_call_id: answer.into(),
            },
            ModelEvent::TextStart,
            ModelEvent::TextDelta(answer.into()),
            ModelEvent::TextEnd,
            ModelEvent::Done(FinishReason::Stop),
        ]);
    }
    let mut state = pb::ConversationStateStructure::default();
    for value in [
        json!({"role":"system","content":"original instructions"}),
        json!({"role":"user","content":[{"type":"image","image":{"__type":"Uint8Array","hex":"010203"},"mimeType":"image/png"},{"type":"text","text":"describe"}]}),
        json!({"role":"assistant","content":[{"type":"reasoning","text":"a","signature":"opaque1"},{"type":"reasoning","text":"b","signature":"opaque2"},{"type":"tool-call","toolCallId":"read","toolName":"Read","args":{"path":"test"}}]}),
        json!({"role":"tool","content":[{"type":"tool-result","toolName":"Read","toolCallId":"read","result":"done","experimental_content":[{"type":"text","text":"done"},{"type":"image","data":"BAUG","mimeType":"image/jpeg"},{"type":"image","image":"data:image/png;base64,BwgJ"}]}]}),
    ] {
        let id = store
            .put_blob(&serde_json::to_vec(&value).unwrap())
            .await
            .unwrap();
        state.root_prompt_messages_json.push(id.as_bytes().to_vec());
    }
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let mut blobs = HashMap::new();
    let first = run_simple_turn(
        &registry,
        "fork-1",
        "fork",
        "first",
        "text follow up",
        Some(state.clone()),
        &mut blobs,
    )
    .await;
    assert_eq!(
        first.root_prompt_messages_json[1..4],
        state.root_prompt_messages_json[1..4]
    );
    registry.shutdown().await;
    drop(registry);
    let config = store.configuration_path().to_owned();
    let runtime = store.database_path().to_owned();
    store.pool().close().await;
    store.configuration_pool().close().await;
    drop(store);
    let store = crbyok_server::storage::Store::connect_databases_with_vault(
        &format!("sqlite://{}", config.display()),
        &format!("sqlite://{}", runtime.display()),
        Arc::new(crbyok_server::secrets::MemoryVault::default()),
    )
    .await
    .unwrap();
    let registry = TransportRegistry::new(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    run_simple_turn(
        &registry,
        "fork-2",
        "fork",
        "second",
        "continue",
        Some(first),
        &mut blobs,
    )
    .await;
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].history.starts_with(&requests[0].history));
    for request in requests {
        let mut images = Vec::new();
        for message in request.history.iter() {
            let parts = match &message.content {
                ProjectedContent::Parts(p) => p,
                ProjectedContent::ToolResult(t) => {
                    assert_eq!(t.call_id, "read");
                    &t.provider_parts
                }
                _ => continue,
            };
            for part in parts {
                if let ContentPart::Image { data, mime_type } = part {
                    images.push((mime_type.as_str(), data.clone()));
                }
            }
        }
        assert_eq!(
            images,
            vec![
                ("image/png", vec![1, 2, 3]),
                ("image/jpeg", vec![4, 5, 6]),
                ("image/png", vec![7, 8, 9])
            ]
        );
    }
    registry.shutdown().await;
}

#[tokio::test]
async fn read_image_blob_round_trips_through_cursor_tool_result() {
    use crbyok_server::{
        cursor::checkpoint::messages,
        model::{
            CanonicalMessage, ContentPart, MessageContent, Origin, Role, ToolImageReference,
            ToolResultContent,
        },
    };
    let (_dir, store) = fixtures::temp_store().await;
    let image = crbyok_server::storage::BlobId::digest(&[10, 20, 30]);
    let result = CanonicalMessage {
        message_id: "read-attachment".into(),
        role: Role::Tool,
        origin: Origin::Tool,
        runtime_event_id: None,
        content: MessageContent::ToolResult(ToolResultContent {
            call_id: "read".into(),
            name: "Read".into(),
            content: "description".into(),
            is_error: false,
            image: Some(ToolImageReference {
                blob_id: image.to_base64(),
                mime_type: "image/png".into(),
                path: "image.png".into(),
            }),
            provider_parts: vec![],
        }),
    };
    let error = messages::stable_messages(&store, "", std::slice::from_ref(&result), "test")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Read image Blob is missing"));
    store.put_blob(&[10, 20, 30]).await.unwrap();
    let roots = messages::stable_messages(&store, "", &[result], "test")
        .await
        .unwrap();
    let decoded = messages::decode(&roots[0], "restored".into()).unwrap();
    let MessageContent::ToolResult(tool) = &decoded.content else {
        panic!("expected tool result")
    };
    assert_eq!(
        tool.provider_parts,
        [
            ContentPart::Text {
                text: "description".into()
            },
            ContentPart::Image {
                mime_type: "image/png".into(),
                data: vec![10, 20, 30]
            }
        ]
    );
    let encoded = messages::stable_messages(&store, "", &[decoded], "test")
        .await
        .unwrap();
    assert_eq!(roots, encoded);
}

#[test]
fn invalid_cursor_image_hex_is_rejected_without_logging_the_content() {
    let root = br#"{"role":"user","content":[{"type":"image","image":{"__type":"Uint8Array","hex":"private-image-content"},"mimeType":"image/png"}]}"#;
    let error = crbyok_server::cursor::checkpoint::messages::decode(root, "invalid".into())
        .unwrap_err()
        .to_string();
    assert!(error.contains("part 1") && error.contains("hex"));
    assert!(!error.contains("private-image-content"));
}
