//! Configures the local application proxy.
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use hudsucker::{
    certificate_authority::RcgenAuthority,
    hyper::{Request, Uri},
    rustls::crypto::aws_lc_rs,
    Body, HttpContext, HttpHandler, Proxy, RequestOrResponse,
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};

use parking_lot::RwLock;

use crate::{
    api::cursor::proxy::{client_http_version, CLIENT_HTTP_HEADER, UPSTREAM_URL_HEADER},
    cursor::protocol::routes::should_route_locally,
    storage::TabMode,
    Error, Result,
};

use super::ca::LoadedCa;

use crate::api::cursor::run::AgentRun;

pub struct ProxyRuntime {
    runs: Option<crate::tasks::TaskGroup>,
    url: Option<String>,
    port: Option<u16>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
    /// Mirrors the life of the proxy task. The integration actor publishes this
    /// flag, so status reads never need to lock the actor while an enable or
    /// disable is in flight.
    alive: Arc<AtomicBool>,
}

impl Default for ProxyRuntime {
    fn default() -> Self {
        Self {
            runs: None,
            url: None,
            port: None,
            stop: None,
            task: None,
            alive: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl ProxyRuntime {
    pub fn running(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
    pub fn url(&self) -> Option<String> {
        self.running().then(|| self.url.clone()).flatten()
    }
    pub fn port(&self) -> Option<u16> {
        if self.running() {
            self.port
        } else {
            None
        }
    }
    pub fn alive_flag(&self) -> Arc<AtomicBool> {
        self.alive.clone()
    }

    pub async fn start(
        &mut self,
        backend: SocketAddr,
        ca: LoadedCa,
        requested_port: u16,
        tab_mode: Arc<RwLock<TabMode>>,
        remote_enabled: Arc<AtomicBool>,
        registry: crate::cursor::TransportRegistry,
    ) -> Result<(String, u16)> {
        if let Some(url) = self.url() {
            return Ok((url, self.port.unwrap_or_default()));
        }
        let listener = bind_proxy_listener(requested_port).await?;
        let address = listener.local_addr()?;
        let (stop, done) = oneshot::channel();
        let authority = RcgenAuthority::new(ca.issuer, 1_000, aws_lc_rs::default_provider());
        registry.reset_agent_http();
        if tokio::task::spawn_blocking(super::compatibility::installed_needs_http1)
            .await
            .unwrap_or(false)
        {
            registry.request_http1("legacy_client");
        }
        let runs = crate::tasks::TaskGroup::new("cursor.http2");
        let proxy = Proxy::builder()
            .with_listener(listener)
            .with_ca(authority)
            .with_rustls_connector(aws_lc_rs::default_provider())
            .with_http_handler(CursorRelay {
                run: AgentRun::new(registry, runs.clone()),
                backend,
                tab_mode,
                remote_enabled,
            })
            .with_graceful_shutdown(async move {
                let _ = done.await;
            })
            .build()
            .map_err(|error| Error::Store(format!("build Cursor proxy: {error}")))?;
        self.runs = Some(runs);
        self.stop = Some(stop);
        self.url = Some(format!("http://{address}"));
        self.port = Some(address.port());
        self.alive.store(true, Ordering::Release);
        let alive = self.alive.clone();
        self.task = Some(tokio::spawn(async move {
            if let Err(error) = proxy.start().await {
                tracing::error!(%error, "Cursor proxy stopped unexpectedly");
            }
            alive.store(false, Ordering::Release);
        }));
        Ok((self.url.clone().unwrap(), address.port()))
    }

    pub async fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(runs) = self.runs.take() {
            runs.shutdown(std::time::Duration::from_secs(2)).await;
        }
        if let Some(mut task) = self.task.take() {
            if tokio::time::timeout(std::time::Duration::from_secs(3), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
        self.alive.store(false, Ordering::Release);
        self.url = None;
        self.port = None;
    }
}

async fn bind_proxy_listener(requested_port: u16) -> Result<TcpListener> {
    let requested = SocketAddr::from(([127, 0, 0, 1], requested_port));
    match TcpListener::bind(requested).await {
        Ok(listener) => Ok(listener),
        Err(error) if requested_port != 0 => {
            tracing::warn!(%requested, %error, "configured proxy port unavailable; selecting a random port");
            Ok(TcpListener::bind("127.0.0.1:0").await?)
        }
        Err(error) => Err(error.into()),
    }
}

#[derive(Clone)]
struct CursorRelay {
    run: AgentRun,
    backend: SocketAddr,
    tab_mode: Arc<RwLock<TabMode>>,
    remote_enabled: Arc<AtomicBool>,
}

impl HttpHandler for CursorRelay {
    async fn handle_request(
        &mut self,
        _ctx: &HttpContext,
        mut request: Request<Body>,
    ) -> RequestOrResponse {
        let original = request.uri().clone();
        let route_tab_locally = *self.tab_mode.read() != TabMode::Direct;
        let route_remote_locally = self.remote_enabled.load(Ordering::Acquire);
        let locally_routed = should_route_locally(
            request.method(),
            original.path(),
            route_tab_locally,
            route_remote_locally,
        );
        let cursor_host = is_cursor_host(original.host().unwrap_or_default());
        if cursor_host
            && (locally_routed || inference_rpc(original.path()).is_some())
            && super::needs_http1(
                request
                    .headers()
                    .get("x-cursor-client-version")
                    .and_then(|v| v.to_str().ok()),
            )
        {
            self.run.request_http1("legacy_client");
        }
        if cursor_host
            && original.scheme_str() == Some("https")
            && original.port_u16().is_none_or(|p| p == 443)
            && original
                .authority()
                .is_some_and(|a| !a.as_str().contains('@'))
            && request.method() == hudsucker::hyper::Method::POST
            && original.path() == crate::cursor::protocol::routes::RUN.path
            && request.version() == hudsucker::hyper::Version::HTTP_2
        {
            return RequestOrResponse::Response(self.run.handle(request).await);
        }
        if cursor_host {
            if let Some(rpc) = inference_rpc(original.path()) {
                let http = match request.version() {
                    hudsucker::hyper::Version::HTTP_10 => "1.0",
                    hudsucker::hyper::Version::HTTP_11 => "1.1",
                    hudsucker::hyper::Version::HTTP_2 => "2",
                    _ => "other",
                };
                if matches!(rpc, "RunInference" | "RunInferenceSSE" | "RunInferencePoll") {
                    self.run.request_http1("local_loop");
                }
                if locally_routed && matches!(rpc, "RunSSE" | "RunPoll" | "BidiAppend") {
                    request.headers_mut().remove(CLIENT_HTTP_HEADER);
                    if let Some(version) = client_http_version(request.version()) {
                        self.run.observe_http(version);
                        if rpc == "BidiAppend" {
                            request.headers_mut().insert(
                                CLIENT_HTTP_HEADER,
                                hudsucker::hyper::header::HeaderValue::from_static(version),
                            );
                        }
                    }
                }
                let dispatch = if locally_routed {
                    "local"
                } else {
                    "passthrough"
                };
                self.run.observe_proxy(None, rpc, http, dispatch);
                tracing::info!(%rpc, %http, %dispatch, "Cursor inference proxy");
            }
        }
        if cursor_host && locally_routed {
            if let Ok(value) = original.to_string().parse() {
                request.headers_mut().insert(UPSTREAM_URL_HEADER, value);
            }
            let path = original
                .path_and_query()
                .map(|value| value.as_str())
                .unwrap_or("/");
            if let Ok(uri) = format!("http://{}{}", self.backend, path).parse::<Uri>() {
                *request.uri_mut() = uri;
            }
        }
        request.into()
    }

    async fn should_intercept_connect(
        &mut self,
        _ctx: &HttpContext,
        request: &Request<Body>,
    ) -> bool {
        request
            .uri()
            .authority()
            .is_some_and(|authority| is_cursor_host(authority.host()))
    }

    async fn should_intercept_tls(
        &mut self,
        _ctx: &HttpContext,
        hello: hudsucker::rustls::server::ClientHello<'_>,
    ) -> bool {
        hello.server_name().is_some_and(is_cursor_host)
    }
}

pub fn is_cursor_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    matches!(host.as_str(), "api2.cursor.sh" | "api3.cursor.sh") || host.ends_with(".cursor.sh")
}

fn inference_rpc(path: &str) -> Option<&'static str> {
    use crate::cursor::protocol::routes;
    match path {
        p if p == routes::BIDI_APPEND.path => Some("BidiAppend"),
        p if p == routes::RUN_SSE.path => Some("RunSSE"),
        p if p == crate::cursor::protocol::routes::RUN.path => Some("Run"),
        p if p == routes::RUN_POLL.path => Some("RunPoll"),
        "/aiserver.v1.InferenceService/RunInference" => Some("RunInference"),
        "/aiserver.v1.InferenceService/RunInferenceSSE" => Some("RunInferenceSSE"),
        "/aiserver.v1.InferenceService/RunInferencePoll" => Some("RunInferencePoll"),
        p if p.starts_with("/agent.v1.AgentService/Run") => Some("other"),
        _ => None,
    }
}

#[test]
fn inference_observation_does_not_change_routes() {
    for rpc in ["RunInference", "RunInferenceSSE", "RunInferencePoll"] {
        let path = format!("/aiserver.v1.InferenceService/{rpc}");
        assert_eq!(inference_rpc(&path), Some(rpc));
        assert!(!should_route_locally(
            &axum::http::Method::POST,
            &path,
            false,
            false
        ));
    }
    for rpc in ["Run", "RunPoll", "RunSSE"] {
        let path = format!("/agent.v1.AgentService/{rpc}");
        assert_eq!(inference_rpc(&path), Some(rpc));
        assert_eq!(
            should_route_locally(&axum::http::Method::POST, &path, false, false),
            matches!(rpc, "RunSSE" | "RunPoll")
        );
    }
    assert_eq!(
        inference_rpc("/aiserver.v1.NetworkService/IsConnected"),
        None
    );
    assert_eq!(
        inference_rpc("/agent.v1.AgentService/RunPrivate"),
        Some("other")
    );
}
