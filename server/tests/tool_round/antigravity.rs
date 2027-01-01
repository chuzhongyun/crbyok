//! End-to-end Cursor → local ACP → Cursor, using isolated plugin data and a scripted CLI.
use super::*;
use crbyok_server::plugin::{marketplace, PluginRegistry, PluginRuntime, PluginSettingsPatch};
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn antigravity_subagent_and_direct_cursor_chat_are_independent() {
    let dir = tempfile::tempdir().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "antigravity::isolated_worker",
            "--ignored",
            "--nocapture",
        ])
        .env("CRBYOK_DATA_DIR", dir.path())
        .env("CRBYOK_TEST_ACP_ROOT", dir.path())
        .status()
        .unwrap();
    assert!(status.success());
    assert!(dir.path().join("verified").exists());
}

#[tokio::test]
#[ignore = "run by the parent test in a fresh process with an isolated data directory"]
async fn isolated_worker() {
    let root = std::path::PathBuf::from(std::env::var_os("CRBYOK_TEST_ACP_ROOT").unwrap());
    assert_eq!(root, crbyok_server::config::managed_data_dir().unwrap());
    let (_dir, store) = fixtures::temp_store().await;
    let plugins = PluginRegistry::managed(
        store.clone(),
        PluginRuntime::managed().unwrap(),
        "2.0.9-beta.4".into(),
    )
    .unwrap();
    let id = "dev.crbyok.antigravity-acp";
    marketplace::install_or_update(
        &store,
        &plugins,
        serde_json::from_value(json!({"source":"builtin","id":id})).unwrap(),
    )
    .await
    .unwrap();
    assert!(plugins.plugin(id).await.unwrap().enabled_clients.is_empty());
    plugins
        .update_plugin_settings(
            id,
            PluginSettingsPatch {
                enabled_clients: Some(vec![control_api::HarnessClient::Cursor]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(plugins.configured_models().await.is_empty());

    let versions: serde_json::Value = serde_json::from_str(include_str!(
        "../../plugins/build-in/antigravity-acp/cli.json"
    ))
    .unwrap();
    let bin = root
        .join("plugins/runtime/antigravity/bin")
        .join(versions["linux_amd64"]["version"].as_str().unwrap());
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("antigravity");
    fs::write(&cli,r#"#!/bin/sh
set -eu
test "$1" = "acp"
read -r init
echo '{"id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}}'
read -r session
echo '{"id":2,"result":{"sessionId":"test","configOptions":[{"id":"model","currentValue":"delegate-model"}]}}'
read -r task
case "$task" in *"review patch"*) ;; *) exit 1 ;; esac
echo '{"method":"session/update","params":{"sessionId":"test","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Patch reviewed."}}}}'
echo '{"id":3,"result":{"stopReason":"end_turn"}}'
read -r end
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();

    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start{model_call_id:"parent".into()},
        ModelEvent::ToolCallStart{index:0,call_id:"delegate".into(),name:"Task".into()},
        ModelEvent::ToolCallArgumentsDelta{index:0,delta:json!({"description":"Review","subagent_type":"antigravity","prompt":"review patch"}).to_string()},
        ModelEvent::ToolCallEnd{index:0},
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "parent-again".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("done".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let registry = TransportRegistry::with_plugins(
        store,
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
        Default::default(),
        plugins.clone(),
        root.join("rules"),
    );
    let handle = registry.get_or_create("delegate").await.unwrap();
    let mut output = handle.subscribe();
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(client_run()),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(15), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            break;
        }
        match pb::AgentServerMessage::decode(payload).unwrap().message {
            Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                handle
                    .command(TransportCommand::Append {
                        http_version: None,
                        seqno,
                        message: Box::new(kv_ack(kv.id)),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(pb::agent_server_message::Message::ExecServerMessage(_)) => {
                panic!("delegated task leaked to native Cursor exec")
            }
            _ => {}
        }
    }
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    let task = requests[0]
        .prompt
        .tools
        .iter()
        .find(|t| t.name == "Task")
        .unwrap();
    assert!(task.parameters["properties"]["subagent_type"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "antigravity"));
    assert_eq!(requests[0].prompt, requests[1].prompt);
    assert!(requests[1].history.starts_with(&requests[0].history));
    let report = requests[1]
        .history
        .iter()
        .find_map(|m| match &m.content {
            ProjectedContent::ToolResult(result) => Some(result),
            _ => None,
        })
        .unwrap();
    assert_eq!(report.content, "Patch reviewed.");
    assert!(!report.is_error);
    let records = registry.store().llm_calls(10).await.unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].model_id, "delegate-model");
    assert!(records[0].call_id.starts_with("acp:delegate:"));
    assert_eq!(records[0].status, "completed");
    registry.store().set_detailed_logging(true).await.unwrap();
    direct_chat(&registry, &plugins, id, &cli, &provider).await;
    assert_eq!(provider.requests().len(), 5);
    profile_switch(&plugins, &cli, registry.store()).await;
    fs::write(root.join("verified"), "ok").unwrap();
}

// Direct ACP is separately opt-in, never a configured inference provider.
async fn direct_chat(
    registry: &TransportRegistry,
    plugins: &PluginRegistry,
    id: &str,
    cli: &std::path::Path,
    provider: &fake_provider::FakeProvider,
) {
    assert_eq!(plugins.plugin(id).await.unwrap().cursor_acp, Some(false));
    fs::write(cli, r#"#!/bin/sh
set -eu
read -r init
echo '{"id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}}'
read -r session
echo '{"id":2,"result":{"sessionId":"chat","configOptions":[{"id":"model","currentValue":"test","options":[{"name":"Test Model","value":"test"}]},{"id":"thought_level","currentValue":"high","options":[{"value":"low"},{"value":"high"}]}]}}'
read -r config
case "$config" in *session/set_config_option*thought_level*low*) ;; *) exit 1 ;; esac
echo '{"id":3,"result":{"configOptions":[{"id":"model","currentValue":"test","options":[{"name":"Test Model","value":"test"}]},{"id":"thought_level","currentValue":"low","options":[{"value":"low"},{"value":"high"}]}]}}'
for n in 4 5 6; do
  read -r task
  case "$task" in
    *"private thought"*|*"old-selected-code"*) exit 1 ;;
    *"cancel now"*) break ;;
    *"read it after restart"*) case "$task" in *"custom answer 1"*"read it once more"*) ;; *) exit 1 ;; esac ;;
  esac
  case "$task" in *session/prompt*"read it"*) ;; *) exit 1 ;; esac
  echo '{"method":"session/update","params":{"sessionId":"chat","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"reply-'$n'"}}}}'
  echo '{"id":'$n',"result":{"stopReason":"end_turn","usage":{"inputTokens":10,"outputTokens":2,"totalTokens":12}}}'
done
echo '{"method":"session/update","params":{"sessionId":"chat","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"in progress"}}}}'
read -r end
"#).unwrap();
    assert_catalog(registry, ACP, false).await;
    plugins
        .update_plugin_settings(
            id,
            PluginSettingsPatch {
                cursor_acp: Some(true),
                enabled_clients: Some(vec![]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    check_visibility(registry, plugins, id, ACP).await;
    assert!(plugins.configured_models().await.is_empty());
    let mut blobs = BTreeMap::new();
    let mut previous = None;
    for n in 4..=5 {
        let (state, text) = chat_turn(
            &mut blobs,
            registry,
            &format!("direct-{n}"),
            ACP,
            if n == 4 { "read it 1145" } else { "read it" },
            previous.as_ref(),
        )
        .await;
        assert_eq!(state.root_prompt_messages_json.len(), 1 + (n - 3) * 2);
        previous = Some(state);
        assert_eq!(text, format!("reply-{n}"));
    }
    let store = registry.store();
    let calls = store.llm_calls(10).await.unwrap();
    assert_eq!(calls.len(), 3, "catalog discovery must not create calls");
    let direct: Vec<_> = calls
        .iter()
        .filter(|c| c.call_id.starts_with("acp:cursor:"))
        .collect();
    assert_eq!(direct.len(), 2);
    for call in direct {
        assert_eq!(call.conversation_id, "acp-chat");
        assert_eq!(call.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(call.total_tokens, Some(12));
        assert_eq!(call.model_id, "test");
        assert_eq!(call.status, "completed");
        assert!(call.ttft_ms.is_some());
        let req = store
            .llm_call_request(&call.call_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            req.body["prompt"][0]["text"],
            if call.run_id == "direct-4" {
                "read it 1145"
            } else {
                "read it"
            }
        );
        assert!(req.body.get("sessionId").is_none());
        assert_eq!(
            store.llm_call_chunks(&call.call_id).await.unwrap()[0].data,
            call.run_id.replace("direct-", "reply-")
        );
    }
    let previous = previous.unwrap();
    for n in 1..=2 {
        provider.push(vec![
            ModelEvent::Start {
                model_call_id: format!("custom-{n}"),
            },
            ModelEvent::ThinkingStart,
            ModelEvent::ThinkingDelta("private thought".into()),
            ModelEvent::ThinkingEnd,
            ModelEvent::TextStart,
            ModelEvent::TextDelta(format!("custom answer {n}")),
            ModelEvent::TextEnd,
            ModelEvent::Done(FinishReason::Stop),
        ]);
    }
    let (custom, _) = chat_turn(
        &mut blobs,
        registry,
        "custom-1",
        "test-model",
        "remember 2207",
        Some(&previous),
    )
    .await;
    let requests = provider.requests();
    let first = &requests[2];
    assert!(
        matches!(&first.history[0].content, ProjectedContent::Parts(parts)
        if matches!(parts.as_slice(), [crbyok_server::model::ContentPart::Text{text}] if text == "read it 1145"))
    );
    assert!(
        matches!(&first.history[1].content, ProjectedContent::Assistant{text,..} if text == "reply-4")
    );
    // Both switches must be observed even though the Cursor conversation id never changes.
    let (back, reply) = chat_turn(
        &mut blobs,
        registry,
        "back",
        ACP,
        "read it again",
        Some(&custom),
    )
    .await;
    assert_eq!(reply, "reply-4");
    assert!(back
        .root_prompt_messages_json
        .starts_with(&custom.root_prompt_messages_json));
    let (continued, reply) = chat_turn(
        &mut blobs,
        registry,
        "continued",
        ACP,
        "read it once more",
        Some(&back),
    )
    .await;
    assert_eq!(reply, "reply-5");
    chat_turn(
        &mut blobs,
        registry,
        "custom-2",
        "test-model",
        "check again",
        Some(&continued),
    )
    .await;
    let requests = provider.requests();
    let second = &requests[3];
    assert_eq!(first.prompt, second.prompt);
    assert!(second.history.starts_with(&first.history));
    assert_eq!(
        second
            .history
            .iter()
            .filter(|m| m.message_id.starts_with("request-context:"))
            .count(),
        first
            .history
            .iter()
            .filter(|m| m.message_id.starts_with("request-context:"))
            .count()
    );
    let recorded = |id: &'static str| async move {
        let call = store
            .llm_calls(20)
            .await
            .unwrap()
            .into_iter()
            .find(|call| call.run_id == id)
            .unwrap();
        store
            .llm_call_request(&call.call_id)
            .await
            .unwrap()
            .unwrap()
            .body["prompt"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let prompt = recorded("back").await;
    assert!(
        prompt.contains("reply-5") && prompt.contains("custom answer 1"),
        "{prompt:?}"
    );
    assert_eq!(prompt.matches("remember 2207").count(), 1);
    assert!(prompt.ends_with("read it again"));
    assert!(!prompt.contains("<user_query>"));
    assert_eq!(recorded("continued").await, "read it once more");

    // Rewind to an earlier checkpoint. No message from the discarded branch may leak.
    let (branch, response) = chat_turn(
        &mut blobs,
        registry,
        "branch",
        ACP,
        "read it branch",
        Some(&previous),
    )
    .await;
    assert_eq!(response, "reply-4");
    let prompt = recorded("branch").await;
    assert!(prompt.contains("reply-5"));
    assert!(prompt.contains("1145"));
    assert!(!prompt.contains("2207"));
    cancel_active_chat(registry, branch).await;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if store
                .llm_calls(10)
                .await
                .unwrap()
                .iter()
                .any(|c| c.status == "cancelled" && c.call_id.starts_with("acp:cursor:"))
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    // A new registry has no live sessions. Recovery uses only Cursor blobs
    // and still works with call details disabled.
    store.set_detailed_logging(false).await.unwrap();
    let fresh = TransportRegistry::with_plugins(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
        Default::default(),
        PluginRegistry::managed(
            store.clone(),
            PluginRuntime::managed().unwrap(),
            "2.0.9-beta.4".into(),
        )
        .unwrap(),
        crbyok_server::config::managed_data_dir()
            .unwrap()
            .join("rules"),
    );
    let (_, reply) = chat_turn(
        &mut blobs,
        &fresh,
        "restarted",
        ACP,
        "read it after restart",
        Some(&continued),
    )
    .await;
    assert_eq!(reply, "reply-4");
    drop(fresh);
    plugins
        .update_plugin_settings(
            id,
            PluginSettingsPatch {
                cursor_acp: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_catalog(registry, ACP, false).await;
    install_codex(plugins, registry).await;
    let (codex, reply) = chat_turn(
        &mut blobs,
        registry,
        "codex-1",
        CODEX,
        "ask codex",
        Some(&custom),
    )
    .await;
    assert_eq!(reply, "Codex answer");
    // Hiding and restoring a model must not interrupt a live App Server thread.
    check_visibility(registry, plugins, "dev.crbyok.codex-plan", CODEX).await;
    let (next, reply) = chat_turn(
        &mut blobs,
        registry,
        "codex-2",
        CODEX,
        "next turn",
        Some(&codex),
    )
    .await;
    assert_eq!(reply, "continued answer");
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "after".into(),
        },
        ModelEvent::TextStart,
        ModelEvent::TextDelta("after Codex".into()),
        ModelEvent::TextEnd,
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let (after, _) = chat_turn(
        &mut blobs,
        registry,
        "after-codex",
        "test-model",
        "continue",
        Some(&next),
    )
    .await;
    let requests = provider.requests();
    let history = &requests.last().unwrap().history;
    for answer in ["Codex answer", "continued answer"] {
        assert_eq!(
            history
                .iter()
                .filter(
                    |m| matches!(&m.content,ProjectedContent::Assistant{text,..} if text==answer)
                )
                .count(),
            1
        );
    }
    let (_, reply) = chat_turn(
        &mut blobs,
        registry,
        "codex-3",
        CODEX,
        "return to codex",
        Some(&after),
    )
    .await;
    assert_eq!(reply, "Codex answer");
    let calls = store.llm_calls(30).await.unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.model_hash.as_deref() == Some(CODEX)
                && c.status == "completed"
                && c.reasoning_effort.as_deref() == Some("low"))
            .count(),
        3
    );
}

const CODEX: &str = "app-server:codex:test";

async fn install_codex(plugins: &PluginRegistry, registry: &TransportRegistry) {
    let root = crbyok_server::config::managed_data_dir().unwrap();
    let id = "dev.crbyok.codex-plan";
    marketplace::install_or_update(
        registry.store(),
        plugins,
        serde_json::from_value(json!({"source":"builtin","id":id})).unwrap(),
    )
    .await
    .unwrap();
    let data = root.join("plugins/data").join(id);
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("resources-chatgpt-plan.json"),json!([{
        "id":"one","key":"one","state":{"status":"ready"},"preferred":true,"created_at_ms":1,"updated_at_ms":1,
        "private_data":{"accessToken":"dummy-test","expiresAtMs":4102444800000_i64,"scopes":["resource.invoke","chatgpt.tokens.use.direct"]}
    }]).to_string()).unwrap();
    plugins
        .update_plugin_settings(
            id,
            PluginSettingsPatch {
                cursor_acp: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(plugins.configured_models().await.is_empty());
    let versions: serde_json::Value =
        serde_json::from_str(include_str!("../../plugins/build-in/codex-plan/cli.json")).unwrap();
    let bin = root
        .join("plugins/runtime/codex/bin")
        .join(versions["linux_amd64"]["version"].as_str().unwrap());
    fs::create_dir_all(&bin).unwrap();
    let cli = bin.join("codex");
    fs::write(&cli,r#"#!/bin/sh
set -eu
test "$1" = app-server
test "$ACCESS_TOKEN" = dummy-test
read -r init
echo '{"id":1,"result":{}}'
read -r ready
read -r list
echo '{"id":2,"result":{"data":[{"model":"test","displayName":"Test","supportedReasoningEfforts":[{"reasoningEffort":"low"}],"defaultReasoningEffort":"low"}]}}'
read -r start
case "$start" in *thread/start*read-only*) ;; *) exit 1 ;; esac
echo '{"id":3,"result":{"thread":{"id":"codex-session"}}}'
for n in 4 5; do
  read -r task
  case "$task" in *"private thought"*|*"old-selected-code"*) exit 1 ;; esac
  case "$task" in *turn/start*low*) ;; *) exit 1 ;; esac
  case "$task" in
    *"custom answer 1"*"after Codex"*"return to codex"*|*"custom answer 1"*"ask codex"*) answer="Codex answer" ;;
    *"custom answer 1"*) exit 1 ;;
    *"next turn"*) answer="continued answer";;
    *) exit 1 ;;
  esac
  echo '{"id":'$n',"result":{"turn":{"id":"t"}}}'
  echo '{"method":"item/agentMessage/delta","params":{"threadId":"codex-session","turnId":"t","delta":"'"$answer"'"}}'
  echo '{"method":"turn/completed","params":{"threadId":"codex-session","turn":{"id":"t","status":"completed"}}}'
done
read -r end
"#).unwrap();
    fs::set_permissions(cli, fs::Permissions::from_mode(0o700)).unwrap();
}

const ACP: &str = "acp:antigravity:test";

// Cursor owns the transcript blobs. Keep its KV store across transports and
// process restarts, independently of the server's local prompt-root cache.
fn cursor_kv(
    blobs: &mut BTreeMap<Vec<u8>, Vec<u8>>,
    kv: pb::KvServerMessage,
) -> pb::AgentClientMessage {
    use pb::kv_server_message::Message as Request;
    match kv.message.unwrap() {
        Request::SetBlobArgs(set) => {
            blobs.insert(set.blob_id, set.blob_data);
            kv_ack(kv.id)
        }
        Request::GetBlobArgs(get) => pb::AgentClientMessage {
            message: Some(pb::agent_client_message::Message::KvClientMessage(
                pb::KvClientMessage {
                    id: kv.id,
                    message: Some(pb::kv_client_message::Message::GetBlobResult(
                        pb::GetBlobResult {
                            blob_data: Some(
                                blobs
                                    .get(&get.blob_id)
                                    .expect("Cursor has this blob")
                                    .clone(),
                            ),
                            error: None,
                        },
                    )),
                },
            )),
        },
    }
}

async fn chat_turn(
    blobs: &mut BTreeMap<Vec<u8>, Vec<u8>>,
    registry: &TransportRegistry,
    request_id: &str,
    model: &str,
    query: &str,
    previous: Option<&pb::ConversationStateStructure>,
) -> (pb::ConversationStateStructure, String) {
    let handle = registry.get_or_create(request_id).await.unwrap();
    let mut output = handle.subscribe();
    let mut message = client_run_for_model("acp-chat", request_id, model);
    let Some(pb::agent_client_message::Message::RunRequest(run)) = &mut message.message else {
        unreachable!()
    };
    let Some(pb::conversation_action::Action::UserMessageAction(a)) =
        run.action.as_mut().unwrap().action.as_mut()
    else {
        unreachable!()
    };
    if matches!(model, ACP | CODEX) {
        run.requested_model.as_mut().unwrap().parameters.push(
            pb::requested_model::ModelParameterValue {
                id: "reasoning".into(),
                value: "low".into(),
            },
        );
    }
    let user = a.user_message.as_mut().unwrap();
    user.message_id = request_id.into();
    user.text = query.into();
    if request_id == "custom-1" {
        user.selected_context = Some(pb::SelectedContext {
            files: vec![pb::SelectedFile {
                path: "/project/a.rs".into(),
                relative_path: Some("a.rs".into()),
                content: "old-selected-code".into(),
            }],
            ..Default::default()
        });
    }
    run.conversation_state = previous.cloned();
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(message),
        })
        .await
        .unwrap();
    let mut seqno = 1;
    let mut text = String::new();
    let mut saved = None;
    let mut ended = false;
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        // Ordinary runs publish staged and settled checkpoints after TurnEnded.
        if flags & connect::END_STREAM_FLAG != 0 {
            assert!(
                ended,
                "premature end: {}",
                String::from_utf8_lossy(&payload)
            );
            break;
        }
        use pb::agent_server_message::Message as M;
        match pb::AgentServerMessage::decode(payload).unwrap().message {
            Some(M::KvServerMessage(kv)) => {
                handle
                    .command(TransportCommand::Append {
                        http_version: None,
                        seqno,
                        message: Box::new(cursor_kv(blobs, kv)),
                    })
                    .await
                    .unwrap();
                seqno += 1;
            }
            Some(M::InteractionUpdate(update)) => match update.message {
                Some(pb::interaction_update::Message::TextDelta(delta)) => {
                    text.push_str(&delta.text)
                }
                Some(pb::interaction_update::Message::TurnEnded(_)) => {
                    if matches!(model, ACP | CODEX) {
                        break;
                    }
                    ended = true;
                }
                _ => {}
            },
            Some(M::ConversationCheckpointUpdate(state)) => {
                let settled = ended && state.pending_tool_calls.is_empty();
                saved = Some(state);
                if settled {
                    break;
                }
            }
            Some(M::ExecServerMessage(_)) => panic!("unexpected client tool"),
            _ => {}
        }
    }
    let state = saved.unwrap();
    assert!(state.pending_tool_calls.is_empty());
    assert_eq!(state.turns.len(), previous.map_or(0, |s| s.turns.len()) + 1);
    if let Some(prev) = previous {
        assert!(state.turns.starts_with(&prev.turns));
        // The ordinary compiler supplies its own system prompt.
        assert!(
            state.root_prompt_messages_json[1..].starts_with(&prev.root_prompt_messages_json[1..])
        );
    }
    (state, text)
}

async fn check_visibility(
    registry: &TransportRegistry,
    plugins: &PluginRegistry,
    plugin: &str,
    id: &str,
) {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use crbyok_server::{
        control::{api_router, ControlAuth, ControlService},
        network::NetworkClients,
    };
    use tower::ServiceExt;

    let store = registry.store().clone();
    let service = ControlService::new(
        store.clone(),
        Arc::new(fake_provider::FakeProvider::default()),
        PluginRuntime::managed().unwrap(),
        plugins.clone(),
        NetworkClients::new(store),
        "2.0.9-beta.4".into(),
    )
    .unwrap();
    let auth = ControlAuth::new(
        Arc::from("visibility-test"),
        "127.0.0.1:3000".parse().unwrap(),
    )
    .unwrap();
    let router = api_router(service, auth);
    let request = |method: &str, path: &str, body| {
        Request::builder()
            .method(method)
            .uri(format!(
                "{}/plugins/{plugin}/{path}",
                control_api::CONTROL_API_V2_PREFIX
            ))
            .header("host", "127.0.0.1:3000")
            .header("x-byok-token", "visibility-test")
            .header("content-type", "application/json")
            .body(body)
            .unwrap()
    };

    assert_catalog(registry, id, true).await;
    for visible in [false, true] {
        let hidden = if visible { vec![] } else { vec![id.to_owned()] };
        let body = json!({"hiddenCursorModels":hidden}).to_string();
        let res = router
            .clone()
            .oneshot(request("PUT", "settings", Body::from(body)))
            .await
            .unwrap();
        assert_eq!(res.status(), 204);
        if !visible {
            // Hidden entries remain discoverable for re-selection, without provider credentials.
            let res = router
                .clone()
                .oneshot(request("GET", "agent-models", Body::empty()))
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
            let bytes = to_bytes(res.into_body(), 65536).await.unwrap();
            let name = if id == ACP {
                "Antigravity · Test Model"
            } else {
                "Codex · Test"
            };
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                json!({"items":[{"id":id,"name":name}]})
            );
        }
        let descriptor = plugins.plugin(plugin).await.unwrap();
        assert_eq!(descriptor.hidden_cursor_models, hidden);
        assert_eq!(descriptor.cursor_acp, Some(true));
        assert!(descriptor.providers.is_empty());
        assert_catalog(registry, id, visible).await;
    }
}

async fn assert_catalog(registry: &TransportRegistry, id: &str, visible: bool) {
    use axum::{
        body::{to_bytes, Body},
        extract::{Extension, State},
        http::Request,
    };
    use crbyok_server::{
        api::cursor::proxy::{CursorProxy, UPSTREAM_URL_HEADER},
        cursor::services::model_catalog,
        network::NetworkClients,
    };
    #[derive(Clone, PartialEq, Message)]
    struct Available {
        #[prost(string, repeated, tag = "1")]
        names: Vec<String>,
        #[prost(bool, tag = "11")]
        use_model_parameters: bool,
    }
    #[derive(Clone, PartialEq, Message)]
    struct Usable {
        #[prost(message, repeated, tag = "1")]
        models: Vec<pb::ModelDetails>,
    }
    // Invalid upstream URL makes both RPCs return the local catalog without network I/O.
    let local = || {
        Request::post("/")
            .header(UPSTREAM_URL_HEADER, "invalid")
            .body(Body::empty())
            .unwrap()
    };
    let proxy = CursorProxy::cursor(NetworkClients::new(registry.store().clone()));
    let state = State(registry.clone());
    let a = model_catalog::available_models(state.clone(), Extension(proxy.clone()), local())
        .await
        .unwrap();
    let b = model_catalog::usable_models(state, Extension(proxy), local())
        .await
        .unwrap();
    let listed = Available::decode(to_bytes(a.into_body(), 1024 * 1024).await.unwrap()).unwrap();
    let usable = Usable::decode(to_bytes(b.into_body(), 1024 * 1024).await.unwrap()).unwrap();
    assert_eq!(listed.names.iter().any(|m| m == id), visible);
    let found = usable.models.iter().find(|m| m.model_id == id);
    assert_eq!(found.is_some(), visible);
    if let Some(choice) = found {
        assert!(listed.use_model_parameters);
        assert_eq!(
            choice.display_name,
            if id == ACP {
                "Antigravity · Test Model"
            } else {
                "Codex · Test"
            }
        );
        assert!(choice.thinking_details.is_some());
    }
}

async fn cancel_active_chat(registry: &TransportRegistry, state: pb::ConversationStateStructure) {
    let handle = registry.get_or_create("direct-cancel").await.unwrap();
    let mut output = handle.subscribe();
    let mut run = client_run_for_model("acp-chat", "cancel", ACP);
    let Some(pb::agent_client_message::Message::RunRequest(req)) = &mut run.message else {
        unreachable!()
    };
    req.conversation_state = Some(state);
    let Some(pb::conversation_action::Action::UserMessageAction(action)) =
        req.action.as_mut().unwrap().action.as_mut()
    else {
        unreachable!()
    };
    action.user_message.as_mut().unwrap().text = "cancel now".into();
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno: 0,
            message: Box::new(run),
        })
        .await
        .unwrap();
    let cancel = pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::ConversationAction(
            pb::ConversationAction {
                action: Some(pb::conversation_action::Action::CancelAction(
                    pb::CancelAction::default(),
                )),
                ..Default::default()
            },
        )),
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let (flags, bytes) = connect::decode_frames(&output.recv().await.unwrap())
                .unwrap()
                .pop()
                .unwrap();
            assert_eq!(flags & connect::END_STREAM_FLAG, 0);
            if let Some(pb::agent_server_message::Message::InteractionUpdate(update)) =
                pb::AgentServerMessage::decode(bytes).unwrap().message
            {
                if matches!(
                    update.message,
                    Some(pb::interaction_update::Message::TextDelta(_))
                ) {
                    break;
                }
            }
        }
        handle
            .command(TransportCommand::Append {
                http_version: None,
                seqno: 1,
                message: Box::new(cancel),
            })
            .await
            .unwrap();
        loop {
            let (flags, body) = connect::decode_frames(&output.recv().await.unwrap())
                .unwrap()
                .pop()
                .unwrap();
            if flags & connect::END_STREAM_FLAG != 0 {
                assert!(String::from_utf8_lossy(&body).contains("cancel"));
                break;
            }
        }
    })
    .await
    .unwrap();
}

// Save only verified sign-ins. The CLI alone owns the per-account login.
async fn profile_switch(
    plugins: &PluginRegistry,
    cli: &std::path::Path,
    store: &crbyok_server::storage::Store,
) {
    use crbyok_server::plugin::agent::{profiles::Operation, Kind};
    fs::write(
        cli,
        r#"#!/bin/sh
set -eu
test "$AGY_CLI_FORCE_FILE_TOKEN_STORAGE" = 1
test "$GEMINI_HOME" = "$HOME"
test "$AGY_ACP_FORCE_FILE_STORAGE" = 1
test "$AGY_ENABLE_SHARED_SERVER" = false
read -r init
echo '{"id":1,"result":{"protocolVersion":1,"authMethods":[{"id":"oauth-personal"}]}}'
read -r session
if test -f "$GEMINI_HOME/logged-in"; then
  echo '{"id":2,"result":{"sessionId":"new"}}'
else
  echo '{"id":2,"error":{"code":-32000}}'
  read -r auth
  case "$auth" in *authenticate*oauth-personal*) ;; *) exit 1 ;; esac
  touch "$GEMINI_HOME/logged-in"
  echo '{"id":3,"result":{}}'
fi
read -r done
"#,
    )
    .unwrap();
    let add = || Operation::Add {
        label: "Work".into(),
    };
    let list = serde_json::to_value(plugins.antigravity_accounts(add()).await.unwrap()).unwrap();
    assert!(list["selected"].is_null());
    assert_eq!(list["profiles"][0]["label"], "Work");
    assert!(plugins.antigravity_accounts(add()).await.is_err());
    let id = serde_json::from_value(list["profiles"][0]["id"].clone()).unwrap();
    plugins
        .antigravity_accounts(Operation::Select { id: Some(id) })
        .await
        .unwrap();
    assert_eq!(
        plugins.agent_status(Kind::Antigravity).await.unwrap(),
        "authorized"
    );
    assert!(plugins
        .antigravity_accounts(Operation::Remove { id })
        .await
        .is_err());
    let fresh = PluginRegistry::managed(
        store.clone(),
        PluginRuntime::managed().unwrap(),
        "2.0.9-beta.4".into(),
    )
    .unwrap();
    let saved =
        serde_json::to_value(fresh.antigravity_accounts(Operation::List).await.unwrap()).unwrap();
    assert_eq!(saved["selected"], list["profiles"][0]["id"]);
    assert_eq!(
        fresh.agent_status(Kind::Antigravity).await.unwrap(),
        "authorized"
    );
    fresh
        .antigravity_accounts(Operation::Select { id: None })
        .await
        .unwrap();
    fresh
        .antigravity_accounts(Operation::Remove { id })
        .await
        .unwrap();
    assert!(fresh
        .antigravity_accounts(Operation::Select { id: Some(id) })
        .await
        .is_err());
}
