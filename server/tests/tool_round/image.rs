//! Replay a text-to-image turn through the conversation transport and a local Images API.
use super::{
    client_run, connect, fake_provider, fixtures, json, kv_ack, pb, text_events, Arc, FinishReason,
    Message, ModelEvent, PromptAssets, PromptCompiler, TransportCommand, TransportRegistry,
};
use axum::{routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use crbyok_server::storage::Store;
use pb::{
    agent_client_message::Message as Client, agent_server_message::Message as Server,
    interaction_update::Message as Update, tool_call::Tool,
};
use serde_json::Value;
use std::path::Path;
use tokio::sync::mpsc::UnboundedReceiver;

async fn image_service(store: &Store) -> UnboundedReceiver<Value> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, requests) = tokio::sync::mpsc::unbounded_channel();
    let generate = move |Json(body): Json<serde_json::Value>| async move {
        tx.send(body).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        ::image::RgbaImage::new(3, 2)
            .write_to(&mut png, ::image::ImageFormat::Png)
            .unwrap();
        Json(json!({"data":[{"b64_json":STANDARD.encode(png.into_inner())}]}))
    };
    let router = Router::new().route("/v1/images/generations", post(generate));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let input = serde_json::from_value(json!({
        "name":"Test","type":"openai","base_url":base_url,"api_key":"dummy-test",
        "models":[{"model_id":"art","image_generation":true}]
    }))
    .unwrap();
    store.create_provider(&input).await.unwrap();
    sqlx::query("INSERT OR REPLACE INTO service_settings(setting_key,value_json,updated_at_ms) VALUES ('image_generation',?,1)")
        .bind(json!({"mode":"ask","model_hash":null}).to_string())
        .execute(store.configuration_pool()).await.unwrap();

    requests
}

fn client_exec(
    exec: pb::ExecServerMessage,
    workspace: &Path,
    requests: &mut UnboundedReceiver<Value>,
    steps: &mut Vec<&'static str>,
) -> pb::AgentClientMessage {
    use pb::{exec_client_message::Message as Reply, exec_server_message::Message as Exec};
    let result = match exec.message.unwrap() {
        Exec::RequestContextArgs(_) => {
            steps.push("workspace");
            let env = pb::RequestContextEnv {
                workspace_paths: vec![workspace.display().to_string()],
                ..Default::default()
            };
            let context = pb::RequestContext {
                env: Some(env),
                ..Default::default()
            };
            let success = pb::RequestContextSuccess {
                request_context: Some(context),
                ..Default::default()
            };
            Reply::RequestContextResult(pb::RequestContextResult {
                result: Some(pb::request_context_result::Result::Success(success)),
            })
        }
        Exec::WriteArgs(write) => {
            steps.push("write");
            assert_eq!(write.tool_call_id, "grass");
            let body = requests.try_recv().unwrap();
            assert_eq!(body["prompt"], "草原");
            assert_eq!(body["model"], "art");
            let folder = workspace.join("assets");
            assert_eq!(
                std::path::Path::new(&write.path).parent(),
                Some(folder.as_path())
            );
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(&write.path, &write.file_bytes).unwrap();
            assert_eq!(::image::open(&write.path).unwrap().width(), 3);
            let saved = pb::WriteSuccess {
                path: write.path,
                file_size: write.file_bytes.len() as i32,
                ..Default::default()
            };
            Reply::WriteResult(pb::WriteResult {
                result: Some(pb::write_result::Result::Success(saved)),
            })
        }
        _ => panic!("unexpected exec"),
    };
    pb::AgentClientMessage {
        message: Some(Client::ExecClientMessage(pb::ExecClientMessage {
            id: exec.id,
            message: Some(result),
            ..Default::default()
        })),
    }
}

fn select_model(id: u32, ask: pb::AskQuestionInteractionQuery) -> pb::AgentClientMessage {
    let question = &ask.args.as_ref().unwrap().questions[0];
    let answer = pb::ask_question_success::Answer {
        question_id: question.id.clone(),
        selected_option_ids: vec![question.options[0].id.clone()],
        freeform_text: String::new(),
    };
    let result = pb::ask_question_result::Result::Success(pb::AskQuestionSuccess {
        answers: vec![answer],
    });
    let reply = pb::AskQuestionInteractionResponse {
        result: Some(pb::AskQuestionResult {
            result: Some(result),
        }),
    };
    pb::AgentClientMessage {
        message: Some(Client::InteractionResponse(pb::InteractionResponse {
            id,
            result: Some(pb::interaction_response::Result::AskQuestionInteractionResponse(reply)),
        })),
    }
}

#[tokio::test]
async fn image_generation_asks_once_in_chat_before_sending_and_saving() {
    let (workspace, store) = fixtures::temp_store().await;
    let mut requests = image_service(&store).await;
    let provider = fake_provider::FakeProvider::default();
    provider.push(vec![
        ModelEvent::Start {
            model_call_id: "chat".into(),
        },
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "grass".into(),
            name: "GenerateImage".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: json!({"description":"草原","aspect_ratio":"3:2"}).to_string(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    provider.push(text_events("done"));
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(provider.clone()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let handle = registry.get_or_create("image-request").await.unwrap();
    let mut output = handle.subscribe();
    let mut run = client_run();
    let Some(Client::RunRequest(req)) = &mut run.message else {
        unreachable!()
    };
    req.client_supports_inline_images = Some(true);
    let Some(pb::conversation_action::Action::UserMessageAction(action)) =
        &mut req.action.as_mut().unwrap().action
    else {
        unreachable!()
    };
    action.user_message.as_mut().unwrap().text = "生成一张草原的图片".into();
    let mut seqno = 0;
    let mut steps = Vec::new();
    let mut card_id = None;
    handle
        .command(TransportCommand::Append {
            http_version: None,
            seqno,
            message: Box::new(run),
        })
        .await
        .unwrap();
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(10), output.recv())
            .await
            .unwrap()
            .unwrap();
        let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
        if flags & connect::END_STREAM_FLAG != 0 {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&payload).unwrap(),
                json!({})
            );
            break;
        }
        let msg = pb::AgentServerMessage::decode(payload)
            .unwrap()
            .message
            .unwrap();
        let response = match msg {
            Server::KvServerMessage(kv) => kv_ack(kv.id),
            Server::ExecServerMessage(exec) => {
                client_exec(exec, workspace.path(), &mut requests, &mut steps)
            }
            Server::InteractionUpdate(update) => {
                match update.message {
                    Some(Update::ToolCallStarted(start)) => {
                        match start.tool_call.unwrap().tool.unwrap() {
                            Tool::GenerateImageToolCall(_) => steps.push("image"),
                            Tool::AskQuestionToolCall(_) => {
                                steps.push("card");
                                card_id = Some(start.call_id);
                            }
                            _ => panic!("unexpected tool"),
                        }
                    }
                    Some(Update::ToolCallCompleted(done)) => {
                        match done.tool_call.unwrap().tool.unwrap() {
                            Tool::AskQuestionToolCall(_) => {
                                steps.push("confirmed");
                                assert_eq!(card_id.as_ref(), Some(&done.call_id));
                            }
                            Tool::GenerateImageToolCall(image) => {
                                steps.push("preview");
                                assert_eq!(done.call_id, "grass");
                                let Some(pb::generate_image_result::Result::Success(saved)) =
                                    image.result.unwrap().result
                                else {
                                    panic!("image failed")
                                };
                                assert!(!saved.image_data.is_empty());
                            }
                            _ => panic!("unexpected completion"),
                        }
                    }
                    _ => {}
                }
                continue;
            }
            Server::InteractionQuery(q) => {
                steps.push("select");
                let Some(pb::interaction_query::Query::AskQuestionInteractionQuery(ask)) = q.query
                else {
                    panic!("expected one model confirmation")
                };
                assert_eq!(card_id.as_ref(), Some(&ask.tool_call_id));
                assert!(requests.is_empty());
                select_model(q.id, ask)
            }
            _ => continue,
        };
        seqno += 1;
        handle
            .command(TransportCommand::Append {
                http_version: None,
                seqno,
                message: Box::new(response),
            })
            .await
            .unwrap();
    }
    assert_eq!(
        steps,
        [
            "workspace",
            "image",
            "card",
            "select",
            "confirmed",
            "write",
            "preview"
        ]
    );
    assert!(requests.is_empty());
    let calls = provider.requests();
    assert_eq!(calls.len(), 2);
    let history = serde_json::to_string(&calls[1].history).unwrap();
    assert!(history.contains("Saved PNG"));
    assert!(!history.contains(&card_id.unwrap()));
    registry.shutdown().await;
}
