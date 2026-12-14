//! Runs explicit, bounded probes without changing takeover state or recording model payloads.
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{extract::State, Json};
use futures_util::StreamExt;
use reqwest::{redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    config::{ProviderConfig, ProviderKind},
    local_app::{CaState, CursorHarnessStatus, IntegrationState},
    model::{
        ContentPart, ModelConfig, ModelInvocation, ModelRequest, ModelSpec, ProjectedContent,
        ProjectedMessage, PromptSpec, ProviderType, Role,
    },
    plugin::{PluginModelReadiness, PluginRegistry, ADAPTER_ID_PREFIX},
    provider::{
        AnthropicProvider, GeminiProvider, ModelEvent, OpenAiChatProvider, OpenAiResponsesProvider,
        Provider,
    },
    Error, Result,
};

use super::ControlService;

const TCP_TIMEOUT: Duration = Duration::from_secs(3);
const HTTPS_TIMEOUT: Duration = Duration::from_secs(8);
const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(5);
const MODEL_TIMEOUT: Duration = Duration::from_secs(45);
const MODEL_OUTPUT_TOKENS: u64 = 256;
const CONNECTED_URL: &str = "https://api2.cursor.sh/aiserver.v1.NetworkService/IsConnected";
const EMPTY_CONNECT_MESSAGE: &[u8] = &[0, 0, 0, 0, 0];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SelfTestInput {
    pub model_id: Option<String>,
    /// Sending a model request can incur provider charges; never inferred from model selection.
    pub paid_model_test: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, Serialize)]
pub struct SelfTestCheck {
    pub layer: &'static str,
    pub status: CheckStatus,
    /// Translation key suffix. Raw transport errors, URLs and provider output are never returned.
    pub code: &'static str,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

impl SelfTestCheck {
    fn new(layer: &'static str, status: CheckStatus, code: &'static str) -> Self {
        Self {
            layer,
            status,
            code,
            duration_ms: 0,
            http_status: None,
        }
    }

    fn elapsed(mut self, started: Instant) -> Self {
        self.duration_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SelfTestReport {
    pub passed: bool,
    /// These probes do not exercise Cursor's complete agent/protocol round trip.
    pub full_cursor_roundtrip: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    pub paid_model_test: bool,
    pub checks: Vec<SelfTestCheck>,
}

enum SelectedModel {
    Builtin(Box<ModelConfig>),
    Plugin(String),
}

impl SelectedModel {
    fn id(&self) -> String {
        match self {
            Self::Builtin(model) => model.id.clone(),
            Self::Plugin(id) => id.clone(),
        }
    }
}

/// Invoked only by the authenticated POST route. Status and diagnostics never call this function.
pub async fn run(
    State(service): State<ControlService>,
    Json(input): Json<SelfTestInput>,
) -> Result<Json<SelfTestReport>> {
    if input.paid_model_test && input.model_id.is_none() {
        return Err(Error::Config(
            "select a saved model before requesting a paid self-test".into(),
        ));
    }
    let selected = match input.model_id.as_deref() {
        Some(id) if id.starts_with(ADAPTER_ID_PREFIX) => {
            service
                .plugin_registry()
                .plan_model(id)
                .await
                .map_err(|_| Error::Config("select a saved model for the self-test".into()))?;
            Some(SelectedModel::Plugin(id.to_owned()))
        }
        Some(id) => Some(SelectedModel::Builtin(Box::new(
            service
                .models()
                .await
                .map_err(|_| Error::Store("self-test could not read saved models".into()))?
                .into_iter()
                .find(|model| model.id == id)
                .ok_or_else(|| Error::Config("select a saved model for the self-test".into()))?,
        ))),
        None => None,
    };
    let harness = service.cursor_harness();
    let status = harness
        .snapshot()
        .await
        .map_err(|_| Error::Store("self-test could not read takeover state".into()))?;
    let mut checks = state_checks(&status);
    checks.push(tcp_check("backend_tcp", harness.selftest_backend_addr()).await);
    let proxy_addr = status.proxy_url.as_deref().and_then(local_proxy_addr);
    let proxy_check = if status.proxy_url.is_some() && proxy_addr.is_none() {
        SelfTestCheck::new("proxy_tcp", CheckStatus::Failed, "proxy_not_local")
    } else {
        tcp_check("proxy_tcp", proxy_addr).await
    };
    let proxy_listening = proxy_check.status == CheckStatus::Passed;
    checks.push(proxy_check);
    checks.push(if proxy_listening {
        match harness.selftest_ca_certificate().await {
            Ok(certificate) => {
                proxy_https_check(proxy_addr.expect("checked proxy address"), &certificate).await
            }
            Err(_) => SelfTestCheck::new(
                "proxy_https",
                CheckStatus::Failed,
                "ca_certificate_unavailable",
            ),
        }
    } else {
        SelfTestCheck::new("proxy_https", CheckStatus::Skipped, "proxy_unavailable")
    });

    match &selected {
        Some(SelectedModel::Builtin(model)) => {
            // Reuse the configured outbound proxy, while keeping redirects and all time budgets explicit.
            let client = async {
                crate::network::client_builder(service.store())
                    .await?
                    .redirect(Policy::none())
                    .connect_timeout(TCP_TIMEOUT)
                    .timeout(MODEL_TIMEOUT)
                    .build()
                    .map_err(Error::from)
            }
            .await;
            match client {
                Ok(client) => {
                    // A paid probe sends a real request, so it needs the stored key.
                    let api_key = if input.paid_model_test {
                        match service.store().model_api_key(model).await {
                            Ok(api_key) => api_key,
                            Err(_) => {
                                checks.push(SelfTestCheck::new(
                                    "model_call",
                                    CheckStatus::Failed,
                                    "credential_unavailable",
                                ));
                                String::new()
                            }
                        }
                    } else {
                        String::new()
                    };
                    let default_headers =
                        service.default_headers_settings().await.unwrap_or_default();
                    checks.extend(
                        model_checks(
                            &client,
                            model,
                            &api_key,
                            &default_headers,
                            input.paid_model_test,
                        )
                        .await,
                    )
                }
                Err(_) => {
                    checks.push(SelfTestCheck::new(
                        "upstream",
                        CheckStatus::Failed,
                        "upstream_client_failed",
                    ));
                    checks.push(if input.paid_model_test {
                        SelfTestCheck::new(
                            "model_call",
                            CheckStatus::Failed,
                            "upstream_client_failed",
                        )
                    } else {
                        SelfTestCheck::new(
                            "model_call",
                            CheckStatus::Skipped,
                            "paid_test_not_requested",
                        )
                    });
                }
            }
        }
        Some(SelectedModel::Plugin(model_id)) => {
            checks.extend(
                plugin_model_checks(service.plugin_registry(), model_id, input.paid_model_test)
                    .await,
            );
        }
        None => {
            checks.push(SelfTestCheck::new(
                "upstream",
                CheckStatus::Skipped,
                "model_not_selected",
            ));
            checks.push(SelfTestCheck::new(
                "model_call",
                CheckStatus::Skipped,
                "paid_test_not_requested",
            ));
        }
    }

    Ok(Json(SelfTestReport {
        passed: !checks
            .iter()
            .any(|check| check.status == CheckStatus::Failed),
        full_cursor_roundtrip: false,
        model_id: selected.map(|model| model.id()),
        paid_model_test: input.paid_model_test,
        checks,
    }))
}

fn state_checks(status: &CursorHarnessStatus) -> Vec<SelfTestCheck> {
    let (ca_status, ca_code) = match status.ca {
        CaState::Ready => (CheckStatus::Passed, "ca_ready"),
        CaState::Missing => (CheckStatus::Failed, "ca_missing"),
        CaState::Untrusted => (CheckStatus::Failed, "ca_untrusted"),
        CaState::Invalid => (CheckStatus::Failed, "ca_invalid"),
    };
    let (takeover_status, takeover_code) = match status.integration {
        IntegrationState::Enabled if status.settings_applied => {
            (CheckStatus::Passed, "takeover_ready")
        }
        IntegrationState::Disabled => (CheckStatus::Failed, "takeover_disabled"),
        _ => (CheckStatus::Failed, "takeover_degraded"),
    };
    vec![
        SelfTestCheck::new("ca", ca_status, ca_code),
        SelfTestCheck::new("takeover", takeover_status, takeover_code),
    ]
}

fn local_proxy_addr(value: &str) -> Option<SocketAddr> {
    let url = Url::parse(value).ok()?;
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let address = match url.host()? {
        url::Host::Ipv4(address) => SocketAddr::from((address, url.port_or_known_default()?)),
        url::Host::Ipv6(address) => SocketAddr::from((address, url.port_or_known_default()?)),
        _ => return None,
    };
    (address.ip().is_loopback() && address.port() != 0).then_some(address)
}

async fn tcp_check(layer: &'static str, address: Option<SocketAddr>) -> SelfTestCheck {
    let (unavailable, not_local, ok, failed, timed_out) = if layer == "backend_tcp" {
        (
            "backend_unavailable",
            "backend_not_local",
            "backend_tcp_ok",
            "backend_tcp_failed",
            "backend_tcp_timeout",
        )
    } else {
        (
            "proxy_unavailable",
            "proxy_not_local",
            "proxy_tcp_ok",
            "proxy_tcp_failed",
            "proxy_tcp_timeout",
        )
    };
    let Some(address) = address else {
        return SelfTestCheck::new(layer, CheckStatus::Failed, unavailable);
    };
    if !address.ip().is_loopback() || address.port() == 0 {
        return SelfTestCheck::new(layer, CheckStatus::Failed, not_local);
    }
    let started = Instant::now();
    match tokio::time::timeout(TCP_TIMEOUT, TcpStream::connect(address)).await {
        Ok(Ok(_)) => SelfTestCheck::new(layer, CheckStatus::Passed, ok),
        Ok(Err(_)) => SelfTestCheck::new(layer, CheckStatus::Failed, failed),
        Err(_) => SelfTestCheck::new(layer, CheckStatus::Failed, timed_out),
    }
    .elapsed(started)
}

async fn proxy_https_check(proxy: SocketAddr, ca_pem: &[u8]) -> SelfTestCheck {
    let started = Instant::now();
    let client = (|| -> std::result::Result<Client, reqwest::Error> {
        let certificate = reqwest::Certificate::from_pem(ca_pem)?;
        Client::builder()
            .no_proxy()
            .proxy(reqwest::Proxy::all(format!("http://{proxy}"))?)
            .tls_built_in_root_certs(false)
            .add_root_certificate(certificate)
            .https_only(true)
            .redirect(Policy::none())
            .connect_timeout(TCP_TIMEOUT)
            .timeout(HTTPS_TIMEOUT)
            .build()
    })();
    let Ok(client) = client else {
        return SelfTestCheck::new(
            "proxy_https",
            CheckStatus::Failed,
            "ca_certificate_unavailable",
        )
        .elapsed(started);
    };
    let probe = async {
        let mut response = client
            .post(CONNECTED_URL)
            .header(reqwest::header::CONTENT_TYPE, "application/proto")
            .header("connect-protocol-version", "1")
            .body(EMPTY_CONNECT_MESSAGE)
            .send()
            .await?;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let expected_headers =
            status == 200 && content_type.split(';').next() == Some("application/proto");
        // A status alone could be a proxy error page. Require the exact empty Connect response,
        // and never buffer an arbitrary response body from a broken proxy.
        let mut body = Vec::with_capacity(EMPTY_CONNECT_MESSAGE.len());
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > EMPTY_CONNECT_MESSAGE.len().saturating_sub(body.len()) {
                return Ok::<_, reqwest::Error>((false, status));
            }
            body.extend_from_slice(&chunk);
        }
        Ok((expected_headers && body == EMPTY_CONNECT_MESSAGE, status))
    };
    let mut check = match tokio::time::timeout(HTTPS_TIMEOUT, probe).await {
        Ok(Ok((valid, status))) => {
            let mut check = SelfTestCheck::new(
                "proxy_https",
                if valid {
                    CheckStatus::Passed
                } else {
                    CheckStatus::Failed
                },
                if valid {
                    "proxy_https_ok"
                } else {
                    "proxy_https_unexpected_response"
                },
            );
            check.http_status = Some(status);
            check
        }
        Ok(Err(error)) => SelfTestCheck::new(
            "proxy_https",
            CheckStatus::Failed,
            if error.is_timeout() {
                "proxy_https_timeout"
            } else {
                "proxy_https_failed"
            },
        ),
        Err(_) => SelfTestCheck::new("proxy_https", CheckStatus::Failed, "proxy_https_timeout"),
    };
    check.duration_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    check
}

async fn plugin_model_checks(
    plugins: &PluginRegistry,
    model_id: &str,
    paid: bool,
) -> [SelfTestCheck; 2] {
    let started = Instant::now();
    let readiness = plugins.check_model_ready(model_id).await;
    let upstream = match readiness {
        PluginModelReadiness::Ready => {
            SelfTestCheck::new("upstream", CheckStatus::Passed, "plugin_model_ready")
        }
        PluginModelReadiness::RuntimeUnavailable => SelfTestCheck::new(
            "upstream",
            CheckStatus::Failed,
            "plugin_runtime_unavailable",
        ),
        PluginModelReadiness::ResourceUnavailable => SelfTestCheck::new(
            "upstream",
            CheckStatus::Failed,
            "plugin_resource_unavailable",
        ),
        PluginModelReadiness::ModelUnavailable => {
            SelfTestCheck::new("upstream", CheckStatus::Failed, "plugin_model_unavailable")
        }
    }
    .elapsed(started);
    let call = if !paid {
        SelfTestCheck::new(
            "model_call",
            CheckStatus::Skipped,
            "paid_test_not_requested",
        )
    } else if readiness != PluginModelReadiness::Ready {
        SelfTestCheck::new("model_call", CheckStatus::Failed, upstream.code)
    } else {
        minimal_plugin_model_check(plugins, model_id).await
    };
    [upstream, call]
}

async fn minimal_plugin_model_check(plugins: &PluginRegistry, model_id: &str) -> SelfTestCheck {
    let started = Instant::now();
    let cancellation = CancellationToken::new();
    let test_id = format!("selftest-{}", uuid::Uuid::new_v4());
    let mut spec = ModelSpec::new(model_id);
    spec.max_output_tokens = Some(MODEL_OUTPUT_TOKENS);
    let invocation = ModelInvocation {
        call_id: test_id.clone(),
        run_id: test_id.clone(),
        conversation_id: test_id,
        provider_call_index: 0,
        request: std::sync::Arc::new(ModelRequest::new(
            PromptSpec {
                instructions: String::new(),
                tools: Vec::new(),
            },
            spec,
            vec![ProjectedMessage {
                message_id: "selftest".into(),
                role: Role::User,
                content: ProjectedContent::Parts(vec![ContentPart::Text {
                    text: "Reply OK.".into(),
                }]),
            }],
        )),
    };
    let probe = async {
        let mut stream = plugins.stream_model(invocation, cancellation.clone(), None);
        let mut response_received = false;
        let mut completed = false;
        while let Some(event) = stream.next().await {
            match event? {
                ModelEvent::TextDelta(text) | ModelEvent::ThinkingDelta(text) => {
                    response_received |= !text.trim().is_empty();
                }
                ModelEvent::Done(_) => {
                    completed = true;
                    break;
                }
                _ => {}
            }
        }
        Ok::<_, Error>((completed, response_received))
    };
    let check = match tokio::time::timeout(MODEL_TIMEOUT, probe).await {
        Ok(Ok((true, true))) => {
            SelfTestCheck::new("model_call", CheckStatus::Passed, "model_call_ok")
        }
        Ok(Ok((true, false))) => {
            SelfTestCheck::new("model_call", CheckStatus::Failed, "model_call_empty")
        }
        Ok(Ok((false, _))) | Ok(Err(_)) => {
            SelfTestCheck::new("model_call", CheckStatus::Failed, "model_call_failed")
        }
        Err(_) => SelfTestCheck::new("model_call", CheckStatus::Failed, "model_call_timeout"),
    };
    cancellation.cancel();
    check.elapsed(started)
}

async fn model_checks(
    client: &Client,
    model: &ModelConfig,
    api_key: &str,
    default_headers: &crate::storage::DefaultHeadersSettings,
    paid: bool,
) -> [SelfTestCheck; 2] {
    let upstream = match model
        .request_url()
        .ok()
        .and_then(|value| Url::parse(&value).ok())
    {
        Some(mut url) if matches!(url.scheme(), "http" | "https") => {
            // This only proves HTTP reachability. HEAD sends no generation request, auth headers,
            // URL credentials or query parameters, and HTTP error statuses still prove reachability.
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.set_query(None);
            url.set_fragment(None);
            if model.provider_type() == ProviderType::Gemini {
                let path = url.path().trim_end_matches('/').to_owned();
                if !path.contains(":generateContent")
                    && !path.contains(":streamGenerateContent")
                    && !path.ends_with("/models")
                {
                    url.set_path(&format!("{path}/models"));
                }
            }
            upstream_check(client, url).await
        }
        _ => SelfTestCheck::new("upstream", CheckStatus::Failed, "upstream_endpoint_invalid"),
    };
    let call = if paid {
        minimal_model_check(client, model, api_key, default_headers).await
    } else {
        SelfTestCheck::new(
            "model_call",
            CheckStatus::Skipped,
            "paid_test_not_requested",
        )
    };
    [upstream, call]
}

async fn upstream_check(client: &Client, url: Url) -> SelfTestCheck {
    let started = Instant::now();
    match tokio::time::timeout(
        UPSTREAM_TIMEOUT,
        client.head(url).timeout(UPSTREAM_TIMEOUT).send(),
    )
    .await
    {
        Ok(Ok(response)) => {
            let mut check =
                SelfTestCheck::new("upstream", CheckStatus::Passed, "upstream_reachable");
            check.http_status = Some(response.status().as_u16());
            check
        }
        Ok(Err(error)) => SelfTestCheck::new(
            "upstream",
            CheckStatus::Failed,
            if error.is_timeout() {
                "upstream_timeout"
            } else {
                "upstream_failed"
            },
        ),
        Err(_) => SelfTestCheck::new("upstream", CheckStatus::Failed, "upstream_timeout"),
    }
    .elapsed(started)
}

async fn minimal_model_check(
    client: &Client,
    model: &ModelConfig,
    api_key: &str,
    default_headers: &crate::storage::DefaultHeadersSettings,
) -> SelfTestCheck {
    let started = Instant::now();
    let cancellation = CancellationToken::new();
    let test_id = format!("selftest-{}", uuid::Uuid::new_v4());
    let probe = async {
        let provider_type = model.provider_type();
        let kind = match provider_type {
            ProviderType::OpenAiChat => ProviderKind::OpenAiChat,
            ProviderType::OpenAiResponses => ProviderKind::OpenAiResponses,
            ProviderType::Anthropic => ProviderKind::Anthropic,
            ProviderType::Gemini => ProviderKind::Gemini,
            ProviderType::Plugin => {
                return Err(Error::Config(
                    "select a saved HTTP model for self-test".into(),
                ))
            }
        };
        let config = ProviderConfig {
            kind,
            request_url: model.request_url()?,
            api_key: api_key.to_owned(),
            custom_headers: crate::provider::effective_custom_headers_for_model(
                default_headers,
                model.custom_headers_enabled,
                &model.custom_headers,
                &test_id,
                Some(&model.model_id),
            )?,
            max_output_tokens: Some(MODEL_OUTPUT_TOKENS),
            request_timeout: MODEL_TIMEOUT,
            allowed_body_fields: None,
        };
        // Reuse the protocol adapters, with no recorder and no configured extra parameters that
        // could override the output cap, add reasoning, tools or user payloads.
        let provider: Arc<dyn Provider> = match provider_type {
            ProviderType::OpenAiChat => Arc::new(OpenAiChatProvider::new(client.clone(), config)),
            ProviderType::OpenAiResponses => {
                Arc::new(OpenAiResponsesProvider::new(client.clone(), config))
            }
            ProviderType::Anthropic => Arc::new(AnthropicProvider::new(client.clone(), config)),
            ProviderType::Gemini => Arc::new(GeminiProvider::new(client.clone(), config)),
            ProviderType::Plugin => unreachable!("HTTP model selected"),
        };
        let mut spec = ModelSpec::new(&model.model_id);
        spec.max_output_tokens = Some(MODEL_OUTPUT_TOKENS);
        let invocation = ModelInvocation {
            call_id: test_id.clone(),
            run_id: test_id.clone(),
            conversation_id: test_id,
            provider_call_index: 0,
            request: std::sync::Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: String::new(),
                    tools: Vec::new(),
                },
                spec,
                vec![ProjectedMessage {
                    message_id: "selftest".into(),
                    role: Role::User,
                    content: ProjectedContent::Parts(vec![ContentPart::Text {
                        text: "Reply OK.".into(),
                    }]),
                }],
            )),
        };
        let mut stream = provider.stream(invocation, cancellation.clone());
        let mut response_received = false;
        let mut completed = false;
        while let Some(event) = stream.next().await {
            match event? {
                ModelEvent::TextDelta(text) | ModelEvent::ThinkingDelta(text) => {
                    response_received |= !text.trim().is_empty();
                }
                ModelEvent::Done(_) => {
                    completed = true;
                    break;
                }
                _ => {}
            }
        }
        Ok::<_, Error>((completed, response_received))
    };
    let check = match tokio::time::timeout(MODEL_TIMEOUT, probe).await {
        Ok(Ok((true, true))) => {
            SelfTestCheck::new("model_call", CheckStatus::Passed, "model_call_ok")
        }
        Ok(Ok((true, false))) => {
            SelfTestCheck::new("model_call", CheckStatus::Failed, "model_call_empty")
        }
        Ok(Ok((false, _))) | Ok(Err(_)) => {
            SelfTestCheck::new("model_call", CheckStatus::Failed, "model_call_failed")
        }
        Err(_) => SelfTestCheck::new("model_call", CheckStatus::Failed, "model_call_timeout"),
    };
    cancellation.cancel();
    check.elapsed(started)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{HeaderMap, Response, StatusCode},
        routing::post,
        Router,
    };
    use hudsucker::{
        certificate_authority::RcgenAuthority, hyper::Request, rustls::crypto::aws_lc_rs,
        HttpContext, HttpHandler, Proxy, RequestOrResponse,
    };
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};

    fn model(url: String) -> ModelConfig {
        ModelConfig {
            id: "saved-model".into(),
            provider_id: "saved-provider".into(),
            sort_order: 0,
            display_name: "test".into(),
            group_name: None,
            provider_icon: String::new(),
            visible_clients: control_api::HarnessClient::all(),
            model_type: crate::model::ModelType::OpenAi,
            base_url: url,
            use_full_url: true,
            has_secret: true,
            tooltip_data: "fixture".into(),
            model_id: "fixture-model".into(),
            reasoning_effort: Some("high".into()),
            openai_endpoint: crate::model::OPENAI_CHAT_ENDPOINT.into(),
            openai_extra_params_enabled: true,
            openai_extra_params: serde_json::json!({"max_completion_tokens": 999999, "secret_payload": "do not send"}),
            custom_headers_enabled: true,
            custom_headers: serde_json::json!({"x-custom-auth": "fixture-header-secret"}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            context_window_tokens: None,
            max_completion_tokens: Some(999999),
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    async fn http_fixture(router: Router) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (format!("http://{address}"), task)
    }

    #[tokio::test]
    async fn unpaid_model_check_only_sends_head_without_credentials_or_query() {
        let posts = Arc::new(AtomicUsize::new(0));
        let observed = posts.clone();
        let router = Router::new().route(
            "/v1/chat/completions",
            post(move || {
                observed.fetch_add(1, Ordering::SeqCst);
                async { StatusCode::INTERNAL_SERVER_ERROR }
            })
            .head(|headers: HeaderMap, uri: axum::http::Uri| async move {
                assert!(headers.get("authorization").is_none());
                assert!(headers.get("x-custom-auth").is_none());
                assert!(uri.query().is_none());
                StatusCode::UNAUTHORIZED
            }),
        );
        let (base, task) = http_fixture(router).await;
        let selected = model(format!("{base}/v1/chat/completions?api_key=query-secret"));
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .build()
            .unwrap();
        let input: SelfTestInput = serde_json::from_value(serde_json::json!({
            "model_id": selected.id,
        }))
        .unwrap();
        let defaults = crate::storage::DefaultHeadersSettings::default();
        let checks = model_checks(
            &client,
            &selected,
            "fixture-api-secret",
            &defaults,
            input.paid_model_test,
        )
        .await;
        assert_eq!(checks[0].status, CheckStatus::Passed);
        assert_eq!(checks[0].http_status, Some(401));
        assert_eq!(checks[1].status, CheckStatus::Skipped);
        assert_eq!(posts.load(Ordering::SeqCst), 0);
        task.abort();
    }

    #[tokio::test]
    async fn paid_probe_reuses_adapter_with_small_cap_and_never_returns_output() {
        let router = Router::new().route("/v1/chat/completions", post(|headers: HeaderMap, Json(body): Json<serde_json::Value>| async move {
            assert_eq!(headers.get("authorization").unwrap(), "Bearer fixture-api-secret");
            assert_eq!(headers.get("x-custom-auth").unwrap(), "fixture-header-secret");
            assert_eq!(body["max_completion_tokens"], MODEL_OUTPUT_TOKENS);
            assert_eq!(body["messages"][0]["content"], "Reply OK.");
            assert!(body.get("secret_payload").is_none());
            assert!(body.get("reasoning_effort").is_none());
            assert!(body.get("tools").is_none());
            Response::builder().header("content-type", "text/event-stream").body(Body::from(
                "data: {\"choices\":[{\"delta\":{\"content\":\"private-provider-output\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
            )).unwrap()
        }));
        let (base, task) = http_fixture(router).await;
        let client = Client::builder().no_proxy().build().unwrap();
        let defaults = crate::storage::DefaultHeadersSettings::default();
        let check = minimal_model_check(
            &client,
            &model(format!("{base}/v1/chat/completions")),
            "fixture-api-secret",
            &defaults,
        )
        .await;
        assert_eq!(check.status, CheckStatus::Passed);
        assert!(!serde_json::to_string(&check)
            .unwrap()
            .contains("private-provider-output"));
        task.abort();
    }

    #[tokio::test]
    async fn paid_probe_accepts_thinking_only_response_from_reasoning_models() {
        let router = Router::new().route(
            "/v1/chat/completions",
            post(|| async {
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from(
                        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking...\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
                    ))
                    .unwrap()
            }),
        );
        let (base, task) = http_fixture(router).await;
        let client = Client::builder().no_proxy().build().unwrap();
        let defaults = crate::storage::DefaultHeadersSettings::default();
        let check = minimal_model_check(
            &client,
            &model(format!("{base}/v1/chat/completions")),
            "fixture-api-secret",
            &defaults,
        )
        .await;
        assert_eq!(check.status, CheckStatus::Passed);
        assert_eq!(check.code, "model_call_ok");
        task.abort();
    }

    #[tokio::test]
    async fn paid_probe_caps_responses_and_anthropic_requests_too() {
        let router = Router::new()
            .route("/responses", post(|Json(body): Json<serde_json::Value>| async move {
                assert_eq!(body["max_output_tokens"], MODEL_OUTPUT_TOKENS);
                assert!(body.get("reasoning").is_none());
                assert!(body.get("secret_payload").is_none());
                Response::builder().header("content-type", "text/event-stream").body(Body::from(concat!(
                    "data: {\"type\":\"response.output_text.delta\",\"delta\":\"OK\"}\n\n",
                    "data: {\"type\":\"response.completed\",\"response\":{}}\n\n"
                ))).unwrap()
            }))
            .route("/messages", post(|headers: HeaderMap, Json(body): Json<serde_json::Value>| async move {
                assert_eq!(headers.get("x-api-key").unwrap(), "fixture-api-secret");
                assert_eq!(body["max_tokens"], MODEL_OUTPUT_TOKENS);
                assert!(body.get("thinking").is_none());
                assert!(body.get("secret_payload").is_none());
                Response::builder().header("content-type", "text/event-stream").body(Body::from(concat!(
                    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"OK\"}}\n\n",
                    "data: {\"type\":\"message_stop\"}\n\n"
                ))).unwrap()
            }))
            .route("/v1beta/models/fixture-model:streamGenerateContent", post(|headers: HeaderMap, Json(body): Json<serde_json::Value>| async move {
                assert_eq!(headers.get("x-goog-api-key").unwrap(), "fixture-api-secret");
                assert_eq!(body["generationConfig"]["maxOutputTokens"], MODEL_OUTPUT_TOKENS);
                assert!(body["generationConfig"].get("thinkingConfig").is_none());
                Response::builder().header("content-type", "text/event-stream").body(Body::from(
                    "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"OK\"}]},\"finishReason\":\"STOP\"}]}\n\n"
                )).unwrap()
            }));
        let (base, task) = http_fixture(router).await;
        let client = Client::builder().no_proxy().build().unwrap();
        let defaults = crate::storage::DefaultHeadersSettings::default();
        let mut responses = model(format!("{base}/responses"));
        responses.openai_endpoint = crate::model::OPENAI_RESPONSES_ENDPOINT.into();
        assert_eq!(
            minimal_model_check(&client, &responses, "fixture-api-secret", &defaults)
                .await
                .code,
            "model_call_ok"
        );
        let mut anthropic = model(format!("{base}/messages"));
        anthropic.model_type = crate::model::ModelType::Anthropic;
        anthropic.anthropic_extra_params_enabled = true;
        anthropic.anthropic_extra_params =
            serde_json::json!({"max_tokens": 999999, "secret_payload": "do not send"});
        anthropic.anthropic_thinking_effort = Some("high".into());
        assert_eq!(
            minimal_model_check(&client, &anthropic, "fixture-api-secret", &defaults)
                .await
                .code,
            "model_call_ok"
        );
        let mut gemini = model(format!("{base}/v1beta"));
        gemini.model_type = crate::model::ModelType::Gemini;
        gemini.use_full_url = false;
        gemini.reasoning_effort = Some("high".into());
        assert_eq!(
            minimal_model_check(&client, &gemini, "fixture-api-secret", &defaults)
                .await
                .code,
            "model_call_ok"
        );
        task.abort();
    }

    #[tokio::test]
    async fn provider_error_payload_is_not_returned_in_report() {
        let router = Router::new().route(
            "/",
            post(|| async {
                (
                    StatusCode::UNAUTHORIZED,
                    "fixture-api-secret private conversation payload",
                )
            }),
        );
        let (base, task) = http_fixture(router).await;
        let client = Client::builder().no_proxy().build().unwrap();
        let defaults = crate::storage::DefaultHeadersSettings::default();
        let check = minimal_model_check(
            &client,
            &model(format!("{base}/")),
            "fixture-api-secret",
            &defaults,
        )
        .await;
        assert_eq!(check.code, "model_call_failed");
        let serialized = serde_json::to_string(&check).unwrap();
        assert!(!serialized.contains("secret"));
        assert!(!serialized.contains("conversation"));
        task.abort();
    }

    fn certificate() -> (String, Issuer<'static, KeyPair>) {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let pem = params.self_signed(&key).unwrap().pem();
        (pem, Issuer::new(params, key))
    }

    #[derive(Clone)]
    struct FixtureRelay {
        backend: SocketAddr,
    }

    impl HttpHandler for FixtureRelay {
        async fn handle_request(
            &mut self,
            _: &HttpContext,
            mut request: Request<hudsucker::Body>,
        ) -> RequestOrResponse {
            assert_eq!(request.uri().host(), Some("api2.cursor.sh"));
            if request.method() == hudsucker::hyper::Method::CONNECT {
                return request.into();
            }
            assert_eq!(request.uri().scheme_str(), Some("https"));
            let path = request.uri().path_and_query().unwrap().as_str();
            *request.uri_mut() = format!("http://{}{path}", self.backend).parse().unwrap();
            request.into()
        }
    }

    #[tokio::test]
    async fn https_probe_uses_connect_and_validates_the_local_ca() {
        let router = Router::new().route(
            "/aiserver.v1.NetworkService/IsConnected",
            post(|| async {
                Response::builder()
                    .header("content-type", "application/proto")
                    .body(Body::from(EMPTY_CONNECT_MESSAGE))
                    .unwrap()
            }),
        );
        let (backend, backend_task) = http_fixture(router).await;
        let backend = Url::parse(&backend).unwrap().socket_addrs(|| None).unwrap()[0];
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (pem, issuer) = certificate();
        let (stop, done) = oneshot::channel();
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(RcgenAuthority::new(
                issuer,
                10,
                aws_lc_rs::default_provider(),
            ))
            .with_rustls_connector(aws_lc_rs::default_provider())
            .with_http_handler(FixtureRelay { backend })
            .with_graceful_shutdown(async {
                let _ = done.await;
            })
            .build()
            .unwrap();
        let proxy_task = tokio::spawn(async move {
            proxy.start().await.unwrap();
        });

        let passed = proxy_https_check(address, pem.as_bytes()).await;
        assert_eq!(passed.code, "proxy_https_ok", "{passed:?}");
        let (untrusted_pem, _) = certificate();
        let rejected = proxy_https_check(address, untrusted_pem.as_bytes()).await;
        assert_eq!(
            rejected.status,
            CheckStatus::Failed,
            "unrelated CA must fail TLS validation"
        );
        assert_ne!(rejected.code, "proxy_https_ok");
        let _ = stop.send(());
        proxy_task.abort();
        backend_task.abort();
    }

    #[tokio::test]
    async fn tcp_checks_only_probe_loopback_and_report_closed_ports() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        assert_eq!(
            tcp_check("backend_tcp", Some(address)).await.status,
            CheckStatus::Passed
        );
        drop(listener);
        assert_eq!(
            tcp_check("proxy_tcp", Some(address)).await.code,
            "proxy_tcp_failed"
        );
        assert_eq!(
            tcp_check("backend_tcp", Some("192.0.2.1:443".parse().unwrap()))
                .await
                .code,
            "backend_not_local"
        );
        assert!(local_proxy_addr("http://192.0.2.1:8080").is_none());
        assert!(local_proxy_addr("http://user:password@127.0.0.1:8080").is_none());
        assert!(local_proxy_addr("http://127.0.0.1:8080/?secret=value").is_none());
    }
}
