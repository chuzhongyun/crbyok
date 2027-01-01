use super::*;
use crate::{
    cursor::prompting::{PromptAssets, PromptCompiler},
    provider::{Provider, ProviderStream},
};
use hudsucker::{
    certificate_authority::RcgenAuthority, HttpContext, HttpHandler, Proxy, RequestOrResponse,
};
use rcgen::{CertificateParams, Issuer, KeyPair};
use tokio_util::sync::CancellationToken;

struct Never;
impl Provider for Never {
    fn stream(&self, _: crate::model::ModelInvocation, _: CancellationToken) -> ProviderStream {
        panic!("official traffic must not invoke BYOK");
    }
}
async fn agent() -> AgentRun {
    let store = crate::storage::Store::connect("sqlite::memory:")
        .await
        .unwrap();
    let assets =
        PromptAssets::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("prompt/cursor"))
            .unwrap();
    AgentRun::new(
        TransportRegistry::new(store, Arc::new(Never), PromptCompiler::new(assets)),
        TaskGroup::new("test"),
    )
}

fn run_frame(id: &str) -> Bytes {
    connect::encode_message(&pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::RunRequest(
            pb::AgentRunRequest {
                requested_model: Some(pb::RequestedModel {
                    model_id: id.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )),
    })
    .unwrap()
}

fn heartbeat() -> Bytes {
    connect::encode_message(&pb::AgentClientMessage {
        message: Some(pb::agent_client_message::Message::ClientHeartbeat(
            Default::default(),
        )),
    })
    .unwrap()
}

#[tokio::test]
async fn selection_never_leaks_a_later_local_request() {
    let agent = agent().await;
    let data = [
        heartbeat(),
        run_frame("default"),
        run_frame("plugin:private"),
    ]
    .concat();
    let mut input = Input::new(
        axum::body::Body::from(data).into_data_stream(),
        agent.budget.clone(),
        false,
        "flow".into(),
    );
    assert!(!input.select(&agent.registry).await.unwrap());
    assert_eq!(
        input
            .next(&agent.registry, false)
            .await
            .unwrap()
            .unwrap()
            .raw,
        heartbeat()
    );
    assert_eq!(
        input
            .next(&agent.registry, false)
            .await
            .unwrap()
            .unwrap()
            .raw,
        run_frame("default")
    );
    assert!(input.next(&agent.registry, false).await.is_err());
    assert_eq!(agent.budget.available_permits(), 256 * 1024 * 1024);
    for (invalid, fallback) in [
        (vec![0, 0], true),
        (vec![0, 0, 0, 0, 2, 0], true),
        (vec![1, 0, 0, 0, 0], true),
        (run_frame("unknown").to_vec(), false),
    ] {
        agent.registry.reset_agent_http();
        let mut input = Input::new(
            axum::body::Body::from(invalid).into_data_stream(),
            agent.budget.clone(),
            false,
            "flow".into(),
        );
        assert!(input.select(&agent.registry).await.is_err());
        assert_eq!(agent.registry.http1_fallback(), fallback);
    }
    let findings = agent.registry.diagnostics.report().capture.findings;
    assert!(findings.contains(&control_api::CursorFinding::UnknownModel));
    assert!(!findings.contains(&control_api::CursorFinding::Incomplete));
    assert!(findings.contains(&control_api::CursorFinding::ProtocolError));
    agent.registry.shutdown().await;
}

#[derive(Clone)]
struct Echo;
impl HttpHandler for Echo {
    async fn handle_request(&mut self, _: &HttpContext, req: Request<Body>) -> RequestOrResponse {
        if req.method() == axum::http::Method::CONNECT {
            return req.into();
        }
        assert_eq!(req.version(), Version::HTTP_2);
        assert_eq!(req.uri().query(), Some("q=1"));
        assert!(!req.headers().contains_key(proxy::UPSTREAM_URL_HEADER));
        let mut stream = axum::body::Body::new(req.into_body()).into_data_stream();
        let (tx, body) = output(Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap());
        tokio::spawn(async move {
            while let Some(bytes) = stream.next().await {
                tx.send(bytes.unwrap()).await.unwrap();
            }
            tx.send(connect::encode_end_stream()).await.unwrap();
        });
        Response::builder()
            .header("content-type", MEDIA)
            .body(body)
            .unwrap()
            .into()
    }
}

#[tokio::test]
async fn official_h2_preserves_upload_bytes_before_and_after_first_response() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let cert = params.self_signed(&key).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(RcgenAuthority::new(
                Issuer::new(params, key),
                10,
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_rustls_connector(rustls::crypto::aws_lc_rs::default_provider())
            .with_http_handler(Echo)
            .build()
            .unwrap();
        let server = tokio::spawn(proxy.start());
        let agent = agent().await;
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .proxy(reqwest::Proxy::https(format!("http://{addr}")).unwrap())
            .add_root_certificate(reqwest::Certificate::from_der(cert.der()).unwrap());
        let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(2);
        let initial = Bytes::from([heartbeat(), run_frame("default")].concat());
        tx.send(Ok(initial.clone())).await.unwrap();
        let mut input = Input::new(
            axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx))
                .into_data_stream(),
            agent.budget.clone(),
            false,
            "flow".into(),
        );
        assert!(!input.select(&agent.registry).await.unwrap());
        let (parts, _) = Request::post("https://api2.cursor.sh/agent.v1.AgentService/Run?q=1")
            .header(proxy::UPSTREAM_URL_HEADER, "http://invalid.example")
            .body(())
            .unwrap()
            .into_parts();
        let res = agent
            .forward(client, parts, input, agent.registry.try_run_slot().unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let mut stream = axum::body::Body::new(res.into_body()).into_data_stream();
        let mut data = Vec::new();
        while data.len() < initial.len() {
            data.extend_from_slice(&stream.next().await.unwrap().unwrap());
        }
        assert_eq!(data, initial);
        tx.send(Ok(heartbeat())).await.unwrap();
        drop(tx);
        let mut rest = Vec::new();
        while let Some(chunk) = stream.next().await {
            rest.extend_from_slice(&chunk.unwrap());
        }
        assert_eq!(rest, [heartbeat(), connect::encode_end_stream()].concat());
        server.abort();
        agent.registry.shutdown().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn active_streams_and_protocol_observations_are_independent() {
    let agent = agent().await;
    let registry = &agent.registry;
    assert!(!registry.agent_busy().await);
    assert_eq!(registry.last_agent_http(), None);
    let slot = registry.try_run_slot().unwrap();
    agent.observe_http("HTTP/2");
    assert!(registry.agent_busy().await);
    drop(slot);
    assert!(!registry.agent_busy().await);
    assert_eq!(registry.last_agent_http().as_deref(), Some("HTTP/2"));
    registry.mark_upstream("sse").await;
    agent.observe_http("HTTP/1.1");
    assert!(registry.agent_busy().await);
    assert_eq!(registry.last_agent_http().as_deref(), Some("HTTP/1.1"));
    registry.shutdown().await;
}

#[tokio::test]
async fn invalid_h2_media_requests_http1_for_next_negotiation_only() {
    let run = agent().await;
    let response = run
        .handle(
            Request::builder()
                .version(Version::HTTP_2)
                .header("content-type", "application/json")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(run.registry.http1_fallback());
    let findings = run.registry.diagnostics.report().capture.findings;
    assert!(findings.contains(&control_api::CursorFinding::HttpFallback));
    assert!(findings.contains(&control_api::CursorFinding::ProtocolError));
    assert_eq!(run.registry.last_agent_http().as_deref(), Some("HTTP/2"));
    assert!(run.registry.store().cursor_http2_preferred().await.unwrap());
    run.registry.reset_agent_http();
    assert!(!run.registry.http1_fallback());
    run.registry.shutdown().await;
}
