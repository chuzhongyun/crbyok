//! Exercises authenticated diagnostic routes against an isolated loopback receiver.
#![cfg(debug_assertions)]
#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;
use axum::{
    body::{to_bytes, Body, Bytes},
    http::{HeaderMap, Request, StatusCode},
    routing::post,
    Router,
};
use crbyok_server::{
    control::{self, ControlAuth, ControlService},
    network::NetworkClients,
    plugin::{PluginRegistry, PluginRuntime},
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

async fn call(router: &Router, path: &str, body: Value, status: u16) -> Value {
    let res = router
        .clone()
        .oneshot(
            Request::post(format!("/__byok-api__/api/v2/diagnostics/{path}"))
                .header("host", "127.0.0.1:3000")
                .header("x-byok-token", "local-only")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let code = res.status();
    assert_eq!(res.headers()["cache-control"], "no-store");
    let data: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(code.as_u16(), status, "{data}");
    data
}

#[tokio::test]
async fn only_confirmed_snapshot_leaves_process() {
    let bodies = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let sink = bodies.clone();
    let mock = Router::new().route(
        "/receive",
        post(move |h: HeaderMap, b: Bytes| async move {
            assert!(!h.contains_key("x-byok-token"));
            assert!(!h.contains_key("authorization"));
            let mut requests = sink.lock().unwrap();
            requests.push(b.to_vec());
            match requests.len() {
                1 => (StatusCode::UNAUTHORIZED, "private upstream response"),
                2 => (StatusCode::OK, "not a receipt"),
                _ => (StatusCode::OK, r#"{"id":"D7F3K2QX"}"#),
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let php = std::env::var("TEST_DIAGNOSTICS_PHP").ok();
    std::env::set_var(
        "CRBYOK_DIAGNOSTICS_URL",
        php.clone()
            .unwrap_or_else(|| format!("http://{addr}/receive")),
    );
    let (_dir, store) = fixtures::temp_store().await;
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime.clone(), "2.0.6".into()).unwrap();
    let service = ControlService::new(
        store.clone(),
        Arc::new(fake_provider::FakeProvider::default()),
        runtime,
        plugins,
        NetworkClients::new(store),
        "2.0.6".into(),
    )
    .unwrap();
    let router = control::api_router(
        service,
        ControlAuth::new(Arc::from("local-only"), "127.0.0.1:3000".parse().unwrap()).unwrap(),
    );
    let start = json!({"action":"start"});
    call(
        &router,
        "capture",
        json!({"action":"start","url":"forbidden"}),
        400,
    )
    .await;
    let capture = call(&router, "capture", start.clone(), 200).await;
    assert_eq!(capture["state"], "recording");
    call(&router, "capture", start, 409).await;
    call(&router, "preview", json!({}), 409).await;
    let capture = call(&router, "capture", json!({"action":"stop"}), 200).await;
    assert_eq!(capture["state"], "finished");
    assert_eq!(capture["findings"], json!(["no_traffic"]));
    call(&router, "preview", json!({"url":"forbidden"}), 400).await;
    call(&router, "preview", json!({"note":"😀".repeat(2001)}), 400).await;
    let p = call(&router, "preview", json!({}), 200).await;
    call(
        &router,
        "cancel",
        json!({"preview_id":p["preview_id"],"action":"stop"}),
        200,
    )
    .await;
    call(
        &router,
        "upload",
        json!({"preview_id":p["preview_id"]}),
        410,
    )
    .await;
    let p = call(
        &router,
        "preview",
        json!({"note":"sk-private123 test 😀"}),
        200,
    )
    .await;
    assert_eq!(p["capture"], capture);
    let cleared = call(&router, "capture", json!({"action":"discard"}), 200).await;
    assert_eq!(cleared["state"], "recent");
    assert!(!p.to_string().contains("private123"));
    assert!(bodies.lock().unwrap().is_empty());
    let payload = json!({"preview_id":p["preview_id"]});
    if php.is_none() {
        let failure = call(&router, "upload", payload.clone(), 502).await;
        assert!(!failure.to_string().contains("upstream response"));
        let failure = call(&router, "upload", payload.clone(), 502).await;
        assert_eq!(failure["error"]["details"]["reason"], "receipt_unknown");
    }
    let receipt = call(&router, "upload", payload.clone(), 200).await;
    assert_eq!(receipt["zip_bytes"], p["zip_bytes"]);
    assert_eq!(receipt, call(&router, "upload", payload, 200).await);
    if php.is_none() {
        let data = bodies.lock().unwrap();
        assert_eq!(data.len(), 3);
        let zip = |b: &Vec<u8>| {
            let start = b.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
            b[start..start + p["zip_bytes"].as_u64().unwrap() as usize].to_vec()
        };
        assert_eq!(zip(&data[0]), zip(&data[2]));
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip(&data[0]))).unwrap();
        assert_eq!(archive.len(), 2);
        let logs = std::io::read_to_string(archive.by_name("logs/redacted.log").unwrap()).unwrap();
        assert!(logs.contains("Cursor environment "));
        assert!(logs.contains(&format!(
            "Cursor findings {}",
            serde_json::to_string(
                &serde_json::from_value::<control_api::DiagnosticsCapture>(capture).unwrap()
            )
            .unwrap()
        )));
        assert!(!String::from_utf8_lossy(&data[0]).contains("private123"));
    }
    server.abort();
}
