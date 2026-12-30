//! A real CONNECT tunnel with an ephemeral CA and no system trust changes.
#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;
use bytes::Bytes;
use crbyok_server::{
    cursor::{
        prompting::{PromptAssets, PromptCompiler},
        protocol::{connect, proto::agent::v1 as pb},
        TransportRegistry,
    },
    local_app::{LoadedCa, ProxyRuntime},
    provider::{FinishReason, ModelEvent},
};
use prost::Message;
use std::sync::Arc;
use tokio::sync::mpsc;

#[tokio::test]
async fn h2_run_round_trip_without_sse_or_append() {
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

    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let cert = params.self_signed(&key).unwrap();
    let ca = LoadedCa {
        issuer: rcgen::Issuer::new(params, key),
    };
    let mut proxy = ProxyRuntime::default();
    let (url, _) = proxy
        .start(
            "127.0.0.1:1".parse().unwrap(),
            ca,
            0,
            Default::default(),
            Default::default(),
            registry.clone(),
        )
        .await
        .unwrap();
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .add_root_certificate(reqwest::Certificate::from_der(cert.der()).unwrap())
        .proxy(reqwest::Proxy::https(url).unwrap())
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .unwrap();
    let endpoint = "https://api2.cursor.sh/agent.v1.AgentService/Run";
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(8);
    let first = connect::encode_message(&start_request()).unwrap();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &first[5..]).unwrap();
    let payload = encoder.finish().unwrap();
    let mut first = Bytes::from(
        [
            &[1u8][..],
            &(payload.len() as u32).to_be_bytes(),
            payload.as_slice(),
        ]
        .concat(),
    );
    tx.send(Ok(first.split_to(2))).await.unwrap();
    tx.send(Ok(first)).await.unwrap();
    let mut response = client
        .post(endpoint)
        .header("content-type", "application/connect+proto")
        .header("connect-content-encoding", "gzip")
        .body(reqwest::Body::wrap_stream(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.version(), reqwest::Version::HTTP_2);
    assert_eq!(
        response.headers()["content-type"],
        "application/connect+proto"
    );
    // A sibling stream with invalid flags must be rejected independently,
    // while the first stream remains open for KV and tool replies.
    let malformed = client
        .post(endpoint)
        .header("content-type", "application/connect+proto")
        .body(vec![2, 0, 0, 0, 0])
        .send()
        .await
        .unwrap();
    assert_eq!(malformed.version(), reqwest::Version::HTTP_2);
    let error = malformed.bytes().await.unwrap();
    assert_eq!(error[0], 2);
    assert!(String::from_utf8_lossy(&error).contains("invalid_argument"));
    // Reset a live sibling while it waits for a missing blob. The original
    // stream must still complete, and the sibling cannot reach the provider.
    cancel_during_kv_get(&client, endpoint).await;
    let mut data = bytes::BytesMut::new();
    let (mut kvs, mut tools, mut checkpoints, mut terminal) = (0, 0, 0, 0);
    while let Some(chunk) = response.chunk().await.unwrap() {
        data.extend_from_slice(&chunk);
        while data.len() >= 5 {
            let len = 5 + u32::from_be_bytes(data[1..5].try_into().unwrap()) as usize;
            if data.len() < len {
                break;
            }
            let frame = data.split_to(len);
            assert_eq!(terminal, 0);
            if frame[0] == 2 {
                assert_eq!(std::str::from_utf8(&frame[5..]).unwrap(), "{}");
                terminal += 1;
                continue;
            }
            let msg = pb::AgentServerMessage::decode(&frame[5..]).unwrap();
            let reply = match msg.message {
                Some(pb::agent_server_message::Message::KvServerMessage(kv)) => {
                    kvs += 1;
                    pb::AgentClientMessage {
                        message: Some(pb::agent_client_message::Message::KvClientMessage(
                            pb::KvClientMessage {
                                id: kv.id,
                                message: Some(pb::kv_client_message::Message::SetBlobResult(
                                    pb::SetBlobResult { error: None },
                                )),
                            },
                        )),
                    }
                }
                Some(pb::agent_server_message::Message::ExecServerMessage(exec)) => {
                    tools += 1;
                    read_result(exec.id)
                }
                Some(pb::agent_server_message::Message::ConversationCheckpointUpdate(_)) => {
                    checkpoints += 1;
                    continue;
                }
                _ => continue,
            };
            tx.send(Ok(connect::encode_message(&reply).unwrap()))
                .await
                .unwrap();
        }
    }
    assert!(data.is_empty() && kvs > 0 && checkpoints > 0);
    assert_eq!((tools, terminal, provider.requests().len()), (1, 1, 2));
    let versions: Vec<String> = sqlx::query_scalar(
        "SELECT cursor_http_version FROM runs WHERE cursor_request_id LIKE 'h2-%'",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert_eq!(versions, ["HTTP/2"]);
    drop(tx);
    let unsupported = client
        .post(endpoint)
        .header("content-type", "application/grpc")
        .body(Vec::<u8>::new())
        .send()
        .await
        .unwrap();
    assert_eq!(unsupported.status(), 415);
    assert_eq!(provider.requests().len(), 2);
    proxy.stop().await;
    registry.shutdown().await;
}

async fn cancel_during_kv_get(client: &reqwest::Client, endpoint: &str) {
    let mut request = start_request();
    let Some(pb::agent_client_message::Message::RunRequest(run)) = &mut request.message else {
        unreachable!()
    };
    run.conversation_id = Some("cancel-conversation".into());
    run.run_id = Some("cancel-run".into());
    run.conversation_state = Some(pb::ConversationStateStructure {
        root_prompt_messages_json: vec![vec![17; 32]],
        ..Default::default()
    });
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    tx.send(Ok(connect::encode_message(&request).unwrap()))
        .await
        .unwrap();
    let mut response = client
        .post(endpoint)
        .header("content-type", "application/connect+proto")
        .body(reqwest::Body::wrap_stream(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.version(), reqwest::Version::HTTP_2);
    let mut data = bytes::BytesMut::new();
    'read: loop {
        let chunk = response.chunk().await.unwrap().expect("expected KV GET");
        data.extend_from_slice(&chunk);
        while data.len() >= 5 {
            let len = 5 + u32::from_be_bytes(data[1..5].try_into().unwrap()) as usize;
            if data.len() < len {
                break;
            }
            let frame = data.split_to(len);
            assert_eq!(frame[0], 0);
            if let Some(pb::agent_server_message::Message::KvServerMessage(kv)) =
                pb::AgentServerMessage::decode(&frame[5..]).unwrap().message
            {
                assert!(matches!(
                    kv.message,
                    Some(pb::kv_server_message::Message::GetBlobArgs(_))
                ));
                break 'read;
            }
        }
    }
    // Dropping reqwest's response alone leaves the independent upload
    // running. Fail the body to actually reset the HTTP/2 stream.
    tx.send(Err(std::io::ErrorKind::ConnectionReset.into()))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tx.closed().await;
        assert!(response.bytes().await.is_err());
    })
    .await
    .expect("stream reset did not close both directions");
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
                    model_id: "plugin:test-model".into(),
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

#[tokio::test]
async fn concurrent_bidi_requests_record_ingress_protocol_without_detailed_logging() {
    use axum::{body::Body, http::Request};
    use crbyok_server::{
        api::cursor::{self, proxy::UPSTREAM_URL_HEADER},
        cursor::protocol::proto::aiserver::v1 as ai,
        network::NetworkClients,
    };
    use tower::ServiceExt;
    let (_directory, store) = fixtures::temp_store().await;
    store.set_detailed_logging(false).await.unwrap();
    let provider = Arc::new(fake_provider::FakeProvider::default());
    provider.push_pending();
    provider.push_pending();
    let registry = TransportRegistry::new(
        store.clone(),
        provider,
        PromptCompiler::new(PromptAssets::embedded().unwrap()),
    );
    let router = cursor::router(
        registry.clone(),
        NetworkClients::new(store.clone()),
        Default::default(),
    )
    .unwrap();
    let submit = |name: &str, proxy_version: Option<&str>| {
        let mut start = start_request();
        let Some(pb::agent_client_message::Message::RunRequest(run)) = &mut start.message else {
            unreachable!()
        };
        run.conversation_id = Some(name.to_owned());
        let data = ai::BidiAppendRequest {
            request_id: Some(ai::BidiRequestId {
                request_id: name.to_owned(),
            }),
            append_seqno: 0,
            data_binary: start.encode_to_vec(),
            ..Default::default()
        };
        let mut req = Request::post("/aiserver.v1.BidiService/BidiAppend")
            .header("content-type", "application/proto");
        if let Some(v) = proxy_version {
            req = req
                .header(
                    UPSTREAM_URL_HEADER,
                    "https://api2.cursor.sh/aiserver.v1.BidiService/BidiAppend",
                )
                .header("x-crbyok-client-http", v);
        }
        router
            .clone()
            .oneshot(req.body(Body::from(data.encode_to_vec())).unwrap())
    };
    let (a, b) = tokio::join!(submit("direct", None), submit("proxy", Some("HTTP/2")));
    assert!(a.unwrap().status().is_success() && b.unwrap().status().is_success());
    let rows = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        loop {
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT cursor_request_id,cursor_http_version FROM runs ORDER BY cursor_request_id",
            )
            .fetch_all(store.pool())
            .await
            .unwrap();
            if rows.len() == 2 {
                break rows;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            ("direct".into(), "HTTP/1.1".into()),
            ("proxy".into(), "HTTP/2".into())
        ]
    );
    assert!(!store.cursor_trace_exists("direct").await.unwrap());
    registry.shutdown().await;
}
