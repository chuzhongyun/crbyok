use super::*;
use axum::{routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use pb::{agent_server_message::Message, interaction_response::Result as Reply};
use serde_json::json;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

struct Fixture {
    _workspace: tempfile::TempDir,
    dispatcher: ToolDispatcher,
    context: ExecContext,
    requests: UnboundedReceiver<serde_json::Value>,
    wire: UnboundedReceiver<pb::AgentServerMessage>,
    results: tool_call_result::ToolResultReceiver,
}

impl Fixture {
    async fn new(mode: Mode) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (requests_tx, requests) = unbounded_channel();
        let generate = move |Json(body): Json<serde_json::Value>| async move {
            let mut png = std::io::Cursor::new(Vec::new());
            let width = if body["model"] == "art-a" { 3 } else { 6 };
            ::image::RgbaImage::new(width, 2)
                .write_to(&mut png, ::image::ImageFormat::Png)
                .unwrap();
            requests_tx.send(body).unwrap();
            Json(json!({
                "data": [{"b64_json": STANDARD.encode(png.into_inner())}],
                "usage": {"total_tokens": 3}
            }))
        };
        let router = Router::new().route("/v1/images/generations", post(generate));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let input: crate::model::ProviderConfigInput = serde_json::from_value(json!({
            "name":"Test","type":"openai","base_url":format!("http://{address}"),"api_key":"dummy-test",
            "models":[{"model_id":"art-a","image_generation":true},{"model_id":"art-b","image_generation":true}]
        })).unwrap();
        store.create_provider(&input).await.unwrap();
        store.set_detailed_logging(true).await.unwrap();
        let models = store.image_models().await.unwrap();
        let model_hash = (mode == Mode::Fixed).then(|| models[0].id.clone());
        store
            .set_image_settings(&ImageGenerationSettings { mode, model_hash })
            .await
            .unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let env = pb::RequestContextEnv {
            workspace_paths: vec![workspace.path().display().to_string()],
            ..Default::default()
        };
        let mut images = prepare(&store, None, std::future::ready(Some(env)), "run".into())
            .await
            .unwrap()
            .unwrap();
        Arc::make_mut(&mut images).round_id = "r".into();
        let context = ExecContext {
            images: Some(images),
            conversation_id: "conv".into(),
            ..Default::default()
        };
        let mut dispatcher = ToolDispatcher::new(CursorToolRuntime::default());
        let (tx, results) = tool_call_result::tool_result_channel();
        let (wire_tx, wire) = unbounded_channel();
        dispatcher.results = tx;
        dispatcher.store = Some(store);
        dispatcher.image_channel = Some(Channel {
            emit: Arc::new(move |m| {
                wire_tx.send(m.clone()).unwrap();
                Ok(())
            }),
            superseded: CancellationToken::new(),
            finished: CancellationToken::new(),
            disconnected: CancellationToken::new(),
        });
        Self {
            _workspace: workspace,
            dispatcher,
            context,
            requests,
            wire,
            results,
        }
    }

    fn store(&self) -> &Store {
        self.dispatcher.store.as_ref().unwrap()
    }

    async fn reply(&self, id: u32, result: Reply) {
        self.dispatcher
            .interaction_response(&pb::InteractionResponse {
                id,
                result: Some(result),
            })
            .await
            .unwrap();
    }

    async fn confirm(&self, id: &str, ask: bool) -> (u32, String) {
        let call = call(id, ask);
        let started = self
            .dispatcher
            .start(&call, 1, true, &BTreeMap::new(), &self.context)
            .await
            .unwrap();
        let messages = started
            .messages
            .into_iter()
            .map(|m| m.message.unwrap())
            .collect::<Vec<_>>();
        let [Message::InteractionUpdate(_), Message::InteractionUpdate(start), Message::InteractionQuery(q)] =
            messages.as_slice()
        else {
            panic!(
                "expected a visible selection card and one question, with no native image approval"
            )
        };
        let Some(pb::interaction_update::Message::ToolCallStarted(card)) = &start.message else {
            panic!("missing question card")
        };
        let Some(pb::interaction_query::Query::AskQuestionInteractionQuery(ask_query)) = &q.query
        else {
            panic!("wrong query")
        };
        assert_ne!(ask_query.tool_call_id, id);
        assert_eq!(card.call_id, ask_query.tool_call_id);
        assert_eq!(card.model_call_id, call.model_call_id);
        let Some(pb::tool_call::Tool::AskQuestionToolCall(tool)) =
            &card.tool_call.as_ref().unwrap().tool
        else {
            panic!("wrong card")
        };
        assert_eq!(tool.args, ask_query.args);
        let args = ask_query.args.as_ref().unwrap();
        assert!(!args.run_async);
        let question = &args.questions[0];
        assert!(
            question.prompt.contains("draft")
                && question.prompt.contains("可能")
                && question.prompt.contains("1536x1024")
        );
        assert!(!question.allow_multiple);
        let fixed = self.context.images.as_ref().unwrap().settings.mode == Mode::Fixed && !ask;
        assert_eq!(question.options.len(), if fixed { 2 } else { 3 });
        assert_eq!(question.options.last().unwrap().id, "cancel");
        assert!(self.requests.is_empty() && self.wire.is_empty());
        (q.id, card.call_id.clone())
    }

    async fn next(&mut self) -> Message {
        tokio::select! {
            m=self.wire.recv()=>m.unwrap().message.unwrap(),
            res=self.results.recv()=>panic!("premature completion: {res:?}"),
            _=tokio::time::sleep(Duration::from_secs(10))=>panic!("missing Cursor event")
        }
    }

    async fn select(&mut self, (id, card_id): (u32, String), option: &str, interrupt: bool) {
        let answer = Reply::AskQuestionInteractionResponse(pb::AskQuestionInteractionResponse {
            result: Some(pb::AskQuestionResult {
                result: Some(pb::ask_question_result::Result::Success(
                    pb::AskQuestionSuccess {
                        answers: vec![pb::ask_question_success::Answer {
                            question_id: "image_model".into(),
                            selected_option_ids: vec![option.into()],
                            freeform_text: String::new(),
                        }],
                    },
                )),
            }),
        });
        if interrupt {
            self.dispatcher.interrupt_for_message().await;
        }
        self.reply(id, answer.clone()).await;
        self.reply(id, answer).await;
        if !interrupt {
            self.closed(&card_id).await;
        }
    }

    async fn closed(&mut self, card_id: &str) {
        let update = timeout(Duration::from_secs(5), self.wire.recv())
            .await
            .unwrap()
            .unwrap();
        let Some(Message::InteractionUpdate(update)) = update.message else {
            panic!("unclosed question")
        };
        let Some(pb::interaction_update::Message::ToolCallCompleted(done)) = update.message else {
            panic!("unclosed question")
        };
        assert_eq!(done.call_id, card_id);
        let Some(pb::tool_call::Tool::AskQuestionToolCall(tool)) = done.tool_call.unwrap().tool
        else {
            panic!("wrong completion")
        };
        assert!(tool.result.is_some());
    }

    async fn completion(&mut self) -> ToolCompletion {
        timeout(Duration::from_secs(10), self.results.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    }

    async fn write(&mut self, call_id: &str, index: usize, accept: bool) {
        let Message::ExecServerMessage(exec) = self.next().await else {
            panic!("missing write")
        };
        let Some(pb::exec_server_message::Message::WriteArgs(args)) = exec.message else {
            panic!("wrong exec")
        };
        assert_eq!(args.tool_call_id, call_id);
        assert!(args.confine_to_workspace);
        assert_eq!(
            args.part_of_another_tool_call,
            pb::WriteStepOf::GenerateImage as i32
        );
        let path = Path::new(&args.path);
        assert_eq!(
            path.parent().unwrap(),
            self._workspace.path().join("assets")
        );
        assert!(!path.exists());
        let request = self.requests.try_recv().unwrap();
        assert_eq!(
            request["model"],
            self.store().image_models().await.unwrap()[index].model_id
        );
        assert_eq!(request["prompt"], "draft");
        assert_eq!(request["size"], "1536x1024");
        assert_eq!(request["n"], 1);
        let record_id = format!("image:r:{call_id}");
        let record = self.store().llm_call(&record_id).await.unwrap().unwrap();
        assert_eq!(record.provider_type, "openai-images");
        assert_eq!(record.total_tokens, Some(3));
        let details = self
            .store()
            .llm_call_request(&record_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(details.headers, json!({}));
        assert_eq!(details.body, json!({"size":"1536x1024","n":1}));
        assert!(self
            .store()
            .llm_call_chunks(&record_id)
            .await
            .unwrap()
            .is_empty());
        assert!(self.requests.is_empty());
        let expected = if request["model"] == "art-a" { 3 } else { 6 };
        assert_eq!(
            ::image::load_from_memory(&args.file_bytes).unwrap().width(),
            expected
        );
        let result = accept.then(|| {
            pb::write_result::Result::Success(pb::WriteSuccess {
                path: args.path.clone(),
                file_size: args.file_bytes.len() as i32,
                ..Default::default()
            })
        });
        let receipt = pb::ExecClientMessage {
            id: exec.id,
            message: Some(pb::exec_client_message::Message::WriteResult(
                pb::WriteResult { result },
            )),
            ..Default::default()
        };
        for _ in 0..2 {
            codec::client_event(&receipt, &self.dispatcher.runtime)
                .await
                .unwrap();
        }
        let done = self.completion().await;
        assert_eq!(done.result().call_id, call_id);
        assert_eq!(done.result().is_error, !accept);
        if accept {
            assert!(done.result().content.contains(&args.path));
            assert!(done.result().content.len() < 512);
            assert!(success(done.tool_call()).image_data.is_empty());
            let live = done.live_tool_call();
            assert_eq!(success(&live).file_path, args.path);
            assert!(STANDARD
                .decode(&success(&live).image_data)
                .unwrap()
                .starts_with(b"\x89PNG"));
        } else {
            assert!(done.result().content.contains("saving failed"));
            assert!(done.image_preview.is_none());
        }
        assert!(self.requests.is_empty() && self.wire.is_empty());
    }
}

fn call(id: &str, ask: bool) -> ToolCall {
    let arguments = json!({"description":"draft","filename":"poster.png","aspect_ratio":"3:2","ask_for_model":ask});
    ToolCall {
        index: 0,
        call_id: id.into(),
        model_call_id: id.into(),
        name: "GenerateImage".into(),
        arguments_text: arguments.to_string(),
        arguments,
        argument_error: None,
    }
}

fn success(call: &pb::ToolCall) -> &pb::GenerateImageSuccess {
    let Some(pb::tool_call::Tool::GenerateImageToolCall(tool)) = &call.tool else {
        panic!("wrong tool")
    };
    let Some(pb::generate_image_result::Result::Success(saved)) =
        tool.result.as_ref().and_then(|r| r.result.as_ref())
    else {
        panic!("missing success")
    };
    saved
}

#[tokio::test]
async fn asks_each_time_and_keeps_previews_out_of_history() {
    let mut f = Fixture::new(Mode::Ask).await;
    for (id, index) in [("one", 1), ("two", 0)] {
        let q = f.confirm(id, false).await;
        f.select(q, &index.to_string(), false).await;
        f.write(id, index, true).await;
    }
    assert_eq!(f.store().image_settings().await.unwrap().mode, Mode::Ask);
}

#[tokio::test]
async fn temporary_choice_and_write_failure_do_not_change_fixed_model() {
    let mut f = Fixture::new(Mode::Fixed).await;
    let q = f.confirm("temporary", true).await;
    f.select(q, "1", false).await;
    f.write("temporary", 1, false).await;
    let q = f.confirm("fixed", false).await;
    f.select(q, "0", false).await;
    f.write("fixed", 0, true).await;
}

#[tokio::test]
async fn cancellation_invalid_choice_and_revocation_never_send() {
    let mut f = Fixture::new(Mode::Ask).await;
    for (id, option) in [("cancelled", "cancel"), ("invalid", "99"), ("revoked", "1")] {
        let q = f.confirm(id, false).await;
        if id == "revoked" {
            f.store()
                .set_image_settings(&ImageGenerationSettings {
                    mode: Mode::Off,
                    model_hash: None,
                })
                .await
                .unwrap();
        }
        f.select(q, option, false).await;
        assert!(f.completion().await.result().is_error);
        assert!(f.requests.is_empty() && f.wire.is_empty());
    }
}

#[test]
fn rejects_unsafe_or_unsupported_parameters() {
    for (key, value) in [
        ("filename", "../other.png"),
        ("filename", "/tmp/photo.png"),
        ("filename", "a\\b"),
        ("aspect_ratio", "16:9"),
        ("description", " "),
        ("model", "other"),
    ] {
        let mut image = call("one", false);
        image.arguments[key] = json!(value);
        assert!(Args::parse(&image).is_err());
    }
}

#[tokio::test]
async fn interrupted_selection_ignores_late_answers_and_invalid_roots() {
    let mut f = Fixture::new(Mode::Ask).await;
    let path = f._workspace.path().display().to_string();
    for workspace_paths in [vec![], vec![path.clone(), path], vec!["relative".into()]] {
        let env = pb::RequestContextEnv {
            workspace_paths,
            ..Default::default()
        };
        assert!(
            prepare(f.store(), None, std::future::ready(Some(env)), "run".into())
                .await
                .unwrap()
                .is_none()
        );
    }
    let q = f.confirm("late", false).await;
    f.select(q, "1", true).await;
    tokio::task::yield_now().await;
    assert!(f.requests.is_empty());
    assert!(f.store().llm_calls(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn agent_without_inline_context_recovers_image_tool_from_cursor() {
    use crate::cursor::{
        checkpoint::CheckpointBuilder,
        compile::{self, PrepareDependencies},
        prompting::{PromptAssets, PromptCompiler},
        protocol::connect,
        services::{
            blob_sync::BlobSynchronizer, context_sync::RequestContextSynchronizer,
            observability::CursorTraceRecorder,
        },
        transport::OutputHub,
    };
    use prost::Message as _;

    let mut f = Fixture::new(Mode::Ask).await;
    let store = f.store();
    let (commands, _receiver) = tokio::sync::mpsc::channel(8);
    let handle = TransportHandle::new(
        "grass".into(),
        commands,
        Arc::new(OutputHub::default()),
        CursorTraceRecorder::detached(),
        Default::default(),
    );
    let mut output = handle.subscribe();
    let blobs = BlobSynchronizer::new("grass".into(), store.clone(), handle.clone());
    let sync = RequestContextSynchronizer::new(handle, store.clone());
    let checkpoint = CheckpointBuilder::new(store.clone(), blobs.clone(), None, None);
    let compiler = PromptCompiler::new(PromptAssets::embedded().unwrap());
    let request = pb::AgentRunRequest {
        conversation_id: Some("conv".into()),
        client_supports_inline_images: Some(true),
        requested_model: Some(pb::RequestedModel {
            model_id: "plugin:test/chat".into(),
            ..Default::default()
        }),
        action: Some(pb::ConversationAction {
            action: Some(pb::conversation_action::Action::UserMessageAction(
                pb::UserMessageAction {
                    user_message: Some(pb::UserMessage {
                        text: "生成一张草原的图片".into(),
                        message_id: "grass".into(),
                        mode: pb::AgentMode::Agent as i32,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )),
            ..Default::default()
        }),
        ..Default::default()
    };
    let compile = |req| {
        compile::prepare(
            "grass",
            req,
            PrepareDependencies {
                compiler: &compiler,
                plugins: None,
                store,
                checkpoint: &checkpoint,
                blob_sync: &blobs,
                context_sync: &sync,
                local_rules_dir: None,
                parent_model: None,
            },
        )
    };
    let mut excluded = request.clone();
    excluded.exclude_workspace_context = Some(true);
    let (unavailable, _) = compile(&excluded).await.unwrap();
    assert!(!unavailable.prompt.instructions.contains("GenerateImage"));
    assert!(!unavailable
        .prompt
        .tools
        .iter()
        .any(|tool| tool.name == "GenerateImage"));
    assert!(output.is_empty());
    let mut pending = Box::pin(compile(&request));
    let frame = tokio::select! {
        result = &mut pending => panic!("compiled without querying the workspace: {:?}",result.unwrap().0.model.supports_image_generation),
        frame = output.recv() => frame.unwrap()
    };
    let (_, bytes) = connect::decode_frames(&frame).unwrap().pop().unwrap();
    let Some(Message::ExecServerMessage(exec)) =
        pb::AgentServerMessage::decode(bytes).unwrap().message
    else {
        panic!("missing workspace request")
    };
    let Some(pb::exec_server_message::Message::RequestContextArgs(args)) = exec.message else {
        panic!("unexpected exec")
    };
    assert_eq!(args.notes_session_id.as_deref(), Some("conv"));
    assert!(
        sync.handle_client(&pb::ExecClientMessage {
            id: exec.id,
            message: Some(pb::exec_client_message::Message::RequestContextResult(
                pb::RequestContextResult {
                    result: Some(pb::request_context_result::Result::Success(
                        pb::RequestContextSuccess {
                            request_context: Some(pb::RequestContext {
                                env: Some(pb::RequestContextEnv {
                                    workspace_paths: vec![f
                                        ._workspace
                                        .path()
                                        .display()
                                        .to_string()],
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }
                    ))
                }
            )),
            ..Default::default()
        })
        .await
    );
    let (run, context) = pending.await.unwrap();
    assert!(run
        .prompt
        .tools
        .iter()
        .any(|tool| tool.name == "GenerateImage"));
    assert!(run.prompt.instructions.contains("GenerateImage"));
    assert_eq!(
        run.prompt.instructions,
        context.checkpoint_prompt.instructions
    );
    assert_eq!(run.prompt.tools, context.checkpoint_prompt.tools);
    assert_eq!(run.initial_messages.len(), 1);
    f.context = context.exec;
    let query = f.confirm("grass", false).await;
    assert!(f.requests.is_empty());
    f.select(query, "cancel", false).await;
    assert!(f.completion().await.result().is_error);
    assert!(f.requests.is_empty());
}

#[tokio::test]
async fn fixed_confirmation_cannot_switch_or_accept_unrelated_approval() {
    let mut f = Fixture::new(Mode::Fixed).await;
    let q = f.confirm("wrong-model", false).await;
    f.select(q, "1", false).await;
    assert!(f.completion().await.result().is_error);
    let (id, card) = f.confirm("unexpected", false).await;
    f.reply(
        id,
        Reply::GenerateImageRequestResponse(pb::GenerateImageRequestResponse {
            result: Some(pb::generate_image_request_response::Result::Approved(
                pb::generate_image_request_response::Approved {
                    description: "unexpected".into(),
                },
            )),
        }),
    )
    .await;
    f.closed(&card).await;
    assert!(f.completion().await.result().is_error);
    assert!(f.requests.is_empty());
}
