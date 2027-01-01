//! Verifies captured Cursor Connect framing and protobuf compatibility.
#[path = "support/fake_cursor.rs"]
mod fake_cursor;
#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;

use std::{io::Write, sync::Arc};

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
};
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use crbyok_server::{
    api::cursor::{self, bidi},
    cursor::prompting::{PromptAssets, PromptCompiler},
    cursor::protocol::{
        connect,
        proto::{agent::v1 as pb, aiserver::v1 as ai},
    },
    cursor::transport::{TransportRegistry, TransportRoute},
    network::NetworkClients,
};
use flate2::{write::GzEncoder, Compression};
use prost::Message;
use tower::ServiceExt;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectWireFixture {
    schema_version: u32,
    samples: ConnectWireSamples,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectWireSamples {
    end_stream: CapturedWireSample,
    error_details: CapturedWireSample,
    kv_ack: CapturedWireSample,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CapturedWireSample {
    encoding: String,
    protobuf_type: Option<String>,
    payload: String,
}

fn connect_wire_fixture() -> ConnectWireFixture {
    let fixture: ConnectWireFixture = serde_json::from_str(include_str!(
        "../../protocols/cursor/fixtures/connect_wire.v1.json"
    ))
    .expect("connect wire fixture must be valid JSON");
    assert_eq!(fixture.schema_version, 1, "unsupported fixture schema");
    fixture
}

#[test]
fn connect_envelope_is_flag_plus_big_endian_length_plus_protobuf() {
    let message = pb::BidiRequestId {
        request_id: "abc".into(),
    };
    let frame = connect::encode_message(&message).unwrap();
    assert_eq!(&frame[..5], &[0, 0, 0, 0, 5]);
    let decoded: pb::BidiRequestId = fake_cursor::decode_single(&frame).unwrap();
    assert_eq!(decoded.request_id, "abc");
}

#[test]
fn end_stream_matches_captured_connect_shape() {
    let sample = connect_wire_fixture().samples.end_stream;
    assert_eq!(sample.encoding, "hex");
    assert_eq!(sample.protobuf_type, None);
    let captured = hex::decode(sample.payload).unwrap();
    assert_eq!(connect::encode_end_stream().as_ref(), captured.as_slice());
}

#[test]
fn error_end_stream_is_flagged_json_not_protobuf() {
    let frame = connect::encode_error_end_stream(&connect::ConnectStreamError {
        code: connect::ConnectCode::Unavailable,
        message: "overloaded".into(),
        details: vec![connect::ConnectErrorDetail {
            type_name: "aiserver.v1.ErrorDetails".into(),
            value: "AQ".into(),
        }],
    })
    .unwrap();
    let (flags, payload) = connect::decode_frames(&frame).unwrap().pop().unwrap();
    assert_eq!(flags, connect::END_STREAM_FLAG);
    let json: serde_json::Value = serde_json::from_slice(&payload).unwrap();
    assert_eq!(json["error"]["code"], "unavailable");
    assert_eq!(json["error"]["message"], "overloaded");
    assert_eq!(
        json["error"]["details"][0]["type"],
        "aiserver.v1.ErrorDetails"
    );
}

#[test]
fn cursor_error_details_subset_decodes_captured_wire_value() {
    let sample = connect_wire_fixture().samples.error_details;
    assert_eq!(sample.encoding, "base64_standard_no_pad");
    assert_eq!(
        sample.protobuf_type.as_deref(),
        Some("aiserver.v1.ErrorDetails")
    );
    let bytes = STANDARD_NO_PAD.decode(sample.payload).unwrap();
    let details = ai::ErrorDetails::decode(bytes.as_slice()).unwrap();
    assert_eq!(details.error, 2, "ERROR_NOT_LOGGED_IN");
    assert_eq!(details.is_expected, Some(true));
    let custom = details.details.unwrap();
    assert_eq!(custom.title, "Authentication error");
    assert_eq!(custom.is_retryable, Some(false));
}

#[test]
fn captured_kv_ack_hex_decodes_as_agent_client_message() {
    let sample = connect_wire_fixture().samples.kv_ack;
    assert_eq!(sample.encoding, "hex");
    assert_eq!(
        sample.protobuf_type.as_deref(),
        Some("agent.v1.AgentClientMessage")
    );
    let bytes = hex::decode(sample.payload).unwrap();
    let message = pb::AgentClientMessage::decode(bytes.as_slice()).unwrap();
    let Some(pb::agent_client_message::Message::KvClientMessage(kv)) = message.message else {
        panic!("expected KV client message")
    };
    assert_eq!(kv.id, 1);
    assert!(matches!(
        kv.message,
        Some(pb::kv_client_message::Message::SetBlobResult(_))
    ));
}

#[tokio::test]
async fn bidi_append_gzip_body_is_decompressed_before_protobuf_decode() {
    let (_directory, store) = fixtures::temp_store().await;
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let clients = NetworkClients::new(store.clone());
    let registry = TransportRegistry::new(
        store,
        Arc::new(fake_provider::FakeProvider::default()),
        PromptCompiler::new(assets),
    );
    let wire = ai::BidiAppendRequest {
        request_id: Some(ai::BidiRequestId {
            request_id: "gzip-request".into(),
        }),
        ..Default::default()
    }
    .encode_to_vec();
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&wire).unwrap();
    let compressed = encoder.finish().unwrap();

    let response = cursor::router(registry, clients, Default::default())
        .unwrap()
        .oneshot(
            Request::post("/aiserver.v1.BidiService/BidiAppend")
                .header(header::CONTENT_TYPE, "application/proto")
                .header(header::CONTENT_ENCODING, "gzip")
                .body(Body::from(compressed))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(text.contains("BidiAppend contains no AgentClientMessage"));
    assert!(!text.contains("protobuf decode error"));
}

/// Cursor 3.31.11 moved the payload from the hex `data` field to `data_binary`.
/// Both encodings must decode to the same message.
#[test]
fn bidi_append_accepts_hex_and_binary_payloads() {
    let message = pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::ClientHeartbeat(
            pb::ClientHeartbeat {},
        )),
    };
    let payload = message.encode_to_vec();

    let from_hex = bidi::decode(&ai::BidiAppendRequest {
        data: hex::encode(&payload),
        request_id: Some(ai::BidiRequestId {
            request_id: "hex-request".into(),
        }),
        append_seqno: 1,
        data_binary: Vec::new(),
    })
    .expect("hex payload must decode");
    let from_binary = bidi::decode(&ai::BidiAppendRequest {
        data: String::new(),
        request_id: Some(ai::BidiRequestId {
            request_id: "binary-request".into(),
        }),
        append_seqno: 1,
        data_binary: payload.clone(),
    })
    .expect("binary payload must decode");

    assert_eq!(from_hex.request_id, "hex-request");
    assert_eq!(from_binary.request_id, "binary-request");
    assert_eq!(from_hex.message, from_binary.message);
}

#[test]
fn bidi_append_without_any_payload_is_rejected() {
    let result = bidi::decode(&ai::BidiAppendRequest {
        request_id: Some(ai::BidiRequestId {
            request_id: "empty".into(),
        }),
        ..Default::default()
    });
    let Err(error) = result else {
        panic!("an empty append has no message");
    };

    assert!(
        error.to_string().contains("contains no AgentClientMessage"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn bidi_append_tolerates_incomplete_parent_headers_and_empty_conversation_id() {
    let (_directory, store) = fixtures::temp_store().await;
    let model = store
        .create_model(&crbyok_server::model::ModelConfigInput {
            sort_order: 0,
            display_name: "Test Model".into(),
            group_name: None,
            visible_clients: None,
            model_type: crbyok_server::model::ModelType::OpenAi,
            base_url: "https://example.com/v1/chat/completions".into(),
            use_full_url: true,
            api_key: Some("test-key".into()),
            clear_credential: false,
            tooltip_data: "Test Model".into(),
            model_id: "test-model".into(),
            reasoning_effort: None,
            supported_reasoning_levels: None,
            openai_endpoint: crbyok_server::model::OPENAI_CHAT_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::json!({}),
            custom_headers_enabled: false,
            custom_headers: serde_json::json!({}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            context_window_tokens: Some(100_000),
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            preset_context: None,
            preset_effort: None,
            preset_fast: None,
        })
        .await
        .unwrap();
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let provider = Arc::new(fake_provider::FakeProvider::default());
    provider.push(vec![
        crbyok_server::provider::ModelEvent::Start {
            model_call_id: "call-1".into(),
        },
        crbyok_server::provider::ModelEvent::TextStart,
        crbyok_server::provider::ModelEvent::TextDelta("Recovered subagent response".into()),
        crbyok_server::provider::ModelEvent::TextEnd,
        crbyok_server::provider::ModelEvent::Done(crbyok_server::provider::FinishReason::Stop),
    ]);
    let clients = NetworkClients::new(store.clone());
    let registry = TransportRegistry::new(store, provider, PromptCompiler::new(assets));
    let app = cursor::router(registry.clone(), clients, Default::default()).unwrap();

    let request_id = "subagent-incomplete-parent";
    let run_request = pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                conversation_id: Some(String::new()),
                requested_model: Some(pb::RequestedModel {
                    model_id: model.id.clone(),
                    ..Default::default()
                }),
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::UserMessageAction(
                        pb::UserMessageAction {
                            user_message: Some(pb::UserMessage {
                                text: "hello from child".into(),
                                message_id: "msg-1".into(),
                                mode: pb::AgentMode::Agent as i32,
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
    };
    let bidi_body = ai::BidiAppendRequest {
        request_id: Some(ai::BidiRequestId {
            request_id: request_id.into(),
        }),
        append_seqno: 1,
        data_binary: run_request.encode_to_vec(),
        ..Default::default()
    }
    .encode_to_vec();
    let sse_body = pb::BidiRequestId {
        request_id: request_id.into(),
    }
    .encode_to_vec();

    let sse_app = app.clone();
    let sse_task = tokio::spawn(async move {
        sse_app
            .oneshot(
                Request::post("/agent.v1.AgentService/RunSSE")
                    .header(header::CONTENT_TYPE, "application/proto")
                    .body(Body::from(sse_body))
                    .unwrap(),
            )
            .await
            .unwrap()
    });

    let bidi_response = app
        .oneshot(
            Request::post("/aiserver.v1.BidiService/BidiAppend")
                .header(header::CONTENT_TYPE, "application/proto")
                .header("x-parent-request-id", "parent-only-header")
                .header("x-parent-agent-tool-call-id", "")
                .body(Body::from(bidi_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bidi_response.status(), StatusCode::OK);

    let sse_response = tokio::time::timeout(std::time::Duration::from_secs(5), sse_task)
        .await
        .expect("RunSSE must resolve promptly")
        .unwrap();
    assert_eq!(sse_response.status(), StatusCode::OK);
    let handle = registry.local(request_id).await.unwrap();
    assert!(handle.parent().is_none());
    registry.shutdown().await;
}

#[tokio::test]
async fn failed_first_bidi_append_wakes_waiting_run_sse_immediately() {
    let (_directory, store) = fixtures::temp_store().await;
    let assets = PromptAssets::load(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("prompt/cursor")
            .as_path(),
    )
    .unwrap();
    let clients = NetworkClients::new(store.clone());
    let registry = TransportRegistry::new(
        store,
        Arc::new(fake_provider::FakeProvider::default()),
        PromptCompiler::new(assets),
    );
    let app = cursor::router(registry, clients, Default::default()).unwrap();

    let request_id = "failed-first-append";
    let sse_body = pb::BidiRequestId {
        request_id: request_id.into(),
    }
    .encode_to_vec();
    let sse_app = app.clone();
    let sse_task = tokio::spawn(async move {
        sse_app
            .oneshot(
                Request::post("/agent.v1.AgentService/RunSSE")
                    .header(header::CONTENT_TYPE, "application/proto")
                    .body(Body::from(sse_body))
                    .unwrap(),
            )
            .await
            .unwrap()
    });

    tokio::task::yield_now().await;
    let heartbeat = pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::ClientHeartbeat(
            pb::ClientHeartbeat {},
        )),
    };
    let bidi_body = ai::BidiAppendRequest {
        request_id: Some(ai::BidiRequestId {
            request_id: request_id.into(),
        }),
        append_seqno: 1,
        data_binary: heartbeat.encode_to_vec(),
        ..Default::default()
    }
    .encode_to_vec();
    let bidi_response = app
        .oneshot(
            Request::post("/aiserver.v1.BidiService/BidiAppend")
                .header(header::CONTENT_TYPE, "application/proto")
                .body(Body::from(bidi_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bidi_response.status(), StatusCode::BAD_REQUEST);

    let sse_response = tokio::time::timeout(std::time::Duration::from_secs(2), sse_task)
        .await
        .expect("RunSSE must wake immediately when first BidiAppend fails")
        .unwrap();
    assert_eq!(sse_response.status(), StatusCode::BAD_REQUEST);
    let body = to_bytes(sse_response.into_body(), 4096).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(text.contains("first BidiAppend message must select a model"));
}

#[tokio::test]
async fn wait_route_times_out_when_bidi_append_never_arrives() {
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
    let route = registry
        .wait_route_with_timeout("never-arrives", std::time::Duration::from_millis(40))
        .await;
    assert!(matches!(route, TransportRoute::Failed(message) if message.contains("timed out")));
}

#[tokio::test]
async fn only_a_late_heartbeat_gets_an_ack_after_official_close() {
    let (_dir, store) = fixtures::temp_store().await;
    let assets =
        PromptAssets::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"))
            .unwrap();
    let clients = NetworkClients::new(store.clone());
    let provider = Arc::new(fake_provider::FakeProvider::default());
    let registry = TransportRegistry::new(store, provider.clone(), PromptCompiler::new(assets));
    let app = cursor::router(registry.clone(), clients, Default::default()).unwrap();
    registry.mark_upstream("closed").await;
    let TransportRoute::Upstream(generation) = registry.wait_route("closed").await else {
        panic!()
    };
    registry.finish_upstream("closed".into(), generation);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while registry.upstream("closed").await {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    for (message, status) in [
        (
            pb::agent_client_message::Message::ClientHeartbeat(Default::default()),
            StatusCode::OK,
        ),
        (
            pb::agent_client_message::Message::ExecClientMessage(Default::default()),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let wire = ai::BidiAppendRequest {
            request_id: Some(ai::BidiRequestId {
                request_id: "closed".into(),
            }),
            data_binary: pb::AgentClientMessage {
                message: Some(message),
            }
            .encode_to_vec(),
            append_seqno: 5,
            ..Default::default()
        }
        .encode_to_vec();
        let res = app
            .clone()
            .oneshot(
                Request::post("/aiserver.v1.BidiService/BidiAppend")
                    .header(header::CONTENT_TYPE, "application/proto")
                    .body(Body::from(wire))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), status);
    }
    assert!(registry.local("closed").await.is_none());
    assert!(provider.requests().is_empty());
    registry.shutdown().await;
}

#[tokio::test]
async fn both_cursor_config_routes_honor_the_saved_protocol_only_for_proxied_requests() {
    use crbyok_server::cursor::protocol::routes;
    #[derive(Clone, PartialEq, Message)]
    struct Config {
        #[prost(int32, tag = "7")]
        http2_config: i32,
    }
    let (_dir, store) = fixtures::temp_store().await;
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(fake_provider::FakeProvider::default()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let app = cursor::router(
        registry.clone(),
        NetworkClients::new(store.clone()),
        Default::default(),
    )
    .unwrap();
    for preference in [None, Some(false), Some(true)] {
        if let Some(value) = preference {
            sqlx::query("INSERT OR REPLACE INTO service_settings(setting_key,value_json,updated_at_ms) VALUES ('cursor_http2_preferred',?,1)")
                .bind(value.to_string()).execute(store.configuration_pool()).await.unwrap();
        }
        for endpoint in [
            routes::AI_SERVICE_GET_SERVER_CONFIG,
            routes::SERVER_CONFIG_SERVICE_GET_SERVER_CONFIG,
        ] {
            for proxied in [false, true] {
                let mut request = Request::post(endpoint.path);
                if proxied {
                    request = request.header(
                        cursor::proxy::UPSTREAM_URL_HEADER,
                        format!("https://api2.cursor.sh{}", endpoint.path),
                    );
                }
                let response = app
                    .clone()
                    .oneshot(request.body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
                let config = Config::decode(bytes).unwrap();
                assert_eq!(
                    config.http2_config,
                    i32::from(!proxied || preference == Some(false))
                );
            }
        }
    }
    // One legacy version header must also affect later configuration
    // requests on the other endpoint, without changing the saved preference.
    for (endpoint, version) in [
        (routes::AI_SERVICE_GET_SERVER_CONFIG, Some("3.27.14")),
        (routes::SERVER_CONFIG_SERVICE_GET_SERVER_CONFIG, None),
    ] {
        let mut request = Request::post(endpoint.path).header(
            cursor::proxy::UPSTREAM_URL_HEADER,
            format!("https://api2.cursor.sh{}", endpoint.path),
        );
        if let Some(version) = version {
            request = request.header("x-cursor-client-version", version);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(Config::decode(bytes).unwrap().http2_config, 1);
    }
    let saved: String = sqlx::query_scalar(
        "SELECT value_json FROM service_settings WHERE setting_key='cursor_http2_preferred'",
    )
    .fetch_one(store.configuration_pool())
    .await
    .unwrap();
    assert_eq!(saved, "true");
    registry.shutdown().await;
}

#[tokio::test]
async fn poll_reads_one_transport_across_slices_and_signals_eof() {
    let (_dir, store) = fixtures::temp_store().await;
    let registry = TransportRegistry::new(
        store.clone(),
        Arc::new(fake_provider::FakeProvider::default()),
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let app = cursor::router(
        registry.clone(),
        NetworkClients::new(store),
        Default::default(),
    )
    .unwrap();
    let id = "poll-test";
    let handle = registry.get_or_create(id).await.unwrap();
    let poll = |start| {
        let app = app.clone();
        async move {
            let packet = pb::BidiPollRequest {
                request_id: Some(pb::BidiRequestId {
                    request_id: id.into(),
                }),
                start_request: start,
            };
            let req = Request::post("/agent.v1.AgentService/RunPoll")
                .header(header::CONTENT_TYPE, "application/connect+proto")
                .body(Body::from(connect::encode_message(&packet).unwrap()))
                .unwrap();
            let res = app.oneshot(req).await.unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let bytes = to_bytes(res.into_body(), 4096).await.unwrap();
            let frames = connect::decode_frames(&bytes).unwrap();
            assert_eq!(frames.len(), 2);
            assert_eq!(frames[1].0, connect::END_STREAM_FLAG);
            pb::BidiPollResponse::decode(frames[0].1.clone()).unwrap()
        }
    };
    for seqno in 0..2 {
        let frame = connect::encode_message(&pb::BidiRequestId {
            request_id: format!("message-{seqno}"),
        })
        .unwrap();
        assert!(handle.emit_frame(frame.clone()));
        let result = poll((seqno == 0).then_some(true)).await;
        assert_eq!(result.seqno, seqno);
        assert_eq!(result.data, hex::encode(&frame[5..]));
        assert!(!result.eof.unwrap_or(false));
    }
    assert!(handle.emit_frame(connect::encode_end_stream()));
    let last = poll(None).await;
    assert_eq!(last.seqno, 2);
    assert_eq!(last.eof, Some(true));
    assert!(last.data.is_empty());
    registry.shutdown().await;
}
