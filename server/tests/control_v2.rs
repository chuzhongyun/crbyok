//! End-to-end checks for the v2 control contract.
//!
//! These tests exercise the generated HTTP surface rather than the service
//! methods: revisions, stable errors, keyset pagination, and the rule that a
//! credential never appears in a response.
#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;

use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use crbyok_server::{
    control::{self, ControlAuth, ControlService},
    model::{NewLlmCall, ProviderType},
    network::NetworkClients,
    plugin::{PluginRegistry, PluginRuntime},
    storage::Store,
};
use serde_json::{json, Value};
use tower::ServiceExt;

const TOKEN: &str = "control-v2-test-token";

async fn setup() -> (Router, Store, tempfile::TempDir) {
    let (directory, store) = fixtures::temp_store().await;
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime.clone(), "2.0.0".into()).unwrap();
    let provider = fake_provider::FakeProvider::default();
    let service = ControlService::new(
        store.clone(),
        Arc::new(provider),
        runtime,
        plugins,
        NetworkClients::new(store.clone()),
        "2.0.0".into(),
    )
    .unwrap();
    let auth = ControlAuth::new(Arc::from(TOKEN), "127.0.0.1:3000".parse().unwrap()).unwrap();
    (control::api_router(service, auth), store, directory)
}

struct Response {
    status: StatusCode,
    headers: header::HeaderMap,
    body: Value,
}

async fn send(
    router: Router,
    method: &str,
    path: &str,
    revision: Option<&str>,
    body: Value,
) -> Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1:3000")
        .header("x-byok-token", TOKEN)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(revision) = revision {
        request = request.header(control_api::IF_MATCH_HEADER, revision);
    }
    let response = router
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    Response {
        status,
        headers,
        body,
    }
}

#[tokio::test]
async fn meta_reports_the_generated_contract_hash() {
    let (router, _store, _directory) = setup().await;
    let response = send(router, "GET", "/__byok-api__/api/v2/meta", None, json!({})).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.body["control_protocol_version"],
        control_api::CONTROL_PROTOCOL_VERSION
    );
    assert_eq!(response.body["schema_hash"], control_api::schema_hash());
    assert_eq!(
        response.body["storage_layout"],
        crbyok_server::config::STORAGE_LAYOUT_VERSION
    );
    assert!(response.body["backend_instance_id"]
        .as_str()
        .is_some_and(|value| !value.is_empty()));
    assert_eq!(response.headers["x-request-id"].to_str().unwrap().len(), 36);
}

#[tokio::test]
async fn model_crud_is_revision_guarded_and_never_reads_back_the_secret() {
    let (router, _store, _directory) = setup().await;

    let created = send(
        router.clone(),
        "POST",
        "/__byok-api__/api/v2/models",
        None,
        json!({
            "models": [{
                "display_name": "Example",
                "type": "openai",
                "base_url": "https://example.com/v1",
                "credential": { "action": "replace", "value": "upstream-secret-value" },
                "tooltip_data": "tooltip",
                "model_id": "gpt-test"
            }]
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::OK);
    let body = created.body.to_string();
    assert!(!body.contains("upstream-secret-value"), "{body}");
    assert_eq!(created.body["items"][0]["has_secret"], true);
    let model_id = created.body["items"][0]["id"].as_str().unwrap().to_owned();
    let first_revision = created.body["revision"].as_str().unwrap().to_owned();

    let list = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/models",
        None,
        json!({}),
    )
    .await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(!list.body.to_string().contains("upstream-secret-value"));

    let missing_revision = send(
        router.clone(),
        "PUT",
        &format!("/__byok-api__/api/v2/models/{model_id}"),
        None,
        json!({
            "display_name": "Renamed",
            "type": "openai",
            "base_url": "https://example.com/v1",
            "tooltip_data": "tooltip",
            "model_id": "gpt-test"
        }),
    )
    .await;
    assert_eq!(missing_revision.status, StatusCode::BAD_REQUEST);
    assert_eq!(missing_revision.body["error"]["code"], "invalid_request");

    let stale = send(
        router.clone(),
        "PUT",
        &format!("/__byok-api__/api/v2/models/{model_id}"),
        Some("stale-revision"),
        json!({
            "display_name": "Renamed",
            "type": "openai",
            "base_url": "https://example.com/v1",
            "tooltip_data": "tooltip",
            "model_id": "gpt-test"
        }),
    )
    .await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert_eq!(stale.body["error"]["code"], "revision_conflict");

    let updated = send(
        router.clone(),
        "PUT",
        &format!("/__byok-api__/api/v2/models/{model_id}"),
        Some(&first_revision),
        json!({
            "display_name": "Renamed",
            "type": "openai",
            "base_url": "https://example.com/v1",
            "credential": { "action": "keep" },
            "tooltip_data": "tooltip",
            "model_id": "gpt-test"
        }),
    )
    .await;
    assert_eq!(updated.status, StatusCode::OK);
    assert_eq!(updated.body["display_name"], "Renamed");
    assert_eq!(updated.body["has_secret"], true);
    let second_revision = updated.headers[header::ETAG].to_str().unwrap().to_owned();
    assert_ne!(first_revision, second_revision);

    let removed = send(
        router.clone(),
        "DELETE",
        &format!("/__byok-api__/api/v2/models/{model_id}"),
        Some(&second_revision),
        json!({}),
    )
    .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT);
    assert!(removed.headers.contains_key(header::ETAG));

    let empty = send(
        router,
        "GET",
        "/__byok-api__/api/v2/models",
        None,
        json!({}),
    )
    .await;
    assert_eq!(empty.body["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn concurrent_updates_with_the_same_revision_apply_at_most_once() {
    let (router, _store, _directory) = setup().await;
    let created = send(
        router.clone(),
        "POST",
        "/__byok-api__/api/v2/models",
        None,
        json!({
            "models": [{
                "display_name": "Example",
                "type": "openai",
                "base_url": "https://example.com/v1",
                "credential": { "action": "replace", "value": "upstream-secret-value" },
                "tooltip_data": "tooltip",
                "model_id": "gpt-test"
            }]
        }),
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let model_id = created.body["items"][0]["id"].as_str().unwrap().to_owned();
    let revision = created.body["revision"].as_str().unwrap().to_owned();
    let path = format!("/__byok-api__/api/v2/models/{model_id}");

    let first = send(
        router.clone(),
        "PUT",
        &path,
        Some(&revision),
        json!({
            "display_name": "First",
            "type": "openai",
            "base_url": "https://example.com/v1",
            "tooltip_data": "tooltip",
            "model_id": "gpt-test"
        }),
    );
    let second = send(
        router.clone(),
        "PUT",
        &path,
        Some(&revision),
        json!({
            "display_name": "Second",
            "type": "openai",
            "base_url": "https://example.com/v1",
            "tooltip_data": "tooltip",
            "model_id": "gpt-test"
        }),
    );
    let (first, second) = tokio::join!(first, second);
    let mut statuses = [first.status, second.status];
    statuses.sort_by_key(|status| status.as_u16());
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);

    let list = send(
        router,
        "GET",
        "/__byok-api__/api/v2/models",
        None,
        json!({}),
    )
    .await;
    assert_eq!(list.body["items"].as_array().unwrap().len(), 1);
    assert!(matches!(
        list.body["items"][0]["display_name"].as_str(),
        Some("First" | "Second")
    ));
}

#[tokio::test]
async fn unknown_routes_use_the_stable_error_envelope() {
    let (router, _store, _directory) = setup().await;
    let response = send(router, "GET", "/__byok-api__/api/v2/nope", None, json!({})).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_eq!(response.body["error"]["code"], "not_found");
    assert_eq!(
        response.headers["x-request-id"],
        response.body["error"]["request_id"].as_str().unwrap()
    );
}

#[tokio::test]
async fn calls_merge_provider_and_official_sources_with_keyset_paging() {
    let (router, store, _directory) = setup().await;
    for (call_id, model_id) in [
        ("call-a", "model-a"),
        ("call-b", "model-b"),
        ("call-c", "model-a"),
    ] {
        store
            .start_llm_call(&NewLlmCall {
                call_id: call_id.into(),
                run_id: format!("run-{call_id}"),
                conversation_id: "conversation".into(),
                provider_call_index: 0,
                model_hash: model_id.into(),
                provider_type: ProviderType::OpenAiResponses,
                provider_url: "https://example.com/v1".into(),
                request_type: ProviderType::OpenAiResponses,
                request_url: "https://example.com/v1/responses".into(),
                model_id: model_id.into(),
                display_name: model_id.into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            })
            .await
            .unwrap();
        store
            .finish_llm_call(call_id, "completed", None, 5, None, None)
            .await
            .unwrap();
    }
    store.set_detailed_logging(true).await.unwrap();
    store
        .start_cursor_trace_if_detailed(
            "trace-1",
            None,
            "cursor_official",
            Some("cursor-model"),
            None,
        )
        .await
        .unwrap();
    store.finish_cursor_trace("trace-1", None).await.unwrap();

    let first = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/calls?limit=2",
        None,
        json!({}),
    )
    .await;
    assert_eq!(first.status, StatusCode::OK);
    let items = first.body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let cursor = first.body["next_cursor"].as_str().unwrap().to_owned();

    let second = send(
        router.clone(),
        "GET",
        &format!("/__byok-api__/api/v2/calls?limit=2&cursor={cursor}"),
        None,
        json!({}),
    )
    .await;
    assert_eq!(second.status, StatusCode::OK);
    let remaining = second.body["items"].as_array().unwrap();
    assert_eq!(remaining.len(), 2);
    assert_eq!(second.body["next_cursor"], Value::Null);

    let mut ids = items
        .iter()
        .chain(remaining.iter())
        .map(|item| item["call_id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 4);
    assert!(ids.iter().any(|id| id == "cursor:trace-1"));

    let filtered = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/calls?model_id=model-a",
        None,
        json!({}),
    )
    .await;
    assert_eq!(filtered.body["items"].as_array().unwrap().len(), 2);
    assert!(filtered.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["model_id"] == "model-a"));

    let trace = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/calls/cursor%3Atrace-1/trace",
        None,
        json!({}),
    )
    .await;
    assert_eq!(trace.status, StatusCode::OK);
    assert_eq!(trace.body["trace"]["request_id"], "trace-1");

    let absent = send(
        router,
        "GET",
        "/__byok-api__/api/v2/calls/call-a/trace",
        None,
        json!({}),
    )
    .await;
    assert_eq!(absent.status, StatusCode::OK);
    assert_eq!(absent.body, Value::Null);
}

#[tokio::test]
async fn model_discovery_accepts_a_one_shot_credential_without_persisting_it() {
    let (router, store, _directory) = setup().await;
    // The endpoint is unreachable, so the point of this test is the error
    // envelope: a discovery failure is reported as a stable provider error and
    // no model row appears.
    let response = send(
        router,
        "POST",
        "/__byok-api__/api/v2/models/discover",
        None,
        json!({
            "type": "openai",
            "base_url": "http://127.0.0.1:1/v1",
            "api_key": "one-shot-secret"
        }),
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_GATEWAY);
    assert_eq!(response.body["error"]["code"], "unavailable");
    assert!(!response.body.to_string().contains("one-shot-secret"));
    assert_eq!(store.models().await.unwrap().len(), 0);
}

#[tokio::test]
async fn legacy_v1_control_routes_are_removed() {
    let (router, _store, _directory) = setup().await;
    for (method, path) in [
        ("GET", "/__byok-api__/api/models"),
        ("POST", "/__byok-api__/api/models/import-v0049"),
        ("GET", "/__byok-api__/api/llm-calls"),
        ("GET", "/__byok-api__/api/settings/ports"),
        ("GET", "/__byok-api__/api/storage/usage"),
        ("GET", "/__byok-api__/api/overview"),
        ("GET", "/__byok-api__/api/harness/cursor/status"),
    ] {
        let response = send(router.clone(), method, path, None, json!({})).await;
        assert_eq!(
            response.status,
            StatusCode::NOT_FOUND,
            "expected legacy route {method} {path} to return 404"
        );
    }
}

#[tokio::test]
async fn settings_credentials_never_echo_secrets_and_support_keep_replace_clear() {
    let (router, _store, _directory) = setup().await;

    let set_ext = send(
        router.clone(),
        "PUT",
        "/__byok-api__/api/v2/settings/external-api",
        None,
        json!({
            "enabled": true,
            "credential": { "action": "replace", "value": "ext-secret-123" }
        }),
    )
    .await;
    assert_eq!(set_ext.status, StatusCode::OK);
    assert_eq!(set_ext.body["enabled"], true);
    assert_eq!(set_ext.body["has_secret"], true);
    assert!(!set_ext.body.to_string().contains("ext-secret-123"));

    let keep_ext = send(
        router.clone(),
        "PUT",
        "/__byok-api__/api/v2/settings/external-api",
        None,
        json!({
            "enabled": true,
            "credential": { "action": "keep" }
        }),
    )
    .await;
    assert_eq!(keep_ext.status, StatusCode::OK);
    assert_eq!(keep_ext.body["has_secret"], true);

    let clear_ext = send(
        router.clone(),
        "PUT",
        "/__byok-api__/api/v2/settings/external-api",
        None,
        json!({
            "enabled": false,
            "credential": { "action": "clear" }
        }),
    )
    .await;
    assert_eq!(clear_ext.status, StatusCode::OK);
    assert_eq!(clear_ext.body["has_secret"], false);

    let set_proxy = send(
        router.clone(),
        "PUT",
        "/__byok-api__/api/v2/settings/proxy",
        None,
        json!({
            "mode": "custom",
            "address": "http://127.0.0.1:7890",
            "auth_enabled": true,
            "username": "alice",
            "credential": { "action": "replace", "value": "proxy-pass-999" }
        }),
    )
    .await;
    assert_eq!(set_proxy.status, StatusCode::OK);
    assert_eq!(set_proxy.body["has_secret"], true);
    assert!(!set_proxy.body.to_string().contains("proxy-pass-999"));

    let clear_proxy = send(
        router,
        "PUT",
        "/__byok-api__/api/v2/settings/proxy",
        None,
        json!({
            "mode": "custom",
            "address": "http://127.0.0.1:7890",
            "auth_enabled": true,
            "username": "alice",
            "credential": { "action": "clear" }
        }),
    )
    .await;
    assert_eq!(clear_proxy.status, StatusCode::OK);
    assert_eq!(clear_proxy.body["has_secret"], false);
}

#[tokio::test]
async fn call_response_chunks_paginate_with_offset_and_limit() {
    let (router, store, _directory) = setup().await;
    store.set_detailed_logging(true).await.unwrap();
    store
        .start_llm_call(&NewLlmCall {
            call_id: "call-chunks".into(),
            run_id: "run-chunks".into(),
            conversation_id: "conv-chunks".into(),
            provider_call_index: 0,
            model_hash: "hash-a".into(),
            provider_type: ProviderType::OpenAiResponses,
            provider_url: "https://example.com/v1".into(),
            request_type: ProviderType::OpenAiResponses,
            request_url: "https://example.com/v1/responses".into(),
            model_id: "model-a".into(),
            display_name: "Model A".into(),
            message_count: 1,
            tool_count: 0,
            detailed: true,
            reasoning_effort: None,
            fast: false,
        })
        .await
        .unwrap();
    for seq in 0..5_i64 {
        let data = format!("chunk-{seq}").into_bytes();
        sqlx::query(
            "INSERT INTO llm_call_response_chunks (call_id, seq, received_offset_ms, data, byte_count) VALUES (?, ?, ?, ?, ?)",
        )
        .bind("call-chunks")
        .bind(seq)
        .bind(seq * 10)
        .bind(data.as_slice())
        .bind(data.len() as i64)
        .execute(store.pool())
        .await
        .unwrap();
    }

    let first_page = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/calls/call-chunks/response?offset=0&limit=2",
        None,
        json!({}),
    )
    .await;
    assert_eq!(first_page.status, StatusCode::OK);
    assert_eq!(first_page.body["total_chunks"], 5);
    assert_eq!(first_page.body["has_more"], true);
    assert_eq!(first_page.body["chunks"].as_array().unwrap().len(), 2);

    let last_page = send(
        router,
        "GET",
        "/__byok-api__/api/v2/calls/call-chunks/response?offset=4&limit=2",
        None,
        json!({}),
    )
    .await;
    assert_eq!(last_page.status, StatusCode::OK);
    assert_eq!(last_page.body["total_chunks"], 5);
    assert_eq!(last_page.body["has_more"], false);
    assert_eq!(last_page.body["chunks"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn storage_v2_pinning_jobs_markdown_and_portable_archive_round_trip() {
    use crbyok_server::model::ConversationId;

    let (router, store, _directory) = setup().await;

    // Seed a model with a secret and a conversation with one message.
    let created_model = send(
        router.clone(),
        "POST",
        "/__byok-api__/api/v2/models",
        None,
        json!({
            "models": [{
                "display_name": "Archive Model",
                "type": "openai",
                "base_url": "https://example.com/v1",
                "credential": { "action": "replace", "value": "archive-top-secret-key" },
                "tooltip_data": "tooltip",
                "model_id": "gpt-archive"
            }]
        }),
    )
    .await;
    assert_eq!(created_model.status, StatusCode::OK);

    let conv_id = ConversationId::new("conv-archive-1");
    let checkpoint = store
        .import_checkpoint(
            &conv_id,
            &[fixtures::user("msg-1", "Hello portable archive!")],
        )
        .await
        .unwrap();
    sqlx::query("UPDATE conversations SET current_checkpoint_id = ? WHERE conversation_id = ?")
        .bind(checkpoint.0)
        .bind("conv-archive-1")
        .execute(store.pool())
        .await
        .unwrap();

    // Pin the conversation via v2 API.
    let pinned = send(
        router.clone(),
        "PUT",
        "/__byok-api__/api/v2/storage/conversations/conv-archive-1/pin",
        None,
        json!({ "pinned": true }),
    )
    .await;
    assert_eq!(pinned.status, StatusCode::OK);
    assert_eq!(pinned.body["pinned"], true);

    // Export Markdown and check content.
    let md_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/__byok-api__/api/v2/storage/conversations/conv-archive-1/export/markdown")
                .header(header::HOST, "127.0.0.1:3000")
                .header("x-byok-token", TOKEN)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(md_res.status(), StatusCode::OK);
    let md_bytes = to_bytes(md_res.into_body(), 1024 * 1024).await.unwrap();
    let md_text = String::from_utf8(md_bytes.to_vec()).unwrap();
    assert!(md_text.contains("Hello portable archive!"));

    // Export 2.x portable ZIP archive and verify NO secrets leaked into it.
    let export_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/__byok-api__/api/v2/storage/export/archive")
                .header(header::HOST, "127.0.0.1:3000")
                .header("x-byok-token", TOKEN)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(export_res.status(), StatusCode::OK);
    let archive_bytes = to_bytes(export_res.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    assert!(!archive_bytes.is_empty());
    assert!(
        !archive_bytes
            .windows(b"archive-top-secret-key".len())
            .any(|w| w == b"archive-top-secret-key"),
        "portable archive must never contain raw secret bytes"
    );

    // Import into a brand-new clean instance and verify models & conversations arrive without secrets.
    let (fresh_router, fresh_store, _fresh_dir) = setup().await;
    let import_res = fresh_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/__byok-api__/api/v2/storage/import/archive")
                .header(header::HOST, "127.0.0.1:3000")
                .header("x-byok-token", TOKEN)
                .header(header::CONTENT_TYPE, "application/zip")
                .body(Body::from(archive_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(import_res.status(), StatusCode::OK);
    let import_json: Value =
        serde_json::from_slice(&to_bytes(import_res.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    assert_eq!(import_json["models_imported"], 1);
    assert_eq!(import_json["conversations_imported"], 1);
    assert_eq!(import_json["credential_required_count"], 1);
    let restored_models = fresh_store.models().await.unwrap();
    assert_eq!(restored_models.len(), 1);
    assert!(!restored_models[0].has_secret);

    // Start a background verification job and check job history + audit events.
    let started_job = send(
        router.clone(),
        "POST",
        "/__byok-api__/api/v2/storage/jobs",
        None,
        json!({ "kind": "verify" }),
    )
    .await;
    assert_eq!(started_job.status, StatusCode::OK);
    assert_eq!(started_job.body["kind"], "verify");

    // Wait briefly for the background job to finish.
    for _ in 0..40 {
        let jobs = send(
            router.clone(),
            "GET",
            "/__byok-api__/api/v2/storage/jobs",
            None,
            json!({}),
        )
        .await;
        assert_eq!(jobs.status, StatusCode::OK);
        if jobs.body["items"][0]["status"] == "succeeded" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    let overview = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/overview",
        None,
        json!({}),
    )
    .await;
    assert_eq!(overview.status, StatusCode::OK);

    let reset = send(
        router,
        "POST",
        "/__byok-api__/api/v2/storage/reset-runtime",
        None,
        json!({}),
    )
    .await;
    assert_eq!(reset.status, StatusCode::OK);
    assert_eq!(reset.body["scheduled"], true);
}

#[tokio::test]
async fn sidebar_clients_validates_complete_ordered_choices() {
    let (router, _, _dir) = setup().await;
    let url = "/__byok-api__/api/v2/settings/sidebar-clients";
    let before = send(router.clone(), "GET", url, None, json!({})).await;
    assert_eq!(before.body["pending"], true);
    let items = json!([
        {"client":"claude_code","visible":true},
        {"client":"cursor","visible":false},
        {"client":"codex","visible":false}
    ]);
    let saved = send(router.clone(), "PUT", url, None, json!({"items":items})).await;
    assert_eq!(saved.status, StatusCode::OK);
    assert_eq!(saved.body, json!({"pending":false,"items":items}));
    for invalid in [
        json!([]),
        json!([items[0]]),
        json!([items[0], items[1], items[1]]),
        json!([items[0],items[1],{"client":"other","visible":true}]),
        json!([items[0],items[1],{"client":"codex","visible":1}]),
    ] {
        let result = send(router.clone(), "PUT", url, None, json!({"items":invalid})).await;
        assert!(result.status.is_client_error());
    }
    assert_eq!(
        send(router, "GET", url, None, json!({})).await.body,
        saved.body
    );
}

#[tokio::test]
async fn cursor_call_trace_and_http_version_follow_the_original_request() {
    use crbyok_server::model::ConversationId;
    let (router, store, _directory) = setup().await;
    let checkpoint = store
        .import_checkpoint(
            &ConversationId::new("shared"),
            &[fixtures::user("m", "hello")],
        )
        .await
        .unwrap();
    store.set_detailed_logging(true).await.unwrap();
    for (id, route) in [
        ("req:a", "local_byok"),
        ("req:b", "local_byok"),
        ("official", "cursor_official"),
    ] {
        store
            .start_cursor_trace_if_detailed(id, Some("shared"), route, Some("model"), None)
            .await
            .unwrap();
        store
            .append_cursor_trace_artifact(
                id,
                "checkpoint",
                "byok_server",
                id.as_bytes(),
                &json!({}),
            )
            .await
            .unwrap();
        store.finish_cursor_trace(id, None).await.unwrap();
    }
    for (run, request) in [
        ("run-one", "req:a"),
        ("run-two", "req:a"),
        ("run-three", "req:b"),
        ("run-four", "missing"),
    ] {
        sqlx::query("INSERT INTO runs(run_id,cursor_request_id,conversation_id,base_checkpoint_id,head_checkpoint_id,run_kind,status,created_at_ms,updated_at_ms) VALUES(?,?,'shared',?,?,'main','completed',1,2)")
            .bind(run).bind(request).bind(checkpoint.0).bind(checkpoint.0).execute(store.pool()).await.unwrap();
    }
    for (i, (run, request)) in [
        ("run-one", "req:a"),
        ("run-one", "req:a"),
        ("run-two", "req:a"),
        ("run-three", "req:b"),
        ("run-four", ""),
        ("req:a", ""),
    ]
    .into_iter()
    .enumerate()
    {
        let id = if i == 2 {
            "acp:cursor:codex:2".to_owned()
        } else {
            format!("link-{i}")
        };
        store
            .start_llm_call(&NewLlmCall {
                call_id: id.clone(),
                run_id: run.into(),
                conversation_id: "shared".into(),
                provider_call_index: i as _,
                model_hash: "m".into(),
                provider_type: if i == 2 {
                    ProviderType::Plugin
                } else {
                    ProviderType::OpenAiResponses
                },
                provider_url: "https://example.com/v1".into(),
                request_type: ProviderType::OpenAiResponses,
                request_url: "https://example.com/v1/responses".into(),
                model_id: "m".into(),
                display_name: "m".into(),
                reasoning_effort: None,
                fast: false,
                message_count: 1,
                tool_count: 0,
                detailed: false,
            })
            .await
            .unwrap();
        let result = send(
            router.clone(),
            "GET",
            &format!("/__byok-api__/api/v2/calls/{id}/trace"),
            None,
            json!({}),
        )
        .await;
        assert_eq!(result.status, StatusCode::OK);
        if request.is_empty() {
            assert!(result.body.is_null());
        } else {
            assert_eq!(result.body["trace"]["request_id"], request);
            assert_eq!(result.body["artifacts"][0]["data"], request);
        }
    }
    sqlx::query("UPDATE runs SET cursor_http_version=CASE WHEN run_id='run-three' THEN 'HTTP/2' ELSE 'HTTP/1.1' END").execute(store.pool()).await.unwrap();
    sqlx::query(
        "UPDATE cursor_run_traces SET cursor_http_version='HTTP/2' WHERE request_id='official'",
    )
    .execute(store.pool())
    .await
    .unwrap();
    for (id, version) in [
        ("link-0", "HTTP/1.1"),
        ("acp:cursor:codex:2", "HTTP/1.1"),
        ("link-3", "HTTP/2"),
        ("link-4", "HTTP/1.1"),
        ("cursor%3Aofficial", "HTTP/2"),
    ] {
        let result = send(
            router.clone(),
            "GET",
            &format!("/__byok-api__/api/v2/calls/{id}"),
            None,
            json!({}),
        )
        .await;
        assert_eq!(result.status, StatusCode::OK);
        assert_eq!(result.body["cursor_http_version"], version);
        if id.starts_with("acp:") {
            assert_eq!(
                result.body["agent_details"],
                json!({"request":false, "response":false, "cursor_trace":true})
            );
        } else {
            assert!(result.body.get("agent_details").is_none());
        }
    }
    let agent = "acp:cursor:codex:2";
    store
        .record_llm_request(agent, &json!({}), "{}", true)
        .await
        .unwrap();
    for (request, response) in [(true, false), (true, true), (false, false)] {
        if response {
            store
                .record_llm_chunk(agent, 0, 10, b"text", true)
                .await
                .unwrap();
        } else if !request {
            store.clear_statistics_storage().await.unwrap();
        }
        let result = send(
            router.clone(),
            "GET",
            &format!("/__byok-api__/api/v2/calls/{agent}"),
            None,
            json!({}),
        )
        .await;
        assert_eq!(result.body["request_bytes"], 2);
        assert_eq!(
            result.body["agent_details"],
            json!({"request":request, "response":response, "cursor_trace":true})
        );
    }
    drop(router);
    let config = store.configuration_path().to_owned();
    let runtime = store.database_path().to_owned();
    store.pool().close().await;
    store.configuration_pool().close().await;
    drop(store);
    let reopened = Store::connect_databases_with_vault(
        &format!("sqlite://{}", config.display()),
        &format!("sqlite://{}", runtime.display()),
        Arc::new(crbyok_server::secrets::MemoryVault::default()),
    )
    .await
    .unwrap();
    for (id, version) in [
        ("link-0", Some("HTTP/1.1")),
        ("link-1", Some("HTTP/1.1")),
        ("link-3", Some("HTTP/2")),
        ("link-5", None),
    ] {
        let call = reopened.llm_call(id).await.unwrap().unwrap();
        assert_eq!(call.cursor_http_version.as_deref(), version);
    }
}
