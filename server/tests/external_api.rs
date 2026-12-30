#[path = "support/fake_provider.rs"]
mod fake_provider;
#[path = "support/fixtures.rs"]
mod fixtures;

use std::{collections::HashSet, sync::Arc, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Request, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use crbyok_server::{
    api::byok,
    control,
    model::{
        ModelConfigInput, ModelType, ProjectedContent, Usage, OPENAI_CHAT_ENDPOINT,
        OPENAI_RESPONSES_ENDPOINT,
    },
    network::NetworkClients,
    plugin::{PluginRegistry, PluginRuntime},
    provider::{FinishReason, ModelEvent, ProviderRouter},
    storage::{ExternalApiSettingsInput, DEFAULT_EXTERNAL_API_BODY_SIZE_MIB},
};
use serde_json::{json, Value};
use tower::ServiceExt;

fn model_input() -> ModelConfigInput {
    ModelConfigInput {
        sort_order: 0,
        display_name: "Example".into(),
        group_name: Some("work".into()),
        visible_clients: None,
        model_type: ModelType::OpenAi,
        base_url: "https://example.com/v1".into(),
        use_full_url: false,
        api_key: Some("upstream".into()),
        clear_credential: false,
        tooltip_data: "test".into(),
        model_id: "qwen/model".into(),
        reasoning_effort: None,
        supported_reasoning_levels: None,
        openai_endpoint: OPENAI_CHAT_ENDPOINT.into(),
        openai_extra_params_enabled: false,
        openai_extra_params: json!({}),
        custom_headers_enabled: false,
        custom_headers: json!({}),
        anthropic_extra_params_enabled: false,
        anthropic_extra_params: json!({}),
        context_window_tokens: None,
        max_completion_tokens: None,
        anthropic_max_tokens: None,
        anthropic_thinking_effort: None,
        thinking_budget_tokens: None,
        preset_context: None,
        preset_effort: None,
        preset_fast: None,
    }
}

async fn setup() -> (
    axum::Router,
    fake_provider::FakeProvider,
    crbyok_server::storage::Store,
    tempfile::TempDir,
) {
    let (directory, store) = fixtures::temp_store().await;
    store.create_model(&model_input()).await.unwrap();
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime.clone(), "0.1.0".into()).unwrap();
    let provider = fake_provider::FakeProvider::default();
    let shared_provider = Arc::new(provider.clone());
    let control = control::ControlService::new(
        store.clone(),
        shared_provider.clone(),
        runtime,
        plugins.clone(),
        NetworkClients::new(store.clone()),
        "0.1.0".into(),
    )
    .unwrap();
    let auth = control::ControlAuth::new(
        Arc::from("external-api-test-token"),
        "127.0.0.1:3000".parse().unwrap(),
    )
    .unwrap();
    let router = byok::router(store.clone(), plugins, shared_provider, None)
        .merge(control::api_router(control, auth));
    (router, provider, store, directory)
}

#[tokio::test]
async fn management_settings_enable_the_external_route_without_restart() {
    let (router, _provider, _store, _directory) = setup().await;
    let (status, body) = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/settings/external-api",
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["enabled"],
        false
    );
    let (status, _) = send(
        router.clone(),
        "PUT",
        "/__byok-api__/api/v2/settings/external-api",
        None,
        json!({"enabled":true,"max_body_size_mib":64,"credential":{"action":"replace","value":"changed-key"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        send(
            router,
            "GET",
            "/byok/v1/models",
            Some("changed-key"),
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn byok_accepts_json_bodies_larger_than_axum_default_limit() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextDelta("accepted".into()),
        ModelEvent::Done(FinishReason::Stop),
    ]);

    let body = json!({
        "model": "work/qwen/model",
        "messages": [{
            "role": "user",
            "content": "x".repeat(3 * 1024 * 1024)
        }]
    });
    let (status, response) = send(
        router,
        "POST",
        "/byok/v1/chat/completions",
        Some("secret"),
        body,
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{response}");
    assert!(response.contains("accepted"));
}

#[tokio::test]
async fn byok_uses_the_configured_body_size_limit() {
    let (router, _provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: false,
            api_key: None,
            max_body_size_mib: 1,
            clear_credential: false,
        })
        .await
        .unwrap();

    let body = json!({
        "model": "work/qwen/model",
        "messages": [{"role": "user", "content": "x".repeat(2 * 1024 * 1024)}]
    });
    let (status, response) = send(
        router,
        "POST",
        "/byok/v1/chat/completions",
        Some("secret"),
        body,
    )
    .await;

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{response}");
}

async fn send(
    router: axum::Router,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: Value,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1:3000")
        .header("x-byok-token", "external-api-test-token")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(key) = key {
        request = request.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    let response = router
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn disabled_and_unauthorized_requests_cannot_list_models() {
    let (router, _provider, store, _directory) = setup().await;
    assert_eq!(
        send(
            router.clone(),
            "GET",
            "/byok/v1/models",
            Some("secret"),
            json!({})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    assert_eq!(
        send(router.clone(), "GET", "/byok/v1/models", None, json!({}))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(
            router.clone(),
            "GET",
            "/byok/v1/models",
            Some("wrong"),
            json!({})
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, body) = send(router, "GET", "/byok/v1/models", Some("secret"), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["data"][0]["id"],
        "work/qwen/model"
    );
}

#[tokio::test]
async fn hiding_a_model_keeps_management_and_explicit_protocol_routes_usable() {
    let (router, provider, store, _directory) = setup().await;
    let (status, list_body) = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/models",
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list_body}");
    let listed: Value = serde_json::from_str(&list_body).unwrap();
    let revision = listed["revision"].as_str().unwrap().to_owned();
    let model = store.models().await.unwrap().remove(0);
    let mut hidden = serde_json::to_value(model_input()).unwrap();
    hidden["visible_clients"] = json!([]);
    hidden.as_object_mut().unwrap().remove("api_key");
    hidden.as_object_mut().unwrap().remove("clear_credential");
    hidden["credential"] = json!({"action": "keep"});
    let request = Request::builder()
        .method("PUT")
        .uri(format!("/__byok-api__/api/v2/models/{}", model.id))
        .header("host", "127.0.0.1:3000")
        .header("x-byok-token", "external-api-test-token")
        .header("if-match", &revision)
        .header("content-type", "application/json")
        .body(Body::from(hidden.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    let saved: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(saved["id"], model.id);
    assert_eq!(saved["visible_clients"], json!([]));
    let (status, body) = send(
        router.clone(),
        "GET",
        "/__byok-api__/api/v2/models",
        None,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let configured: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(configured["items"].as_array().unwrap().len(), 1);
    assert_eq!(configured["items"][0]["visible_clients"], json!([]));
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    let (status, body) = send(
        router.clone(),
        "GET",
        "/byok/v1/models",
        Some("secret"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["data"][0]["id"],
        "work/qwen/model"
    );
    for (path, request) in [
        (
            "/byok/v1/chat/completions",
            json!({"model":"work/qwen/model","messages":[{"role":"user","content":"continue"}]}),
        ),
        (
            "/byok/v1/responses",
            json!({"model":"work/qwen/model","input":"continue"}),
        ),
        (
            "/byok/v1/messages",
            json!({"model":"work/qwen/model","max_tokens":100,"messages":[{"role":"user","content":"continue"}]}),
        ),
    ] {
        provider.push(vec![
            ModelEvent::TextDelta("still available".into()),
            ModelEvent::Done(FinishReason::Stop),
        ]);
        let (status, response) = send(router.clone(), "POST", path, Some("secret"), request).await;
        assert_eq!(status, StatusCode::OK, "{path}: {response}");
        assert!(response.contains("still available"), "{path}: {response}");
    }
    assert!(provider
        .requests()
        .iter()
        .all(|request| request.model.model_id == model.id));
}

#[tokio::test]
async fn duplicate_public_model_ids_use_the_first_configured_model() {
    let (router, provider, store, _directory) = setup().await;
    let first = store.models().await.unwrap().remove(0);
    let mut duplicate = model_input();
    duplicate.sort_order = 1;
    duplicate.display_name = "Backup".into();
    duplicate.base_url = "https://backup.example.com/v1".into();
    store.create_model(&duplicate).await.unwrap();
    let mut distinct = model_input();
    distinct.sort_order = 2;
    distinct.model_id = "qwen/other".into();
    store.create_model(&distinct).await.unwrap();
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();

    let (status, body) = send(
        router.clone(),
        "GET",
        "/byok/v1/models",
        Some("secret"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let models = serde_json::from_str::<Value>(&body).unwrap();
    let ids = models["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["work/qwen/model", "work/qwen/other"]);

    provider.push(vec![
        ModelEvent::TextDelta("ok".into()),
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let (status, body) = send(
        router,
        "POST",
        "/byok/v1/chat/completions",
        Some("secret"),
        json!({"model":"work/qwen/model","messages":[{"role":"user","content":"hello"}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(provider.requests()[0].model.model_id, first.id);
}

#[tokio::test]
async fn all_three_protocols_use_the_public_model_id() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    for (path, body) in [
        (
            "/byok/v1/chat/completions",
            json!({"model":"work/qwen/model","messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            "/byok/v1/responses",
            json!({"model":"work/qwen/model","input":"hello"}),
        ),
        (
            "/byok/v1/messages",
            json!({"model":"work/qwen/model","max_tokens":100,"messages":[{"role":"user","content":"hello"}]}),
        ),
    ] {
        provider.push(vec![
            ModelEvent::TextStart,
            ModelEvent::TextDelta("world".into()),
            ModelEvent::TextEnd,
            ModelEvent::Done(FinishReason::Stop),
        ]);
        let (status, response) = send(router.clone(), "POST", path, Some("secret"), body).await;
        assert_eq!(status, StatusCode::OK, "{path}: {response}");
        assert!(response.contains("world"), "{path}: {response}");
    }
    assert_eq!(provider.requests().len(), 3);
    assert!(provider
        .requests()
        .iter()
        .all(|request| request.model.model_id != "work/qwen/model"));
}

#[tokio::test]
async fn streaming_chat_returns_incremental_sse_and_tool_calls() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextStart,
        ModelEvent::TextDelta("hello".into()),
        ModelEvent::TextEnd,
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "call_1".into(),
            name: "lookup".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"q\":1}".into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    let (status, body) = send(router, "POST", "/byok/v1/chat/completions", Some("secret"),
        json!({"model":"work/qwen/model","stream":true,"messages":[{"role":"user","content":"hello"}]})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("chat.completion.chunk"));
    assert!(body.contains("lookup"));
    assert!(body.contains("tool_calls"));
    assert!(body.contains("[DONE]"));
}

#[tokio::test]
async fn chat_tool_result_keeps_the_assistant_function_name() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextDelta("done".into()),
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let body = json!({"model":"work/qwen/model","messages":[
        {"role":"user","content":"find it"},
        {"role":"assistant","tool_calls":[{"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{\"q\":1}"}}]},
        {"role":"tool","tool_call_id":"call_1","content":"found"}
    ]});
    assert_eq!(
        send(
            router,
            "POST",
            "/byok/v1/chat/completions",
            Some("secret"),
            body
        )
        .await
        .0,
        StatusCode::OK
    );
    let requests = provider.requests();
    let ProjectedContent::ToolResult(result) = &requests[0].history[2].content else {
        panic!("expected tool result");
    };
    assert_eq!(result.name, "lookup");
}

#[tokio::test]
async fn responses_and_messages_stream_with_protocol_end_events() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    for (path, request, terminal) in [
        (
            "/byok/v1/responses",
            json!({"model":"work/qwen/model","input":"hello","stream":true}),
            "response.completed",
        ),
        (
            "/byok/v1/messages",
            json!({"model":"work/qwen/model","max_tokens":100,"messages":[{"role":"user","content":"hello"}],"stream":true}),
            "message_stop",
        ),
    ] {
        provider.push(vec![
            ModelEvent::TextDelta("world".into()),
            ModelEvent::Done(FinishReason::Stop),
        ]);
        let (status, body) = send(router.clone(), "POST", path, Some("secret"), request).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(terminal), "{path}: {body}");
    }
}

#[tokio::test]
async fn responses_stream_emits_complete_text_and_tool_item_lifecycles() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextStart,
        ModelEvent::TextDelta("hello".into()),
        ModelEvent::TextEnd,
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "call_1".into(),
            name: "lookup".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"q\":1}".into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    let (status, body) = send(
        router,
        "POST",
        "/byok/v1/responses",
        Some("secret"),
        json!({"model":"work/qwen/model","input":"hello","stream":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let events = body
        .lines()
        .filter_map(|line| line.strip_prefix("event: "))
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        [
            "response.created",
            "response.in_progress",
            "response.output_item.added",
            "response.content_part.added",
            "response.output_text.delta",
            "response.output_text.done",
            "response.content_part.done",
            "response.output_item.done",
            "response.output_item.added",
            "response.function_call_arguments.delta",
            "response.function_call_arguments.done",
            "response.output_item.done",
            "response.completed",
        ]
    );
    assert!(body.contains("\"output_index\":1"), "{body}");
}

#[tokio::test]
async fn messages_stream_closes_each_content_block_before_stopping() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextStart,
        ModelEvent::TextDelta("hello".into()),
        ModelEvent::TextEnd,
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "call_1".into(),
            name: "lookup".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: "{\"q\":1}".into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    let (status, body) = send(router, "POST", "/byok/v1/messages", Some("secret"),
        json!({"model":"work/qwen/model","max_tokens":100,"messages":[{"role":"user","content":"hello"}],"stream":true})).await;
    assert_eq!(status, StatusCode::OK);
    let events = body
        .lines()
        .filter_map(|line| line.strip_prefix("event: "))
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop",
        ]
    );
    assert!(body.contains("\"index\":1"), "{body}");
}

#[tokio::test]
async fn all_protocols_preserve_cached_usage_in_streaming_and_complete_responses() {
    let (router, provider, store, _directory) = setup().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    let usage = Usage {
        input_tokens: Some(1_000),
        context_input_tokens: Some(1_000),
        output_tokens: Some(50),
        total_tokens: Some(1_050),
        cache_read_tokens: Some(800),
        cache_write_tokens: Some(20),
        reasoning_tokens: Some(10),
    };
    for (path, request, usage_pointer, cached_pointer, expected_input) in [
        (
            "/byok/v1/chat/completions",
            json!({"model":"work/qwen/model","messages":[{"role":"user","content":"hello"}]}),
            "/usage",
            "/prompt_tokens_details/cached_tokens",
            1_000,
        ),
        (
            "/byok/v1/responses",
            json!({"model":"work/qwen/model","input":"hello"}),
            "/response/usage",
            "/input_tokens_details/cached_tokens",
            1_000,
        ),
        (
            "/byok/v1/messages",
            json!({"model":"work/qwen/model","max_tokens":100,"messages":[{"role":"user","content":"hello"}]}),
            "/usage",
            "/cache_read_input_tokens",
            180,
        ),
    ] {
        for stream in [false, true] {
            provider.push(vec![
                ModelEvent::TextDelta("world".into()),
                ModelEvent::Usage(usage),
                ModelEvent::Done(FinishReason::Stop),
            ]);
            let mut request = request.clone();
            request["stream"] = json!(stream);
            let (status, body) = send(router.clone(), "POST", path, Some("secret"), request).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            let response = if stream {
                body.lines()
                    .filter_map(|line| line.strip_prefix("data: "))
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .find(|event| match path {
                        "/byok/v1/chat/completions" => event.get("usage").is_some(),
                        "/byok/v1/responses" => event["type"] == "response.completed",
                        _ => event["type"] == "message_delta",
                    })
                    .unwrap_or_else(|| panic!("missing usage event in {path}: {body}"))
            } else {
                serde_json::from_str::<Value>(&body).unwrap()
            };
            let usage = response
                .pointer(if stream { usage_pointer } else { "/usage" })
                .unwrap();
            assert_eq!(
                usage.pointer(cached_pointer),
                Some(&json!(800)),
                "{path} stream={stream}: {body}"
            );
            let input_field = if path == "/byok/v1/chat/completions" {
                "prompt_tokens"
            } else {
                "input_tokens"
            };
            assert_eq!(
                usage[input_field], expected_input,
                "{path} stream={stream}: {body}"
            );
            if path == "/byok/v1/messages" {
                assert_eq!(usage["cache_creation_input_tokens"], 20, "{body}");
            }
            if stream && path == "/byok/v1/chat/completions" {
                let finished = body.find("\"finish_reason\":\"stop\"").unwrap();
                let usage_position = body.find("\"cached_tokens\":800").unwrap();
                let done = body.find("[DONE]").unwrap();
                assert!(finished < usage_position && usage_position < done, "{body}");
            }
        }
    }
}

#[tokio::test]
async fn all_entry_and_upstream_protocol_pairs_preserve_cache_usage() {
    let (_directory, store) = fixtures::temp_store().await;
    store.create_model(&model_input()).await.unwrap();
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime, "0.1.0".into()).unwrap();
    let fake = fake_provider::FakeProvider::default();
    let inner = byok::router(store.clone(), plugins.clone(), Arc::new(fake.clone()), None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move { axum::serve(listener, inner).await.unwrap() });

    for (order, group, model_type, endpoint) in [
        (1, "bridge-chat", ModelType::OpenAi, OPENAI_CHAT_ENDPOINT),
        (
            2,
            "bridge-responses",
            ModelType::OpenAi,
            OPENAI_RESPONSES_ENDPOINT,
        ),
        (3, "bridge-messages", ModelType::Anthropic, ""),
    ] {
        let mut model = model_input();
        model.sort_order = order;
        model.display_name = format!("Bridge {group}");
        model.group_name = Some(group.into());
        model.model_type = model_type;
        model.openai_endpoint = endpoint.into();
        model.base_url = format!("http://127.0.0.1:{port}/byok/v1");
        model.model_id = "work/qwen/model".into();
        model.api_key = Some("secret".into());
        store.create_model(&model).await.unwrap();
    }
    let provider = ProviderRouter::new(
        store.clone(),
        plugins.clone(),
        NetworkClients::new(store.clone()),
        Duration::from_secs(10),
        Duration::from_secs(10),
    );
    let outer = byok::router(
        store.clone(),
        plugins,
        Arc::new(provider),
        Some(byok::NativeForwarder::new(
            store.clone(),
            NetworkClients::new(store.clone()),
            Duration::from_secs(10),
            Duration::from_secs(10),
        )),
    );
    for (path, request) in [
        (
            "/byok/v1/chat/completions",
            json!({"messages":[{"role":"user","content":"hello"}],
                "tools":[{"type":"function","function":{"name":"lookup","description":"Look up a value","parameters":{"type":"object","properties":{"q":{"type":"string"}}}}}]}),
        ),
        (
            "/byok/v1/responses",
            json!({"input":"hello",
            "tools":[{"type":"function","name":"lookup","description":"Look up a value","parameters":{"type":"object","properties":{"q":{"type":"string"}}}}]}),
        ),
        (
            "/byok/v1/messages",
            json!({"max_tokens":100,"messages":[{"role":"user","content":"hello"}],
                "tools":[{"name":"lookup","description":"Look up a value","input_schema":{"type":"object","properties":{"q":{"type":"string"}}}}]}),
        ),
    ] {
        for group in ["bridge-chat", "bridge-responses", "bridge-messages"] {
            for stream in [false, true] {
                let prior_calls: HashSet<_> = store
                    .llm_calls(100)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|call| call.call_id)
                    .collect();
                fake.push(vec![
                    ModelEvent::TextStart,
                    ModelEvent::TextDelta("world".into()),
                    ModelEvent::TextEnd,
                    ModelEvent::ToolCallStart {
                        index: 0,
                        call_id: "call_1".into(),
                        name: "lookup".into(),
                    },
                    ModelEvent::ToolCallArgumentsDelta {
                        index: 0,
                        delta: "{\"q\":\"x\"}".into(),
                    },
                    ModelEvent::ToolCallEnd { index: 0 },
                    ModelEvent::Usage(Usage {
                        input_tokens: Some(1_000),
                        context_input_tokens: Some(1_000),
                        output_tokens: Some(50),
                        total_tokens: Some(1_050),
                        cache_read_tokens: Some(800),
                        ..Usage::default()
                    }),
                    ModelEvent::Done(FinishReason::ToolUse),
                ]);
                let mut request = request.clone();
                request["model"] = json!(format!("{group}/work/qwen/model"));
                request["stream"] = json!(stream);
                let (status, body) =
                    send(outer.clone(), "POST", path, Some("secret"), request).await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{path} -> {group} stream={stream}: {body}"
                );
                assert!(
                    body.contains("world"),
                    "{path} -> {group} stream={stream}: {body}"
                );
                assert!(
                    body.contains("lookup") && body.contains("call_1"),
                    "{path} -> {group} stream={stream}: {body}"
                );
                let requests = fake.requests();
                let forwarded = requests.last().unwrap();
                assert_eq!(
                    forwarded.prompt.tools.len(),
                    1,
                    "{path} -> {group} stream={stream}"
                );
                assert_eq!(
                    forwarded.prompt.tools[0].name, "lookup",
                    "{path} -> {group} stream={stream}"
                );
                let calls = store.llm_calls(100).await.unwrap();
                let call = calls
                    .iter()
                    .find(|call| {
                        call.display_name == format!("Bridge {group}")
                            && !prior_calls.contains(&call.call_id)
                    })
                    .unwrap();
                assert_eq!(
                    call.cache_read_tokens,
                    Some(800),
                    "{path} -> {group} stream={stream}"
                );
            }
        }
    }
    assert_eq!(fake.requests().len(), 18);
    server.abort();
}

#[tokio::test]
async fn matching_http_protocols_forward_native_requests_and_responses() {
    let (directory, store) = fixtures::temp_store().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("secret".into()),
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            clear_credential: false,
        })
        .await
        .unwrap();
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime, "0.1.0".into()).unwrap();
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<(HeaderMap, Value)>();
    let upstream = Router::new().route(
        "/{*path}",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let sender = sender.clone();
            async move {
                sender.send((headers, body.clone())).unwrap();
                if body["native_error"] == true {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error":"native-rate-limit"})),
                    )
                        .into_response();
                }
                if body["stream"] == true {
                    (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        "data: {\"native_marker\":\"untouched-stream\"}\n\n",
                    )
                        .into_response()
                } else {
                    Json(json!({"native_marker":"untouched-complete","echo":body})).into_response()
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    for (order, group, model_type, endpoint, path, request) in [
        (
            1,
            "chat",
            ModelType::OpenAi,
            OPENAI_CHAT_ENDPOINT,
            "/byok/v1/chat/completions",
            json!({"messages":[{"role":"user","content":"hi"}],"native_extension":{"keep":1}}),
        ),
        (
            2,
            "responses",
            ModelType::OpenAi,
            OPENAI_RESPONSES_ENDPOINT,
            "/byok/v1/responses",
            json!({"input":[{"type":"native_unsupported","value":1}],"native_extension":{"keep":2}}),
        ),
        (
            3,
            "messages",
            ModelType::Anthropic,
            "",
            "/byok/v1/messages",
            json!({"max_tokens":100,"messages":[{"role":"user","content":[{"type":"document","source":{"type":"url","url":"https://example.com"}}]}],"native_extension":{"keep":3}}),
        ),
    ] {
        let mut model = model_input();
        model.sort_order = order;
        model.group_name = Some(group.into());
        model.model_type = model_type;
        model.openai_endpoint = endpoint.into();
        model.base_url = format!("http://127.0.0.1:{port}/byok/v1");
        model.model_id = "native-model".into();
        store.create_model(&model).await.unwrap();
        for stream in [false, true] {
            let mut request = request.clone();
            request["model"] = json!(format!("{group}/native-model"));
            request["stream"] = json!(stream);
            let (status, body) = send(
                byok::router(
                    store.clone(),
                    plugins.clone(),
                    Arc::new(fake_provider::FakeProvider::default()),
                    Some(byok::NativeForwarder::new(
                        store.clone(),
                        NetworkClients::new(store.clone()),
                        Duration::from_secs(10),
                        Duration::from_secs(10),
                    )),
                ),
                "POST",
                path,
                Some("secret"),
                request.clone(),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{path} stream={stream}: {body}");
            if stream {
                assert_eq!(body, "data: {\"native_marker\":\"untouched-stream\"}\n\n");
            } else {
                assert_eq!(
                    serde_json::from_str::<Value>(&body).unwrap()["native_marker"],
                    "untouched-complete"
                );
            }
            let (upstream_headers, forwarded) = receiver.recv().await.unwrap();
            request["model"] = json!("native-model");
            assert_eq!(forwarded, request);
            if model_type == ModelType::Anthropic {
                assert_eq!(upstream_headers["x-api-key"], "upstream");
                assert_eq!(upstream_headers["anthropic-version"], "2023-06-01");
                assert!(!upstream_headers.contains_key(header::AUTHORIZATION));
            } else {
                assert_eq!(upstream_headers[header::AUTHORIZATION], "Bearer upstream");
                assert!(!upstream_headers.contains_key("x-api-key"));
            }
        }
    }
    let mut error_request = json!({"model":"chat/native-model","messages":[],"native_error":true});
    let (status, body) = send(
        byok::router(
            store.clone(),
            plugins,
            Arc::new(fake_provider::FakeProvider::default()),
            Some(byok::NativeForwarder::new(
                store.clone(),
                NetworkClients::new(store.clone()),
                Duration::from_secs(10),
                Duration::from_secs(10),
            )),
        ),
        "POST",
        "/byok/v1/chat/completions",
        Some("secret"),
        error_request.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"],
        "native-rate-limit"
    );
    error_request["model"] = json!("native-model");
    assert_eq!(receiver.recv().await.unwrap().1, error_request);
    server.abort();
    drop(directory);
}

#[tokio::test]
async fn codex_and_claude_code_harness_gateways_use_independent_tokens_and_slot_routing() {
    let (router, provider, store, _directory) = setup().await;
    let model = store.models().await.unwrap().into_iter().next().unwrap();

    // Even with External API disabled, Codex and Claude Code harness gateways work independently.
    let codex_token = store.ensure_harness_token("codex").await.unwrap();
    store
        .set_codex_harness_settings(crbyok_server::storage::CodexHarnessSettings {
            enabled: true,
            default_model_id: Some(model.id.clone()),
            reasoning_effort: Some("high".into()),
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextDelta("codex ok".into()),
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let codex_req = Request::builder()
        .method("POST")
        .uri("/harness/codex/v1/responses")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-crbyok-harness-token", &codex_token)
        .body(Body::from(
            json!({
                "model": "work/qwen/model",
                "input": "hello codex",
                "stream": false
            })
            .to_string(),
        ))
        .unwrap();
    let codex_resp = router.clone().oneshot(codex_req).await.unwrap();
    assert_eq!(codex_resp.status(), StatusCode::OK);
    let codex_body = to_bytes(codex_resp.into_body(), usize::MAX).await.unwrap();
    let codex_json: Value = serde_json::from_slice(&codex_body).unwrap();
    assert_eq!(codex_json["output_text"], "codex ok");

    // Claude Code harness gateway: slot alias ("claude-sonnet-4-5") + count_tokens.
    let claude_token = store.ensure_harness_token("claude-code").await.unwrap();
    store
        .set_claude_code_harness_settings(crbyok_server::storage::ClaudeCodeHarnessSettings {
            enabled: true,
            default_model_id: None,
            opus_model_id: None,
            sonnet_model_id: Some(model.id.clone()),
            haiku_model_id: None,
            skip_onboarding: true,
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextDelta("claude ok".into()),
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let claude_req = Request::builder()
        .method("POST")
        .uri("/harness/claude-code/v1/messages")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {claude_token}"))
        .body(Body::from(
            json!({
                "model": "claude-sonnet-4-5-20250929",
                "max_tokens": 64,
                "messages": [{"role": "user", "content": "hello claude"}],
                "stream": false
            })
            .to_string(),
        ))
        .unwrap();
    let claude_resp = router.clone().oneshot(claude_req).await.unwrap();
    assert_eq!(claude_resp.status(), StatusCode::OK);
    let claude_body = to_bytes(claude_resp.into_body(), usize::MAX).await.unwrap();
    let claude_json: Value = serde_json::from_slice(&claude_body).unwrap();
    assert_eq!(claude_json["content"][0]["text"], "claude ok");

    let count_req = Request::builder()
        .method("POST")
        .uri("/harness/claude-code/v1/messages/count_tokens")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {claude_token}"))
        .body(Body::from(
            json!({
                "model": "claude-sonnet-4-5-20250929",
                "messages": [{"role": "user", "content": "hello claude count"}]
            })
            .to_string(),
        ))
        .unwrap();
    let count_resp = router.oneshot(count_req).await.unwrap();
    assert_eq!(count_resp.status(), StatusCode::OK);
    let count_body = to_bytes(count_resp.into_body(), usize::MAX).await.unwrap();
    let count_json: Value = serde_json::from_slice(&count_body).unwrap();
    assert!(count_json["input_tokens"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn codex_developer_role_custom_tools_and_claude_thinking_blocks_translate_cleanly() {
    let (router, provider, store, _directory) = setup().await;
    let model = store.models().await.unwrap().remove(0);

    // Enable Codex harness and send a realistic Codex Responses payload with:
    // - leading `developer` role item
    // - `reasoning` item
    // - `custom_tool_call` + `custom_tool_call_output`
    // - mid-conversation `developer` item
    // - `custom` (`apply_patch`) + built-in (`web_search`) tools
    let codex_token = store.ensure_harness_token("codex").await.unwrap();
    store
        .set_codex_harness_settings(crbyok_server::storage::CodexHarnessSettings {
            enabled: true,
            default_model_id: Some(model.id.clone()),
            reasoning_effort: None,
        })
        .await
        .unwrap();

    provider.push(vec![
        ModelEvent::ToolCallStart {
            index: 0,
            call_id: "call_patch_2".into(),
            name: "apply_patch".into(),
        },
        ModelEvent::ToolCallArgumentsDelta {
            index: 0,
            delta: r#"{"input":"*** Begin Patch\n*** End Patch"}"#.into(),
        },
        ModelEvent::ToolCallEnd { index: 0 },
        ModelEvent::Done(FinishReason::ToolUse),
    ]);
    let codex_req = Request::builder()
        .method("POST")
        .uri("/harness/codex/v1/responses")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-crbyok-harness-token", &codex_token)
        .body(Body::from(
            json!({
                "model": "work/qwen/model",
                "instructions": "Base Codex instructions.",
                "reasoning": { "effort": "high" },
                "tools": [
                    { "type": "web_search" },
                    { "type": "custom", "name": "apply_patch", "description": "Apply patch" }
                ],
                "input": [
                    {
                        "type": "message",
                        "role": "developer",
                        "content": [{ "type": "input_text", "text": "<permissions>sandbox</permissions>" }]
                    },
                    {
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": "fix the bug" }]
                    },
                    {
                        "type": "reasoning",
                        "summary": [{ "type": "summary_text", "text": "thinking..." }]
                    },
                    {
                        "type": "custom_tool_call",
                        "call_id": "call_patch_1",
                        "name": "apply_patch",
                        "input": "*** Begin Patch\n*** End Patch"
                    },
                    {
                        "type": "custom_tool_call_output",
                        "call_id": "call_patch_1",
                        "output": "Success"
                    },
                    {
                        "type": "message",
                        "role": "developer",
                        "content": [{ "type": "input_text", "text": "Mode updated" }]
                    },
                    {
                        "type": "message",
                        "role": "user",
                        "content": [{ "type": "input_text", "text": "" }]
                    }
                ],
                "stream": false
            })
            .to_string(),
        ))
        .unwrap();
    let codex_resp = router.clone().oneshot(codex_req).await.unwrap();
    let codex_status = codex_resp.status();
    let codex_body = String::from_utf8(
        to_bytes(codex_resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(codex_status, StatusCode::OK, "{codex_body}");
    let codex_json: Value = serde_json::from_str(&codex_body).unwrap();
    assert_eq!(codex_json["output"][0]["type"], "custom_tool_call");
    assert_eq!(codex_json["output"][0]["name"], "apply_patch");
    assert_eq!(
        codex_json["output"][0]["input"],
        "*** Begin Patch\n*** End Patch"
    );

    let captured = provider.requests();
    assert!(captured[0]
        .prompt
        .instructions
        .contains("Base Codex instructions."));
    assert!(captured[0]
        .prompt
        .instructions
        .contains("<permissions>sandbox</permissions>"));
    assert_eq!(captured[0].model.reasoning.effort.as_deref(), Some("high"));
    assert_eq!(captured[0].prompt.tools.len(), 1);
    assert_eq!(captured[0].prompt.tools[0].name, "apply_patch");

    // Claude Code harness: thinking/redacted_thinking history blocks + [1m] suffix.
    let claude_token = store.ensure_harness_token("claude-code").await.unwrap();
    store
        .set_claude_code_harness_settings(crbyok_server::storage::ClaudeCodeHarnessSettings {
            enabled: true,
            default_model_id: None,
            opus_model_id: None,
            sonnet_model_id: None,
            haiku_model_id: None,
            skip_onboarding: true,
        })
        .await
        .unwrap();
    provider.push(vec![
        ModelEvent::TextDelta("after thinking".into()),
        ModelEvent::Done(FinishReason::Stop),
    ]);
    let claude_req = Request::builder()
        .method("POST")
        .uri("/harness/claude-code/v1/messages")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {claude_token}"))
        .body(Body::from(
            json!({
                "model": "work/qwen/model[1m]",
                "max_tokens": 64,
                "thinking": { "type": "adaptive" },
                "output_config": { "effort": "max" },
                "messages": [
                    { "role": "user", "content": "hi" },
                    {
                        "role": "assistant",
                        "content": [
                            { "type": "thinking", "thinking": "pondering", "signature": "sig" },
                            { "type": "redacted_thinking", "data": "opaque" },
                            { "type": "text", "text": "hello" }
                        ]
                    },
                    { "role": "user", "content": "continue" }
                ],
                "stream": false
            })
            .to_string(),
        ))
        .unwrap();
    let claude_resp = router.oneshot(claude_req).await.unwrap();
    let claude_status = claude_resp.status();
    let claude_body = String::from_utf8(
        to_bytes(claude_resp.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(claude_status, StatusCode::OK, "{claude_body}");
    let claude_json: Value = serde_json::from_str(&claude_body).unwrap();
    assert_eq!(claude_json["content"][0]["text"], "after thinking");
    let captured_all = provider.requests();
    assert_eq!(
        captured_all[1].model.reasoning.effort.as_deref(),
        Some("max")
    );
    assert!(captured_all[1].model.reasoning.enabled);
    assert_eq!(captured_all[1].model.context_window_tokens, Some(1_000_000));
}

#[tokio::test]
async fn routing_groups_rebuild_auth_and_preserves_the_request_across_gateways() {
    let (_dir, store) = fixtures::temp_store().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("external".into()),
            clear_credential: false,
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
        })
        .await
        .unwrap();
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime, "0.1.0".into()).unwrap();
    let clients = NetworkClients::new(store.clone());
    let timeout = Duration::from_secs(10);
    let provider = Arc::new(ProviderRouter::new(
        store.clone(),
        plugins.clone(),
        clients.clone(),
        timeout,
        timeout,
    ));
    let router = byok::router(
        store.clone(),
        plugins,
        provider,
        Some(byok::NativeForwarder::new(
            store.clone(),
            clients,
            timeout,
            timeout,
        )),
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mock=Router::new().route("/{*path}",post(move|headers:HeaderMap,Json(body):Json<Value>|{
        let tx=tx.clone();
        async move{
            let auth=headers[header::AUTHORIZATION].to_str().unwrap().to_owned();
            tx.send((auth.clone(),body.clone())).unwrap();
            if auth=="Bearer primary"{
                return (StatusCode::TOO_MANY_REQUESTS, "quota").into_response()
            }
            if body["stream"]==true{
                return ([(header::CONTENT_TYPE,"text/event-stream")],
                  "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"backup-ok\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").into_response()
            }
            Json(json!({"answer":"backup-ok"})).into_response()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let mut input = model_input();
    input.base_url = format!("http://{addr}/primary");
    input.model_id = "m".into();
    input.group_name = Some("Primary".into());
    input.api_key = Some("primary".into());
    input.openai_endpoint = OPENAI_RESPONSES_ENDPOINT.into();
    let a = store.create_model(&input).await.unwrap();
    input.base_url = format!("http://{addr}/backup");
    input.group_name = Some("Backup".into());
    input.api_key = Some("backup".into());
    input.openai_endpoint = OPENAI_CHAT_ENDPOINT.into();
    input.model_id = "alternate".into();
    let b = store.create_model(&input).await.unwrap();
    input.group_name = Some("Small".into());
    input.base_url = format!("http://{addr}/small");
    input.context_window_tokens = Some(1);
    let small = store.create_model(&input).await.unwrap();
    let members = [&a, &small, &b]
        .map(|m| control_api::RoutingMember {
            weight: 1,
            options: Default::default(),
            model_id: m.id.clone(),
            enabled: true,
            destination: crbyok_server::provider::routing_destination(m),
        })
        .to_vec();
    let mut group = control_api::RoutingGroup {
        name: "Coding".into(),
        slug: "coding".into(),
        members,
        entries: vec![
            control_api::RouteEntry::ExternalApi,
            control_api::RouteEntry::Cursor,
        ],
        enabled: true,
        ..Default::default()
    };
    let g = store.save_routing_group(group.clone(), None).await.unwrap();
    group.slug = "other".into();
    group.name = "Other".into();
    let other = store.save_routing_group(group, None).await.unwrap();
    assert!(store
        .save_routing_group(g.clone(), Some("stale"))
        .await
        .is_err());
    for (i, path) in [
        "/byok/v1/chat/completions",
        "/byok/v1/responses",
        "/byok/v1/messages",
        "/byok/v1/chat/completions",
    ]
    .into_iter()
    .enumerate()
    {
        let mut body = if i == 1 {
            json!({"input":"hello"})
        } else {
            json!({"messages":[{"role":"user","content":"hello"}],"max_tokens":64})
        };
        body["model"] = json!(if i == 3 {
            "group/other"
        } else {
            "group/coding"
        });
        body["stream"] = json!(i >= 2);
        let (status, reply) = send(router.clone(), "POST", path, Some("external"), body).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert!(reply.contains("backup-ok"), "{reply}");
        if i < 3 {
            let (auth, first) = rx.try_recv().unwrap();
            assert_eq!(auth, "Bearer primary");
            assert_eq!(first["model"], "m");
        }
        let (auth, second) = rx.try_recv().unwrap();
        assert_eq!(auth, "Bearer backup");
        assert_eq!(second["model"], "alternate");
        assert!(rx.try_recv().is_err());
    }
    let calls = store.llm_calls(20).await.unwrap();
    assert_eq!(calls.len(), 7);
    assert!(calls.iter().all(|c| c.routing.is_some()));
    let traces = store.recent_routes(&g.id).await.unwrap();
    assert_eq!(traces.len(), 3);
    for t in traces {
        assert_eq!(
            t.steps
                .iter()
                .map(|x| x.reason.as_str())
                .collect::<Vec<_>>(),
            ["429", "context", "completed"]
        );
    }
    assert_eq!(
        store.recent_routes(&other.id).await.unwrap()[0].steps[0].reason,
        "cooldown"
    );
    let (code, _) = send(
        router.clone(),
        "POST",
        "/byok/v1/responses",
        Some("external"),
        json!({"model":"group/coding","input":"hi","previous_response_id":"private"}),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(rx.try_recv().is_err());
    // The CLI token is client-specific. A Cursor publication alone must not authorize Grok.
    for (client, path, entry) in [
        (
            "grok-cli",
            "/harness/grok/v1/chat/completions",
            control_api::RouteEntry::GrokCli,
        ),
        (
            "codex",
            "/harness/codex/v1/responses",
            control_api::RouteEntry::Codex,
        ),
        (
            "claude-code",
            "/harness/claude-code/v1/messages",
            control_api::RouteEntry::ClaudeCode,
        ),
        (
            "claude-desktop",
            "/harness/claude-desktop/v1/messages",
            control_api::RouteEntry::ClaudeDesktop,
        ),
    ] {
        let token = store.ensure_harness_token(client).await.unwrap();
        let mut group = store.routing_group(&g.id).await.unwrap();
        let request = |stream: bool| {
            let mut body = if client == "codex" {
                json!({"input":"hello"})
            } else {
                json!({"messages":[{"role":"user","content":"hello"}],"max_tokens":64})
            };
            body["model"] = json!("group/coding");
            body["stream"] = json!(stream);
            Request::builder()
                .uri(path)
                .method("POST")
                .header("x-crbyok-harness-test", "1")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let denied = router.clone().oneshot(request(false)).await.unwrap();
        assert_eq!(denied.status(), StatusCode::NOT_FOUND, "{client}");
        assert!(rx.try_recv().is_err());
        group.entries.push(entry);
        let revision = group.revision.clone();
        store
            .save_routing_group(group, Some(&revision))
            .await
            .unwrap();
        for stream in [true, false] {
            let response = router.clone().oneshot(request(stream)).await.unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            let data = String::from_utf8_lossy(&bytes);
            assert_eq!(status, StatusCode::OK, "{client} {data}");
            assert!(data.contains("backup-ok"), "{data}");
            assert_eq!(rx.try_recv().unwrap().0, "Bearer backup");
        }
    }
    let g = store.routing_group(&g.id).await.unwrap();
    let (code, _) = send(
        router,
        "POST",
        "/byok/v1/responses",
        Some("external"),
        json!({"model":"Primary/m","input":"hello"}),
    )
    .await;
    assert_eq!(code, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(rx.try_recv().unwrap().0, "Bearer primary");
    let bytes = store.export_portable_archive().await.unwrap();
    let (_dir2, store2) = fixtures::temp_store().await;
    store2.import_portable_archive(&bytes, false).await.unwrap();
    let all = store2.providers().await.unwrap();
    let models: Vec<_> = all.iter().flat_map(|p| p.models.iter()).collect();
    let imported = store2.routing_groups().await.unwrap();
    assert_eq!(imported.len(), 2);
    assert!(imported.iter().all(|g| !g.enabled));
    let candidate = &imported[0].members[2];
    assert_ne!(candidate.model_id, b.id);
    assert!(models.iter().any(|m| m.id == candidate.model_id));
    assert!(store.delete_provider(&b.provider_id).await.is_err());
    store
        .delete_routing_group(&g.id, &g.revision)
        .await
        .unwrap();
    store
        .delete_routing_group(&other.id, &other.revision)
        .await
        .unwrap();
    store.delete_provider(&b.provider_id).await.unwrap();
    server.abort();
}

#[tokio::test]
async fn cursor_group_pins_tool_results_and_keeps_successful_member_until_revoked() {
    use crbyok_server::{
        model::{
            ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedMessage, PromptSpec,
            Role, ToolResultContent,
        },
        provider::Provider,
    };
    use futures_util::StreamExt;
    use tokio_util::sync::CancellationToken;
    let (_dir, store) = fixtures::temp_store().await;
    let plugins = PluginRegistry::managed(
        store.clone(),
        PluginRuntime::managed().unwrap(),
        "0.1.0".into(),
    )
    .unwrap();
    let timeout = Duration::from_secs(10);
    let router = ProviderRouter::new(
        store.clone(),
        plugins,
        NetworkClients::new(store.clone()),
        timeout,
        timeout,
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mock=Router::new().route("/{*path}",post(move |Json(body):Json<Value>|{
        let tx=tx.clone();
        async move{
            tx.send(body["model"].as_str().unwrap().to_owned()).unwrap();
            let last=body["messages"].as_array().unwrap().last().unwrap();
            if matches!(last["content"].as_str(),Some("from-direct"|"same-owner"|"changed-owner"|"from-other-session")) {
                let prior=body["messages"].as_array().unwrap().iter().find(|m| m["content"]=="prior answer").unwrap();
                if last["content"]=="same-owner" {
                    assert_eq!(prior["reasoning_content"],"a-only");
                } else {
                    assert!(prior.get("reasoning_content").is_none());
                }
                assert!(!body.to_string().contains("direct-only"));
            }
            if body["model"]=="a" && last["content"]=="use-tool"{
                return (StatusCode::TOO_MANY_REQUESTS, "busy").into_response()
            }
            let (delta,reason)=if last["content"]=="issue-state" {
                (json!({"reasoning_content":"a-only","content":"prior answer"}),"stop")
            }else if last["content"]=="use-tool" {
                (json!({"tool_calls":[{"index":0,"id":"call-demo","type":"function","function":{"name":"read","arguments":"{}"}}]}),"tool_calls")
            }else{ (json!({"content":"ok"}),"stop") };
            let first=json!({"choices":[{"index":0,"delta":delta,"finish_reason":reason}]});
            ([(header::CONTENT_TYPE,"text/event-stream")],format!("data: {first}\n\ndata: [DONE]\n\n")).into_response()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let mut members = vec![];
    for id in ["a", "small", "c"] {
        let mut input = model_input();
        input.base_url = format!("http://{addr}/{id}");
        input.group_name = Some(id.into());
        input.model_id = id.into();
        input.context_window_tokens = Some(if id == "small" { 1 } else { 128000 });
        let m = store.create_model(&input).await.unwrap();
        members.push(control_api::RoutingMember {
            weight: 1,
            options: Default::default(),
            model_id: m.id.clone(),
            enabled: true,
            destination: crbyok_server::provider::routing_destination(&m),
        });
    }
    let mut g = store
        .save_routing_group(
            control_api::RoutingGroup {
                name: "Coding".into(),
                slug: "coding".into(),
                members,
                entries: vec![control_api::RouteEntry::Cursor],
                enabled: true,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let id = g.id.clone();
    let invoke = |session: &str, turn: &str, text: &str| {
        let (role, content) = if text == "result" {
            (
                Role::Tool,
                ProjectedContent::ToolResult(ToolResultContent {
                    call_id: "call-demo".into(),
                    name: "read".into(),
                    content: "ok".into(),
                    is_error: false,
                    image: None,
                    provider_parts: vec![],
                }),
            )
        } else {
            (
                Role::User,
                ProjectedContent::Parts(vec![ContentPart::Text { text: text.into() }]),
            )
        };
        let mut history = Vec::new();
        if matches!(
            text,
            "from-direct" | "same-owner" | "changed-owner" | "from-other-session"
        ) {
            let private = if text == "from-direct" {
                "direct-only"
            } else {
                "a-only"
            };
            history.push(ProjectedMessage {
                message_id: "prior".into(),
                role: Role::Assistant,
                content: ProjectedContent::Assistant {
                    text: "prior answer".into(),
                    thinking: private.into(),
                    calls: vec![],
                    replay_state: Some(crbyok_server::model::ProviderReplayState {
                        provider_kind: "openai_chat".into(),
                        value: json!({"reasoning_content":private}),
                    }),
                },
            });
        }
        history.push(ProjectedMessage {
            message_id: "m".into(),
            role,
            content,
        });
        let invocation = ModelInvocation {
            call_id: uuid::Uuid::new_v4().to_string(),
            run_id: turn.into(),
            conversation_id: session.into(),
            provider_call_index: 0,
            request: Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: String::new(),
                    tools: vec![],
                },
                ModelSpec::new(&id),
                history,
            )),
        };
        let mut stream = router.stream(invocation, CancellationToken::new());
        async move {
            let mut done = false;
            while let Some(ev) = stream.next().await {
                done |= matches!(ev?, ModelEvent::Done(_));
            }
            Ok::<_, crbyok_server::Error>(done)
        }
    };
    // Opening an existing Cursor conversation under a group must not require
    // the group to own private replay metadata from earlier direct turns.
    assert!(invoke("existing", "new-turn", "from-direct").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "a");
    assert!(invoke("existing", "unbound-tool", "result").await.is_err());
    assert!(rx.try_recv().is_err());
    assert!(invoke("existing", "issue", "issue-state").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "a");
    assert!(invoke("existing", "owner", "same-owner").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "a");
    assert!(
        invoke("other-session", "other-session-turn", "from-other-session")
            .await
            .unwrap()
    );
    assert_eq!(rx.try_recv().unwrap(), "a");
    assert!(invoke("s", "turn1", "use-tool").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "a");
    assert_eq!(rx.try_recv().unwrap(), "c");
    let first = store.recent_routes(&id).await.unwrap().remove(0);
    assert_eq!(
        first
            .steps
            .iter()
            .map(|s| s.reason.as_str())
            .collect::<Vec<_>>(),
        ["429", "context", "completed"]
    );
    assert!(invoke("s", "turn1", "result").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "c");
    assert!(invoke("s", "turn2", "continue").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "c");
    assert!(invoke("other", "turn3", "new").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "a");
    // Policy changes apply to fresh turns. Tool continuations never advance rotation.
    g.strategy = control_api::RouteStrategy::Weighted;
    g.policy.affinity = control_api::RouteAffinity::Turn;
    g.members[0].weight = 3;
    g = store
        .save_routing_group(g.clone(), Some(&g.revision))
        .await
        .unwrap();
    for (i, expected) in ["a", "a", "c", "a"].iter().enumerate() {
        assert!(invoke("s", "turn1", "result").await.unwrap());
        assert_eq!(rx.try_recv().unwrap(), "c");
        assert!(invoke("w", &format!("weighted-{i}"), "next").await.unwrap());
        assert_eq!(rx.try_recv().unwrap(), *expected);
    }
    g.strategy = control_api::RouteStrategy::Rotate;
    g = store
        .save_routing_group(g.clone(), Some(&g.revision))
        .await
        .unwrap();
    for (i, expected) in ["a", "c", "a"].iter().enumerate() {
        assert!(invoke("r", &format!("rotate-{i}"), "next").await.unwrap());
        assert_eq!(rx.try_recv().unwrap(), *expected);
    }
    g.strategy = control_api::RouteStrategy::Manual;
    g.manual_target = Some(g.members[0].model_id.clone());
    g = store
        .save_routing_group(g.clone(), Some(&g.revision))
        .await
        .unwrap();
    assert!(invoke("m", "manual", "use-tool").await.is_err());
    assert_eq!(rx.try_recv().unwrap(), "a");
    assert!(rx.try_recv().is_err());
    assert!(invoke("s", "turn1", "result").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "c");
    g.strategy = control_api::RouteStrategy::Ordered;
    g.policy.rules.push(control_api::RouteRule {
        min_input: 1,
        targets: vec![g.members[2].model_id.clone()],
        ..Default::default()
    });
    g = store
        .save_routing_group(g.clone(), Some(&g.revision))
        .await
        .unwrap();
    // A rule may select a different member for a later turn. A's private
    // state must neither pin the session to A nor be forwarded to C.
    assert!(invoke("existing", "changed", "changed-owner")
        .await
        .unwrap());
    assert_eq!(rx.try_recv().unwrap(), "c");
    assert!(invoke("long", "long-input", "hello world").await.unwrap());
    assert_eq!(rx.try_recv().unwrap(), "c");
    g.members[2].enabled = false;
    let rev = g.revision.clone();
    store.save_routing_group(g, Some(&rev)).await.unwrap();
    assert!(invoke("s", "turn1", "result").await.is_err());
    assert!(rx.try_recv().is_err());
    server.abort();
}

#[tokio::test]
#[ignore = "requires an isolated CRBYOK_DATA_DIR with the managed Deno runtime installed"]
async fn routing_plugin_accounts_switch_before_output_and_persist_done_patch() {
    let root = std::path::PathBuf::from(std::env::var_os("CRBYOK_DATA_DIR").unwrap());
    let plugin_id = format!("route-{}", uuid::Uuid::new_v4());
    let installed = root.join("plugins/installed");
    std::fs::create_dir_all(&installed).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("routing-")
        .tempdir_in(installed)
        .unwrap();
    std::fs::write(dir.path().join("plugin.json"),json!({"id":plugin_id,"apiVersion":1,"name":"Routing","version":"1.0.0","icon":"icon.svg","entry":"index.ts"}).to_string()).unwrap();
    std::fs::write(
        dir.path().join("index.ts"),
        include_str!("support/routing_plugin.ts"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("icon.svg"),
        "<svg xmlns='http://www.w3.org/2000/svg'/>",
    )
    .unwrap();
    let (_dir, store) = fixtures::temp_store().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("external".into()),
            clear_credential: false,
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
        })
        .await
        .unwrap();
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime.clone(), "2.0.0".into()).unwrap();
    let reset = || plugins.submit_form(&plugin_id, "account", "seed", json!({}));
    assert_eq!(reset().await.unwrap().added, 2);
    plugins.sync_models(&plugin_id, "free").await.unwrap();
    let clients = NetworkClients::new(store.clone());
    let timeout = Duration::from_secs(20);
    let provider = Arc::new(ProviderRouter::new(
        store.clone(),
        plugins.clone(),
        clients.clone(),
        timeout,
        timeout,
    ));
    let service = control::ControlService::new(
        store.clone(),
        provider.clone(),
        runtime,
        plugins.clone(),
        clients,
        "2.0.0".into(),
    )
    .unwrap();
    let auth = control::ControlAuth::new(
        Arc::from("external-api-test-token"),
        "127.0.0.1:3000".parse().unwrap(),
    )
    .unwrap();
    let router = byok::router(store.clone(), plugins.clone(), provider.clone(), None)
        .merge(control::api_router(service, auth));
    let api = "/__byok-api__/api/v2/routing-groups";
    let pool = format!("plugin:{plugin_id}/pool/a/b");
    let free = format!("plugin:{plugin_id}/free/free");
    let mut group = json!({"name":"Plugin","slug":"plugin","enabled":true,"entries":["external_api","cursor"],
        "members":[{"model_id":pool,"enabled":true,"destination":""},{"model_id":free,"enabled":true,"destination":""}]});
    let (status,body)=send(router.clone(),"POST",&format!("{api}/preview"),None,json!({"group":group,"entry":"external_api","input_tokens":0,"output_tokens":0,"tools":false,"effort":""})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let preview: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(preview["rows"][0]["accounts_ready"], 2, "{body}");
    // The two accounts expose different reset times and remaining percentages.
    let alt = format!("plugin:{plugin_id}/pool/alt");
    let ids = &preview["rows"][0]["accounts"];
    let mut candidate = group.clone();
    candidate["members"][1]["model_id"] = json!(alt);
    candidate["members"][0]["options"] = json!({"accounts":[ids[0]],"price_micros":5});
    candidate["members"][1]["options"] = json!({"accounts":[ids[1]],"price_micros":0});
    let plan = |g: &Value, input: u64| {
        let router = router.clone();
        let body = json!({"group":g,"entry":"external_api","input_tokens":input,"output_tokens":0,"tools":false,"effort":""});
        async move {
            let (code, reply) = send(router, "POST", &format!("{api}/preview"), None, body).await;
            assert_eq!(code, StatusCode::OK, "{reply}");
            serde_json::from_str::<Value>(&reply).unwrap()["rows"].clone()
        }
    };
    for (mode, second) in [
        ("ordered", false),
        ("rotate", false),
        ("weighted", true),
        ("manual", true),
        ("quota", true),
        ("usage", false),
        ("drain", false),
        ("pace_drain", true),
        ("pace", true),
        ("free", true),
        ("cheap", true),
        ("free_cheap", true),
        ("expiring", true),
        ("fast", false),
        ("fit", false),
    ] {
        candidate["strategy"] = json!(mode);
        candidate["members"][1]["weight"] = json!(3);
        candidate["manual_target"] = json!(alt);
        let rows = plan(&candidate, 0).await;
        let ranked = rows
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["rank"] == 1)
            .collect::<Vec<_>>();
        assert_eq!(ranked.len(), 1, "{mode}: {rows}");
        assert_eq!(
            ranked[0]["model_id"],
            if second { alt.as_str() } else { pool.as_str() },
            "{mode}: {rows}"
        );
        assert_eq!(
            ranked[0]["missing_metric"],
            matches!(mode, "fast" | "fit"),
            "{mode}: {rows}"
        );
        if mode == "manual" {
            assert_eq!(rows[0]["reason"], "manual");
            assert!(rows[0]["rank"].is_null());
        }
        assert_eq!(rows, plan(&candidate, 0).await, "preview changed {mode}");
    }
    candidate["strategy"] = json!("ordered");
    candidate["policy"] =
        json!({"rules":[{"max_input":500,"targets":[alt]},{"max_input":1000,"targets":[pool]}]});
    assert_eq!(plan(&candidate, 0).await[0]["model_id"], pool);
    assert_eq!(plan(&candidate, 25).await[0]["model_id"], alt);
    assert_eq!(plan(&candidate, 800).await[0]["matched_rule"], 2);
    for i in 0..2 {
        group["members"][i]["destination"] = preview["rows"][i]["destination"].clone();
    }
    let (status, body) = send(router.clone(), "POST", api, None, group).await;
    assert!(status.is_success(), "{body}");
    let mut saved: control_api::RoutingGroup = serde_json::from_str(&body).unwrap();
    // An unsaved parent has no grants yet. Check against the child's live destination.
    let mut parent = serde_json::to_value(&saved).unwrap();
    parent["members"][0]["destination"] = json!("");
    parent["members"][0]["options"] =
        json!({"source_group":saved.id,"source_revision":saved.revision});
    assert_eq!(plan(&parent, 0).await[0]["reason"], "ready");
    parent["members"][0]["options"]["source_revision"] = json!("stale");
    assert_eq!(plan(&parent, 0).await[0]["reason"], "linked");
    let invoke = |text: &str, stream: bool| {
        send(
            router.clone(),
            "POST",
            "/byok/v1/chat/completions",
            Some("external"),
            json!({"model":"group/plugin","messages":[{"role":"user","content":text}],"stream":stream}),
        )
    };
    let (status, body) = invoke("hello", true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("second-ok"), "{body}");
    let trace = store.recent_routes(&saved.id).await.unwrap().remove(0);
    assert_eq!(trace.steps.len(), 2);
    assert_eq!(trace.steps[0].reason, "resource");
    assert_eq!(trace.steps[1].account_attempt, Some(2));
    assert!(invoke("hello", false).await.1.contains("refreshed"));
    reset().await.unwrap();
    // A restricted pool must not spend a different account, even during a retry.
    let account_ids = preview["rows"][0]["accounts"].as_array().unwrap();
    assert_eq!(account_ids.len(), 2);
    let mut restricted = saved.clone();
    restricted.strategy = control_api::RouteStrategy::Manual;
    restricted.manual_target = Some(pool.clone());
    restricted.members[0].options.accounts = vec![account_ids[1].as_str().unwrap().to_owned()];
    let restricted = store
        .save_routing_group(restricted, Some(&saved.revision))
        .await
        .unwrap();
    assert!(invoke("only-second", false).await.1.contains("second-ok"));
    let latest = store.recent_routes(&saved.id).await.unwrap().remove(0);
    assert_eq!(
        latest.steps.iter().filter(|s| s.call_id.is_some()).count(),
        1
    );
    assert!(latest.features.is_some());
    // Use the same Cursor history first with the original account, then with a
    // different allowed account on the same plugin model.
    let probe =
        |session: &str, turn: &str, replay: Option<crbyok_server::model::ProviderReplayState>| {
            let mut history = Vec::new();
            if let Some(state) = replay {
                history.push(ProjectedMessage {
                    message_id: "previous".into(),
                    role: Role::Assistant,
                    content: ProjectedContent::Assistant {
                        text: "visible history".into(),
                        thinking: "account-only".into(),
                        replay_state: Some(state),
                        calls: vec![],
                    },
                });
            }
            history.push(ProjectedMessage {
                message_id: "query".into(),
                role: Role::User,
                content: ProjectedContent::Parts(vec![ContentPart::Text {
                    text: "replay-probe".into(),
                }]),
            });
            let mut stream = provider.stream(
                ModelInvocation {
                    call_id: turn.to_owned(),
                    run_id: turn.to_owned(),
                    conversation_id: session.into(),
                    provider_call_index: 0,
                    request: Arc::new(ModelRequest::new(
                        PromptSpec {
                            instructions: String::new(),
                            tools: vec![],
                        },
                        ModelSpec::new(&saved.id),
                        history,
                    )),
                },
                tokio_util::sync::CancellationToken::new(),
            );
            async move {
                let mut output = String::new();
                let mut state = None;
                while let Some(ev) = stream.next().await {
                    match ev.unwrap() {
                        ModelEvent::ProviderReplayState(replay) => state = Some(replay),
                        ModelEvent::TextDelta(text) => output.push_str(&text),
                        _ => {}
                    }
                }
                (output, state)
            }
        };
    let (output, issued) = probe("plugin-cursor", "cursor-issue", None).await;
    assert_eq!(output, "second/new/clean");
    let state = issued.unwrap();
    assert_eq!(
        probe("plugin-cursor", "cursor-same", Some(state.clone()))
            .await
            .0,
        "second/history/private"
    );
    let mut changed = restricted.clone();
    changed.members[0].options.accounts = vec![account_ids[0].as_str().unwrap().to_owned()];
    let changed = store
        .save_routing_group(changed, Some(&restricted.revision))
        .await
        .unwrap();
    assert_eq!(
        probe("plugin-cursor", "cursor-other", Some(state)).await.0,
        "first/history/clean"
    );
    // A new Cursor turn can switch from a direct Responses model to a quota
    // group. Preserve visible history, never send the old encrypted item.
    let app = Router::new().route(
        "/v1/responses",
        post(|Json(body): Json<Value>| async move {
            let input = body["input"].to_string();
            assert!(input.contains("visible history") && input.contains("replay-probe"));
            assert!(!input.contains("encrypted_content"));
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                concat!(
                    r#"data: {"type":"response.output_text.delta","delta":"responses-ok"}"#,
                    "\n\n",
                    r#"data: {"type":"response.completed","response":{"status":"completed"}}"#,
                    "\n\n"
                ),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut input = model_input();
    input.model_id = "responses-primary".into();
    input.group_name = Some("responses".into());
    input.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    input.openai_endpoint = OPENAI_RESPONSES_ENDPOINT.into();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let primary = store.create_model(&input).await.unwrap();
    let mut mixed = saved.clone();
    mixed.strategy = control_api::RouteStrategy::Quota;
    mixed.members[1].model_id = primary.id.clone();
    mixed.members[1].destination = crbyok_server::provider::routing_destination(&primary);
    mixed.members.reverse();
    let changed = store
        .save_routing_group(mixed, Some(&changed.revision))
        .await
        .unwrap();
    let prior = crbyok_server::model::ProviderReplayState {
        provider_kind: "openai_responses".into(),
        value: json!({"items":[{"type":"reasoning","encrypted_content":"old-private-data","summary":[]}]}),
    };
    assert_eq!(
        probe("direct-history", "first-group-turn", Some(prior))
            .await
            .0,
        "responses-ok"
    );
    server.abort();
    let restricted = store
        .save_routing_group(restricted, Some(&changed.revision))
        .await
        .unwrap();
    let (status, _) = invoke("exhaust", false).await;
    assert!(!status.is_success());
    assert_eq!(
        store.recent_routes(&saved.id).await.unwrap()[0]
            .steps
            .iter()
            .filter(|s| s.call_id.is_some())
            .count(),
        1
    );
    saved = store
        .save_routing_group(saved, Some(&restricted.revision))
        .await
        .unwrap();
    reset().await.unwrap();
    // Test the second member directly and verify that this is a test, not a new assignment.
    let (status,body)=send(router.clone(),"POST",&format!("{api}/{}/test",saved.id),None,json!({"group":saved,"entry":"external_api","input_tokens":0,"output_tokens":0,"tools":false,"effort":"","test_member":free})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tested: control_api::RouteTrace = serde_json::from_str(&body).unwrap();
    assert!(tested.test);
    assert_eq!(
        tested
            .steps
            .iter()
            .find(|s| s.call_id.is_some())
            .unwrap()
            .model_id,
        free
    );
    let (_, body) = invoke("run-tool", false).await;
    assert!(body.contains("route-tool"), "{body}");
    // Both accounts are ready again, but the tool result belongs to the second.
    reset().await.unwrap();
    let result = json!({"model":"group/plugin","messages":[
        {"role":"user","content":"run-tool"},
        {"role":"assistant","tool_calls":[{"id":"route-tool","type":"function","function":{"name":"read","arguments":"{}"}}]},
        {"role":"tool","tool_call_id":"route-tool","content":"ok"}
    ]});
    let (status, body) = send(
        router.clone(),
        "POST",
        "/byok/v1/chat/completions",
        Some("external"),
        result.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("second-ok"), "{body}");
    assert_eq!(
        store.recent_routes(&saved.id).await.unwrap()[0].steps.len(),
        1
    );
    let (_, body) = invoke("exhaust", false).await;
    assert!(body.contains("free-ok"), "{body}");
    assert_eq!(
        store.recent_routes(&saved.id).await.unwrap()[0].steps.len(),
        3
    );
    reset().await.unwrap();
    let (_, body) = invoke("partial", false).await;
    assert!(!body.contains("free-ok"));
    assert_eq!(
        store.recent_routes(&saved.id).await.unwrap()[0].steps.len(),
        1
    );

    // An account-free plugin must work through the actual harness endpoints.
    use control_api::RouteEntry;
    let mut published = saved.clone();
    published.members.remove(0);
    published.entries.extend([
        RouteEntry::Codex,
        RouteEntry::ClaudeCode,
        RouteEntry::ClaudeDesktop,
        RouteEntry::GrokCli,
    ]);
    published = store
        .save_routing_group(published, Some(&saved.revision))
        .await
        .unwrap();
    let mut desktop = store.claude_desktop_harness_settings().await.unwrap();
    desktop.sonnet_model_id = Some(published.id.clone());
    store
        .set_claude_desktop_harness_settings(desktop)
        .await
        .unwrap();
    for (client, prefix, endpoint) in [
        ("codex", "codex", "responses"),
        ("claude-code", "claude-code", "messages"),
        ("claude-desktop", "claude-desktop", "messages"),
        ("grok-cli", "grok", "chat/completions"),
    ] {
        let token = store.ensure_harness_token(client).await.unwrap();
        let public_id = if client == "claude-desktop" {
            "claude-sonnet-5"
        } else {
            "group/plugin"
        };
        for operation in ["models", endpoint] {
            let listing = operation == "models";
            let body = if listing {
                Body::empty()
            } else {
                let data = if client == "codex" {
                    json!({"model":"group/plugin","input":"hello"})
                } else {
                    json!({"model":public_id,"messages":[{"role":"user","content":"hello"}],"max_tokens":64})
                };
                Body::from(data.to_string())
            };
            let req = Request::builder()
                .uri(format!("/harness/{prefix}/v1/{operation}"))
                .method(if listing { "GET" } else { "POST" })
                .header("x-crbyok-harness-test", "1")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)
                .unwrap();
            let reply = router.clone().oneshot(req).await.unwrap();
            let code = reply.status();
            let data = to_bytes(reply.into_body(), 1024 * 1024).await.unwrap();
            let text = String::from_utf8_lossy(&data);
            assert_eq!(code, StatusCode::OK, "{client}: {text}");
            assert!(
                text.contains(if listing { public_id } else { "free-ok" }),
                "{client}: {text}"
            );
        }
    }
    use crbyok_server::{
        model::{
            ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedMessage, PromptSpec,
            Role,
        },
        provider::Provider,
    };
    use futures_util::StreamExt;
    let request = ModelRequest::new(
        PromptSpec {
            instructions: String::new(),
            tools: vec![],
        },
        ModelSpec::new(&saved.id),
        vec![ProjectedMessage {
            message_id: "m".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text { text: "hi".into() }]),
        }],
    );
    let mut events = provider.stream(
        ModelInvocation {
            call_id: "cursor-plugin".into(),
            run_id: "turn".into(),
            conversation_id: "session".into(),
            provider_call_index: 0,
            request: Arc::new(request),
        },
        tokio_util::sync::CancellationToken::new(),
    );
    let mut done = 0;
    while let Some(event) = events.next().await {
        if matches!(event.unwrap(), ModelEvent::Done(_)) {
            done += 1;
        }
    }
    assert_eq!(done, 1);
    plugins
        .set_model_enabled(
            &plugin_id,
            "free",
            &control_api::PluginModelEnabledRequest {
                model_id: "free".into(),
                enabled: false,
                display_name: None,
                image_generation: None,
                visible_clients: None,
            },
        )
        .await
        .unwrap();
    let (code, body) = invoke("disabled", false).await;
    assert!(!code.is_success() && !body.contains("free-ok"), "{body}");
    saved.revision = published.revision;

    let mock=Router::new().route("/{*path}",post(||async{
        ([(header::CONTENT_TYPE,"text/event-stream")],
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"built-in-ok\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut input = model_input();
    input.base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let builtin = store.create_model(&input).await.unwrap();
    saved.members[1].model_id = builtin.id.clone();
    saved.members[1].destination = crbyok_server::provider::routing_destination(&builtin);
    store
        .save_routing_group(saved.clone(), Some(&saved.revision))
        .await
        .unwrap();
    reset().await.unwrap();
    let (_, body) = invoke("exhaust", true).await;
    assert!(body.contains("built-in-ok"), "{body}");
    let trace = store.recent_routes(&saved.id).await.unwrap().remove(0);
    assert_eq!(trace.steps.len(), 3);
    assert_eq!(trace.steps[2].model_id, builtin.id);
    assert!(trace.steps.iter().all(|s| s.call_id.is_some()));
    task.abort();
    let _ = task.await;
    // Refused connection before any response can switch from a built-in to a plugin.
    let mut mixed = store.routing_group(&saved.id).await.unwrap();
    mixed.members.reverse();
    let rev = mixed.revision.clone();
    mixed = store.save_routing_group(mixed, Some(&rev)).await.unwrap();
    reset().await.unwrap();
    let (code, body) = invoke("reverse", false).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert!(body.contains("second-ok"), "{body}");
    let trace = store.recent_routes(&mixed.id).await.unwrap().remove(0);
    assert_eq!(trace.steps.len(), 3);
    assert_eq!(trace.steps[0].model_id, builtin.id);
    assert_eq!(trace.steps[2].account_attempt, Some(2));

    let rev = mixed.revision.clone();
    mixed.strategy = control_api::RouteStrategy::Manual;
    mixed.manual_target = Some(builtin.id.clone());
    store.save_routing_group(mixed, Some(&rev)).await.unwrap();
    let archive = store.export_portable_archive().await.unwrap();
    let (_target_dir, target) = fixtures::temp_store().await;
    target
        .import_portable_archive(&archive, false)
        .await
        .unwrap();
    let groups = target.routing_groups().await.unwrap();
    assert_eq!(groups.len(), 1);
    let imported = &groups[0];
    assert!(!imported.enabled);
    assert!(imported.members.iter().all(|m| m.destination.is_empty()));
    assert_eq!(imported.members[1].model_id, pool);
    assert_eq!(
        imported.manual_target.as_ref(),
        Some(&imported.members[0].model_id)
    );
}

#[tokio::test]
async fn group_policy_rules_links_and_history_survive_storage() {
    use control_api::{RouteAffinity, RouteEntry, RouteRule, RoutingGroup, RoutingMember};
    let (_dir, store) = fixtures::temp_store().await;
    let model = store.create_model(&model_input()).await.unwrap();
    let member = RoutingMember {
        model_id: model.id.clone(),
        destination: crbyok_server::provider::routing_destination(&model),
        weight: 4,
        enabled: true,
        options: Default::default(),
    };
    let mut g = RoutingGroup {
        name: "Daily".into(),
        slug: "daily".into(),
        entries: vec![RouteEntry::Cursor],
        enabled: true,
        members: vec![member],
        ..Default::default()
    };
    g.policy.note = "note".into();
    g.policy.affinity = RouteAffinity::Strict;
    g.policy.rules.push(RouteRule {
        targets: vec![model.id.clone()],
        images: true,
        ..Default::default()
    });
    let first = store.save_routing_group(g, None).await.unwrap();
    assert_eq!(store.routing_group(&first.id).await.unwrap(), first);
    let mut second = first.clone();
    second.slug = "daily-2".into();
    second.enabled = false;
    let second = store
        .save_routing_group(second, Some(&first.revision))
        .await
        .unwrap();
    assert_eq!(
        store.routing_versions(&first.id).await.unwrap(),
        vec![first.clone()]
    );
    assert_eq!(first.members, second.members);
    assert!(store
        .save_routing_group(first.clone(), Some(&first.revision))
        .await
        .is_err());
    let mut cycle = second.clone();
    cycle.members[0].options.source_group = second.id.clone();
    assert!(store
        .save_routing_group(cycle, Some(&second.revision))
        .await
        .is_err());
    let mut invalid = second.clone();
    invalid.policy.rules[0].targets = vec!["missing".into()];
    assert!(store
        .save_routing_group(invalid, Some(&second.revision))
        .await
        .is_err());
    assert_eq!(store.routing_group(&first.id).await.unwrap(), second);
    store
        .delete_routing_group(&second.id, &second.revision)
        .await
        .unwrap();
    assert!(store
        .reserved_group_slugs()
        .await
        .unwrap()
        .contains(&second.slug));
}

#[tokio::test]
async fn advanced_group_policy_applies_to_real_attempts() {
    use control_api::{RouteEntry, RoutingGroup, RoutingMember};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (_dir, store) = fixtures::temp_store().await;
    store
        .set_external_api_settings(ExternalApiSettingsInput {
            enabled: true,
            api_key: Some("external".into()),
            clear_credential: false,
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
        })
        .await
        .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let count = Arc::new(AtomicUsize::new(0));
    let mock = Router::new().route(
        "/{*path}",
        post(move |Json(body): Json<Value>| {
            let tx = tx.clone();
            let count = count.clone();
            async move {
                tx.send(body.clone()).unwrap();
                let text = body.to_string();
                let headers = [(header::CONTENT_TYPE, "text/event-stream")];
                if text.contains("role-only") && body["model"] == "first" {
                    let data = json!({"choices":[{"index":0,"delta":{"role":"assistant"}}]});
                    let stream = async_stream::stream! {
                        yield Ok::<_, std::io::Error>(format!("data: {data}\n\n"));
                        std::future::pending::<()>().await;
                    };
                    return (headers, Body::from_stream(stream)).into_response();
                }
                if text.contains("rate-me") && body["model"] == "first" {
                    return StatusCode::TOO_MANY_REQUESTS.into_response();
                }
                if text.contains("busy-once") && count.fetch_add(1, Ordering::SeqCst) == 0 {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                let reply = if text.contains("Classify the difficulty") {
                    "high"
                } else {
                    "answer"
                };
                let data = json!({"choices":[{"index":0,"delta":{"content":reply},"finish_reason":"stop"}]});
                (headers, format!("data: {data}\n\ndata: [DONE]\n\n")).into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let mut group = RoutingGroup {
        name: "Smart".into(),
        slug: "smart".into(),
        entries: vec![RouteEntry::ExternalApi],
        enabled: true,
        ..Default::default()
    };
    for name in ["first", "second"] {
        let mut input = model_input();
        input.base_url = format!("http://{addr}/{name}");
        input.model_id = name.into();
        input.group_name = Some(name.into());
        input.supported_reasoning_levels = Some(vec!["low".into(), "high".into()]);
        let model = store.create_model(&input).await.unwrap();
        group.members.push(RoutingMember {
            destination: crbyok_server::provider::routing_destination(&model),
            model_id: model.id,
            weight: 1,
            enabled: true,
            options: Default::default(),
        });
    }
    group.policy.first_token_ms = 1000;
    group.policy.rate_limited_last = true;
    group.policy.effort_levels = vec!["low".into(), "xhigh".into()];
    group.policy.output = 123;
    group.policy.compact_at = 30000;
    group.policy.largest_context = true;
    let mut group = store.save_routing_group(group, None).await.unwrap();
    let runtime = PluginRuntime::managed().unwrap();
    let plugins = PluginRegistry::managed(store.clone(), runtime, "0.1.0".into()).unwrap();
    let timeout = Duration::from_secs(10);
    let provider = ProviderRouter::new(
        store.clone(),
        plugins.clone(),
        NetworkClients::new(store.clone()),
        timeout,
        timeout,
    );
    let api = byok::router(store.clone(), plugins, Arc::new(provider), None);
    let chat = |text: &str| {
        send(
            api.clone(),
            "POST",
            "/byok/v1/chat/completions",
            Some("external"),
            json!({
                "model":"group/smart","max_tokens":500,"reasoning_effort":"xhigh","messages":[{"role":"user","content":text}]
            }),
        )
    };
    let (status, body) = send(
        api.clone(),
        "POST",
        "/byok/v1/chat/completions",
        Some("external"),
        json!({"model":"group/smart","stream":true,"messages":[{"role":"user","content":"role-only"}]}),
    ).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.matches("answer").count(), 1, "{body}");
    assert_eq!(body.matches("[DONE]").count(), 1, "{body}");
    assert_eq!(rx.try_recv().unwrap()["model"], "first");
    assert_eq!(rx.try_recv().unwrap()["model"], "second");
    assert!(rx.try_recv().is_err());
    let (status, reply) = chat("rate-me").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let first = rx.try_recv().unwrap();
    assert_eq!(first["model"], "first");
    assert_eq!(first["max_completion_tokens"], 123);
    assert_eq!(first["reasoning_effort"], "high");
    assert_eq!(rx.try_recv().unwrap()["model"], "second");
    assert_eq!(chat("next").await.0, StatusCode::OK);
    assert_eq!(rx.try_recv().unwrap()["model"], "second");
    assert!(rx.try_recv().is_err());
    group.members.remove(0);
    group.policy.wait_ms = 4000;
    group.policy.always_mask = true;
    group = store
        .save_routing_group(group.clone(), Some(&group.revision))
        .await
        .unwrap();
    store
        .set_redaction_settings(crbyok_server::redaction::RedactionSettings {
            enabled: false,
            custom_words: vec!["maskThisWord".into()],
            ..Default::default()
        })
        .await
        .unwrap();
    let (status, reply) = chat("busy-once maskThisWord").await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    for _ in 0..2 {
        let attempt = rx.try_recv().unwrap();
        assert!(!attempt.to_string().contains("maskThisWord"));
    }
    group.policy.review_sensitive = true;
    group = store
        .save_routing_group(group.clone(), Some(&group.revision))
        .await
        .unwrap();
    assert_ne!(chat("maskThisWord").await.0, StatusCode::OK);
    assert!(rx.try_recv().is_err());
    group.policy.classifier = group.members[0].model_id.clone();
    store
        .save_routing_group(group.clone(), Some(&group.revision))
        .await
        .unwrap();
    assert_eq!(chat("please classify").await.0, StatusCode::OK);
    let classifier = rx.try_recv().unwrap();
    assert!(classifier.to_string().contains("Classify the difficulty"));
    assert_eq!(rx.try_recv().unwrap()["reasoning_effort"], "high");
    assert!(rx.try_recv().is_err());
    server.abort();
}
