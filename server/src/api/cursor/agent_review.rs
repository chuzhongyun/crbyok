//! HTTP / Connect SSE adapter for Cursor Agent Review (`StreamBugBotAgenticSSE`
//! and `StreamBugBotAgentic`), paired with `BidiAppend` delivery.
use std::{collections::HashMap, convert::Infallible, sync::Arc, time::Duration};

use axum::{
    body::Body,
    extract::{Extension, State},
    http::{header, HeaderValue, Request, Response, StatusCode},
};
use bytes::Bytes;
use futures_util::StreamExt;
use parking_lot::Mutex;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{
    api::cursor::{
        body,
        proxy::{self, CursorProxy},
    },
    cursor::{
        protocol::{
            connect,
            proto::{agent::v1 as agent, aiserver::v1 as ai},
        },
        services::agent_review::{
            self, build_exec_server_message, build_review_prompt_input,
            effective_input_budget_tokens, final_response, format_exec_client_message,
            parse_review_reply, status_response, ReviewTurnAction, DEFAULT_REVIEW_ROUNDS,
            MAX_MODEL_OUTPUT_CHARS, MAX_REVIEW_ROUNDS, REVIEW_OUTPUT_TOKENS,
            TOTAL_TOOL_RESULT_CHARS,
        },
        transport::TransportRegistry,
    },
    model::{
        ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedContent, ProjectedMessage,
        PromptSpec, Role,
    },
    provider::{ModelEvent, Provider},
    storage::{AgentReviewMode, ReviewSettings},
    Error, Result,
};

const START_TIMEOUT: Duration = Duration::from_secs(60);
const EXEC_TIMEOUT: Duration = Duration::from_secs(15);
const ROUND_TIMEOUT: Duration = Duration::from_secs(180);

struct ReviewSession {
    inbound_tx: mpsc::Sender<ai::StreamBugBotAgenticClientMessage>,
}

/// Tracks active local Agent Review sessions keyed by `request_id` so
/// `BidiAppend` frames carrying `StreamBugBotAgenticClientMessage` route here.
#[derive(Clone, Default)]
pub struct AgentReviewRegistry {
    sessions: Arc<Mutex<HashMap<String, ReviewSession>>>,
}

impl AgentReviewRegistry {
    pub fn register(
        &self,
        request_id: String,
    ) -> mpsc::Receiver<ai::StreamBugBotAgenticClientMessage> {
        let (tx, rx) = mpsc::channel(32);
        self.sessions
            .lock()
            .insert(request_id, ReviewSession { inbound_tx: tx });
        rx
    }

    pub fn remove(&self, request_id: &str) {
        self.sessions.lock().remove(request_id);
    }

    pub fn has_session(&self, request_id: &str) -> bool {
        self.sessions.lock().contains_key(request_id)
    }

    pub async fn deliver(
        &self,
        request_id: &str,
        message: ai::StreamBugBotAgenticClientMessage,
    ) -> bool {
        let tx = {
            let guard = self.sessions.lock();
            guard
                .get(request_id)
                .map(|session| session.inbound_tx.clone())
        };
        match tx {
            Some(tx) => tx.send(message).await.is_ok(),
            None => false,
        }
    }
}

pub async fn sse_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    Extension(review_registry): Extension<AgentReviewRegistry>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let settings = registry.store().review_settings().await?;
    if settings.agent_review_mode == AgentReviewMode::Official {
        return proxy::forward(Extension(proxy), request).await;
    }

    let (_, body_stream) = request.into_parts();
    let raw = body::read(body_stream, body::RUN_SSE_LIMIT).await?;
    let bidi_id: agent::BidiRequestId = connect::decode_unary(&raw)?;
    let request_id = bidi_id.request_id.trim().to_owned();
    if request_id.is_empty() {
        return Err(Error::Protocol(
            "Agent Review request_id is required".into(),
        ));
    }

    let inbound_rx = review_registry.register(request_id.clone());
    let (out_tx, mut out_rx) = mpsc::channel::<Bytes>(32);
    let cleanup_registry = review_registry.clone();
    let cleanup_id = request_id.clone();

    tokio::spawn(async move {
        run_review_session(registry, settings, request_id, inbound_rx, out_tx).await;
        cleanup_registry.remove(&cleanup_id);
    });

    let stream = async_stream::stream! {
        while let Some(frame) = out_rx.recv().await {
            yield Ok::<Bytes, Infallible>(frame);
        }
    };
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/connect+proto"),
    );
    Ok(response)
}

pub async fn bidi_stream_handler(
    State(registry): State<TransportRegistry>,
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let settings = registry.store().review_settings().await?;
    if settings.agent_review_mode == AgentReviewMode::Official {
        return proxy::forward(Extension(proxy), request).await;
    }

    let (_, body_stream) = request.into_parts();
    let raw = body::read(body_stream, body::BIDI_APPEND_LIMIT).await?;
    let frames = connect::decode_frames(&raw)?;
    let mut start_request = None;
    for (flags, payload) in frames {
        if flags & connect::END_STREAM_FLAG != 0 {
            continue;
        }
        if let Ok(client_msg) = prost::Message::decode(payload.as_ref()) {
            let client_msg: ai::StreamBugBotAgenticClientMessage = client_msg;
            if let Some(ai::stream_bug_bot_agentic_client_message::Message::Start(req)) =
                client_msg.message
            {
                start_request = Some(req);
                break;
            }
        }
    }
    let Some(start_request) = start_request else {
        return Err(Error::Protocol(
            "StreamBugBotAgentic did not include a Start request".into(),
        ));
    };

    let (out_tx, mut out_rx) = mpsc::channel::<Bytes>(16);
    let (_in_tx, in_rx) = mpsc::channel(1);
    tokio::spawn(async move {
        run_review_loop(
            registry,
            settings,
            format!("bugbot-bidi-{}", uuid::Uuid::new_v4()),
            start_request,
            in_rx,
            out_tx,
        )
        .await;
    });

    let stream = async_stream::stream! {
        while let Some(frame) = out_rx.recv().await {
            yield Ok::<Bytes, Infallible>(frame);
        }
    };
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/connect+proto"),
    );
    Ok(response)
}

async fn run_review_session(
    registry: TransportRegistry,
    settings: ReviewSettings,
    request_id: String,
    mut inbound_rx: mpsc::Receiver<ai::StreamBugBotAgenticClientMessage>,
    out_tx: mpsc::Sender<Bytes>,
) {
    let start_msg = tokio::time::timeout(START_TIMEOUT, async {
        while let Some(msg) = inbound_rx.recv().await {
            if let Some(ai::stream_bug_bot_agentic_client_message::Message::Start(start)) =
                msg.message
            {
                return Some(start);
            }
        }
        None
    })
    .await;

    let start = match start_msg {
        Ok(Some(start)) => start,
        Ok(None) => {
            emit_error_and_end(&out_tx, "Agent Review closed before Start message").await;
            return;
        }
        Err(_) => {
            emit_error_and_end(&out_tx, "Timed out waiting for Agent Review Start message").await;
            return;
        }
    };

    run_review_loop(registry, settings, request_id, start, inbound_rx, out_tx).await;
}

async fn run_review_loop(
    registry: TransportRegistry,
    settings: ReviewSettings,
    request_id: String,
    start: ai::StreamBugBotRequest,
    mut inbound_rx: mpsc::Receiver<ai::StreamBugBotAgenticClientMessage>,
    out_tx: mpsc::Sender<Bytes>,
) {
    let model_id = settings.agent_review_model_id.trim();
    if model_id.is_empty() {
        emit_error_and_end(
            &out_tx,
            "未配置本地 Agent Review 模型，请在 Cursor → 功能配置中选择模型",
        )
        .await;
        return;
    }

    let model_window = registry
        .store()
        .model(model_id)
        .await
        .ok()
        .flatten()
        .and_then(|model| model.context_window_tokens);
    let max_input_tokens =
        effective_input_budget_tokens(settings.agent_review_budget, model_window);
    let initial_prompt = build_review_prompt_input(&start, max_input_tokens);
    let max_rounds = start
        .iterations
        .map(|n| (n.max(1) as usize).min(MAX_REVIEW_ROUNDS))
        .unwrap_or(DEFAULT_REVIEW_ROUNDS);

    let _ = send_proto(
        &out_tx,
        &status_response(
            ai::bug_bot_status::Status::InProgress,
            "Starting local BYOK Agent Review",
            Some(0),
            Some(max_rounds as i32),
        ),
    )
    .await;

    let provider = registry.conversations().dependencies().provider.clone();
    let system_prompt = settings.effective_agent_review_prompt().to_owned();
    let mut messages = vec![ProjectedMessage {
        message_id: format!("{request_id}-u0"),
        role: Role::User,
        content: ProjectedContent::Parts(vec![ContentPart::Text {
            text: initial_prompt,
        }]),
    }];

    let mut total_tool_chars = 0usize;
    let mut next_exec_id = 1u32;

    for round in 1..=max_rounds {
        let reply_text = match call_review_model(
            provider.clone(),
            model_id,
            &request_id,
            round,
            &system_prompt,
            &messages,
        )
        .await
        {
            Ok(text) => text,
            Err(error) => {
                emit_error_and_end(&out_tx, &format!("Agent Review model call failed: {error}"))
                    .await;
                return;
            }
        };

        let parsed = match parse_review_reply(&reply_text) {
            Ok(action) => action,
            Err(error) => {
                tracing::warn!(%error, round, "Agent Review reply was not valid JSON; returning empty findings");
                let _ = send_proto(
                    &out_tx,
                    &final_response(
                        agent_review::ReviewFinalOutput {
                            summary: "Review completed (model output could not be parsed as structured JSON)".into(),
                            issues: Vec::new(),
                        },
                        round as i32,
                    ),
                )
                .await;
                let _ = out_tx.send(connect::encode_end_stream()).await;
                return;
            }
        };

        match parsed {
            ReviewTurnAction::Final(output) => {
                let _ = send_proto(&out_tx, &final_response(output, round as i32)).await;
                let _ = out_tx.send(connect::encode_end_stream()).await;
                return;
            }
            ReviewTurnAction::Tool(tool_req) => {
                messages.push(ProjectedMessage {
                    message_id: format!("{request_id}-a{round}"),
                    role: Role::Assistant,
                    content: ProjectedContent::Parts(vec![ContentPart::Text { text: reply_text }]),
                });

                if round == max_rounds || total_tool_chars >= TOTAL_TOOL_RESULT_CHARS {
                    messages.push(ProjectedMessage {
                        message_id: format!("{request_id}-u{round}"),
                        role: Role::User,
                        content: ProjectedContent::Parts(vec![ContentPart::Text {
                            text: "Tool budget reached. Please reply now with the final JSON report (action=final).".into(),
                        }]),
                    });
                    continue;
                }

                let exec_id_num = next_exec_id;
                next_exec_id += 1;
                let exec_id = format!("review-exec-{exec_id_num}");
                let Some(exec_msg) = build_exec_server_message(exec_id_num, &exec_id, &tool_req)
                else {
                    messages.push(ProjectedMessage {
                        message_id: format!("{request_id}-u{round}"),
                        role: Role::User,
                        content: ProjectedContent::Parts(vec![ContentPart::Text {
                            text: "Invalid tool arguments; please proceed with final JSON output."
                                .into(),
                        }]),
                    });
                    continue;
                };

                let _ = send_proto(
                    &out_tx,
                    &ai::StreamBugBotAgenticServerMessage {
                        message: Some(
                            ai::stream_bug_bot_agentic_server_message::Message::ExecServerMessage(
                                exec_msg,
                            ),
                        ),
                    },
                )
                .await;

                let tool_output = wait_exec_result(&mut inbound_rx, exec_id_num, &exec_id).await;
                total_tool_chars += tool_output.chars().count();
                messages.push(ProjectedMessage {
                    message_id: format!("{request_id}-u{round}"),
                    role: Role::User,
                    content: ProjectedContent::Parts(vec![ContentPart::Text {
                        text: format!("Tool `{}` result:\n{tool_output}", tool_req.tool),
                    }]),
                });

                let _ = send_proto(
                    &out_tx,
                    &status_response(
                        ai::bug_bot_status::Status::InProgressIterations,
                        format!("Reviewing ({round}/{max_rounds})"),
                        Some(round as i32),
                        Some(max_rounds as i32),
                    ),
                )
                .await;
            }
        }
    }

    let _ = send_proto(
        &out_tx,
        &final_response(
            agent_review::ReviewFinalOutput {
                summary: "Review reached maximum rounds without additional findings.".into(),
                issues: Vec::new(),
            },
            max_rounds as i32,
        ),
    )
    .await;
    let _ = out_tx.send(connect::encode_end_stream()).await;
}

async fn wait_exec_result(
    inbound_rx: &mut mpsc::Receiver<ai::StreamBugBotAgenticClientMessage>,
    expected_id: u32,
    expected_exec_id: &str,
) -> String {
    let waited = tokio::time::timeout(EXEC_TIMEOUT, async {
        while let Some(msg) = inbound_rx.recv().await {
            if let Some(ai::stream_bug_bot_agentic_client_message::Message::ExecClientMessage(
                exec_msg,
            )) = msg.message
            {
                if exec_msg.id == expected_id || exec_msg.exec_id == expected_exec_id {
                    return format_exec_client_message(&exec_msg);
                }
            }
        }
        "client closed tool channel".to_owned()
    })
    .await;
    waited.unwrap_or_else(|_| "tool execution timed out".to_owned())
}

async fn call_review_model(
    provider: Arc<dyn Provider>,
    model_id: &str,
    request_id: &str,
    round: usize,
    system_prompt: &str,
    messages: &[ProjectedMessage],
) -> Result<String> {
    let call_id = format!("agent-review-{request_id}-r{round}");
    let invocation = ModelInvocation {
        call_id: call_id.clone(),
        run_id: request_id.to_owned(),
        conversation_id: request_id.to_owned(),
        provider_call_index: round as u64,
        request: Arc::new(ModelRequest::new(
            PromptSpec {
                instructions: system_prompt.to_owned(),
                tools: Vec::new(),
            },
            ModelSpec {
                max_output_tokens: Some(REVIEW_OUTPUT_TOKENS),
                ..ModelSpec::new(model_id.to_owned())
            },
            messages.to_vec(),
        )),
    };
    let cancellation = CancellationToken::new();
    let stream = provider.stream(invocation, cancellation.clone());
    let mut output = String::new();
    let result = tokio::time::timeout(ROUND_TIMEOUT, async {
        futures_util::pin_mut!(stream);
        while let Some(item) = stream.next().await {
            match item? {
                ModelEvent::TextDelta(delta) => {
                    if output.len() < MAX_MODEL_OUTPUT_CHARS {
                        output.push_str(&delta);
                    }
                }
                ModelEvent::Done(_) => break,
                _ => {}
            }
        }
        Ok::<_, Error>(())
    })
    .await;
    match result {
        Err(_) => {
            cancellation.cancel();
            Err(Error::Provider("Agent Review round timed out".into()))
        }
        Ok(Err(error)) => Err(error),
        Ok(Ok(())) => Ok(output),
    }
}

async fn send_proto(
    out_tx: &mpsc::Sender<Bytes>,
    msg: &ai::StreamBugBotAgenticServerMessage,
) -> bool {
    match connect::encode_message(msg) {
        Ok(frame) => out_tx.send(frame).await.is_ok(),
        Err(_) => false,
    }
}

async fn emit_error_and_end(out_tx: &mpsc::Sender<Bytes>, message: &str) {
    let _ = send_proto(
        out_tx,
        &status_response(ai::bug_bot_status::Status::Error, message, None, None),
    )
    .await;
    if let Ok(end) = connect::encode_error_end_stream(&connect::ConnectStreamError {
        code: connect::ConnectCode::Internal,
        message: message.to_owned(),
        details: Vec::new(),
    }) {
        let _ = out_tx.send(end).await;
    }
}
