//! Exposes the local control API (v2 only).
mod about;
mod ads;
mod connectivity;
mod diagnostics;
mod magpie;
mod selftest;
mod service;
mod v2;
pub(crate) use v2::startup::Startup;

use axum::{
    body::{to_bytes, Body},
    extract::{Request as AxumRequest, State},
    http::{
        header::{self, CONTENT_TYPE, HOST},
        uri::Authority,
        HeaderMap, HeaderValue, Method, Response, StatusCode,
    },
    middleware::{self, Next},
    routing::any,
    Router,
};
use parking_lot::RwLock;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    services::ServeDir,
};
use url::{Host, Url};

pub use service::{
    CallSummary, ControlService, DiscoveredModels, ModelConnectivityResult, ModelDiscoveryInput,
    ObservabilitySettings,
};

/// Header the frontend echoes the control token in. Browsers cannot attach
/// this custom header to cross-origin requests without an approved preflight
/// for that exact origin.
const CONTROL_TOKEN_HEADER: &str = "x-byok-token";

/// How long a session token minted for one WebView stays valid.
///
/// The token exists only in that window's JavaScript memory: closing the
/// window discards it, and a reopen gets a new one from the desktop shell.
const SESSION_TOKEN_TTL: Duration = Duration::from_secs(12 * 60 * 60);

/// Authenticates control API clients. Requests may come from the control
/// origin itself, from an explicitly configured loopback development origin, or
/// from the desktop WebView that loads the packaged assets. Processes running
/// as the same OS user can also read the control token file.
#[derive(Clone)]
pub struct ControlAuth {
    token: Arc<str>,
    /// Short-lived tokens minted by the desktop shell for individual WebViews.
    /// They never touch disk.
    sessions: Arc<RwLock<HashMap<String, Instant>>>,
    address: Arc<RwLock<SocketAddr>>,
    development_origin: Option<url::Origin>,
    client_origins: Arc<Vec<&'static str>>,
}

impl ControlAuth {
    pub fn new(token: Arc<str>, address: SocketAddr) -> crate::Result<Self> {
        crate::config::validate_control_token(&token)?;
        Ok(Self {
            token,
            sessions: Arc::new(RwLock::new(HashMap::new())),
            address: Arc::new(RwLock::new(address)),
            development_origin: None,
            client_origins: Arc::new(Vec::new()),
        })
    }

    /// Mints a session token for one WebView.
    ///
    /// The desktop shell calls this in-process, hands the result to the
    /// window, and never writes it to disk. Expired sessions are pruned on
    /// every mint and every check.
    pub fn mint_session(&self) -> String {
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let now = Instant::now();
        let mut sessions = self.sessions.write();
        sessions.retain(|_, deadline| *deadline > now);
        sessions.insert(token.clone(), now + SESSION_TOKEN_TTL);
        token
    }

    fn token_matches(&self, headers: &HeaderMap) -> bool {
        let Some(provided) = single_header(headers, CONTROL_TOKEN_HEADER) else {
            return false;
        };
        if bool::from(provided.as_bytes().ct_eq(self.token.as_bytes())) {
            return true;
        }
        let now = Instant::now();
        let mut sessions = self.sessions.write();
        sessions.retain(|_, deadline| *deadline > now);
        sessions
            .keys()
            .any(|token| bool::from(provided.as_bytes().ct_eq(token.as_bytes())))
    }

    /// Accepts browser requests from the desktop WebView origins.
    ///
    /// They are matched as exact header strings rather than `url::Origin`
    /// values: `tauri://localhost` is an opaque origin to `url`, whose
    /// serialisation is `null`, and accepting `null` would admit every other
    /// opaque page such as `file://` documents and sandboxed frames.
    pub(crate) fn with_desktop_webview_origins(mut self) -> Self {
        self.client_origins = Arc::new(crate::config::DESKTOP_WEBVIEW_ORIGINS.to_vec());
        self
    }

    pub(crate) fn with_development_origin(mut self, target: &Url) -> crate::Result<Self> {
        if !matches!(target.scheme(), "http" | "https")
            || !target.username().is_empty()
            || target.password().is_some()
            || target.path() != "/"
            || target.query().is_some()
            || target.fragment().is_some()
            || !match target.host() {
                Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
                Some(Host::Ipv4(ip)) => ip.is_loopback(),
                Some(Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            }
        {
            return Err(crate::Error::Config(
                "CRBYOK_CONSOLE_PROXY must be an HTTP or HTTPS loopback origin".into(),
            ));
        }
        self.development_origin = Some(target.origin());
        Ok(self)
    }

    pub(crate) fn set_address(&self, address: SocketAddr) {
        *self.address.write() = address;
    }

    fn request_origin(&self, headers: &HeaderMap) -> Option<url::Origin> {
        let authority = single_header(headers, HOST.as_str())?
            .to_str()
            .ok()?
            .parse::<Authority>()
            .ok()?;
        let url = Url::parse(&format!("http://{authority}")).ok()?;
        let address = *self.address.read();
        if !url.username().is_empty()
            || url.password().is_some()
            || url.port_or_known_default()? != address.port()
        {
            return None;
        }
        // Literal IP hosts do not depend on DNS and cannot rebind. Wildcard
        // listeners accept literal interface IPs; named hosts stay restricted.
        let allowed = match url.host()? {
            Host::Domain(host) => {
                host.eq_ignore_ascii_case("localhost")
                    && (address.ip().is_loopback() || address.ip().is_unspecified())
            }
            Host::Ipv4(ip) => {
                address.ip().is_unspecified()
                    || address.ip() == std::net::IpAddr::V4(ip)
                    || (address.ip().is_loopback() && ip.is_loopback())
            }
            Host::Ipv6(ip) => {
                address.ip().is_unspecified()
                    || address.ip() == std::net::IpAddr::V6(ip)
                    || (address.ip().is_loopback() && ip.is_loopback())
            }
        };
        allowed.then(|| url.origin())
    }

    fn allows_origin(&self, origin: &HeaderValue, headers: &HeaderMap) -> bool {
        let Ok(value) = origin.to_str() else {
            return false;
        };
        if self.client_origins.contains(&value) {
            return true;
        }
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        let origin = url.origin();
        if value != origin.ascii_serialization() {
            return false;
        }
        self.request_origin(headers)
            .is_some_and(|expected| expected == origin)
            || self.development_origin.as_ref() == Some(&origin)
    }
}

pub(crate) fn with_control_auth(router: Router, auth: ControlAuth) -> Router {
    // Axum runs the last layer first. Reject invalid origins and preflights
    // before CORS, but let the WebView read a 401 so it can renew its session.
    router
        .layer(middleware::from_fn_with_state(
            auth.clone(),
            require_control_token,
        ))
        .layer(desktop_cors(auth.clone()))
        .layer(middleware::from_fn_with_state(
            auth,
            validate_control_request,
        ))
}

fn is_control_api(path: &str) -> bool {
    path == "/__byok-api__/api" || path.starts_with("/__byok-api__/api/")
}

async fn validate_control_request(
    State(auth): State<ControlAuth>,
    request: AxumRequest,
    next: Next,
) -> Response<Body> {
    let path = request.uri().path();
    if path != "/__byok-api__" && !path.starts_with("/__byok-api__/") {
        return next.run(request).await;
    }
    if auth.request_origin(request.headers()).is_none() {
        return unauthorized(
            path,
            StatusCode::MISDIRECTED_REQUEST,
            "unexpected Host header",
        );
    }
    if !is_control_api(path) {
        return next.run(request).await;
    }
    if request.headers().contains_key(header::ORIGIN)
        && !single_header(request.headers(), header::ORIGIN.as_str())
            .is_some_and(|origin| auth.allows_origin(origin, request.headers()))
    {
        return unauthorized(path, StatusCode::FORBIDDEN, "unexpected control API Origin");
    }
    // CORS preflights carry no application token. Validate their origin and
    // requested method/headers before the inner CorsLayer answers them.
    if request.method() == Method::OPTIONS && !valid_preflight(request.headers()) {
        return unauthorized(path, StatusCode::FORBIDDEN, "invalid control API preflight");
    }
    next.run(request).await
}

async fn require_control_token(
    State(auth): State<ControlAuth>,
    request: AxumRequest,
    next: Next,
) -> Response<Body> {
    let path = request.uri().path();
    if !is_control_api(path) {
        return next.run(request).await;
    }
    if !auth.token_matches(request.headers()) {
        return unauthorized(
            path,
            StatusCode::UNAUTHORIZED,
            "control token missing or invalid",
        );
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Rejects a request before it reaches a handler using the stable v2 error envelope.
fn unauthorized(_path: &str, status: StatusCode, message: &'static str) -> Response<Body> {
    let code = if status == StatusCode::UNAUTHORIZED {
        control_api::ControlErrorCode::Unauthorized
    } else {
        control_api::ControlErrorCode::InvalidRequest
    };
    let request_id = uuid::Uuid::new_v4().to_string();
    let envelope = control_api::ControlErrorEnvelope::new(code, message, &request_id);
    let body = serde_json::to_string(&envelope).expect("control error serializes");
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))
        .header("x-request-id", request_id)
        .body(Body::from(body))
        .expect("static control error response")
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a HeaderValue> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?;
    values.next().is_none().then_some(first)
}

fn valid_preflight(headers: &HeaderMap) -> bool {
    single_header(headers, header::ORIGIN.as_str()).is_some()
        && single_header(headers, header::ACCESS_CONTROL_REQUEST_METHOD.as_str())
            .and_then(|value| value.to_str().ok())
            .is_some_and(|method| matches!(method, "GET" | "HEAD" | "POST" | "PUT" | "DELETE"))
        && (!headers.contains_key(header::ACCESS_CONTROL_REQUEST_HEADERS)
            || single_header(headers, header::ACCESS_CONTROL_REQUEST_HEADERS.as_str())
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| {
                    value.split(',').all(|name| {
                        matches!(
                            name.trim().to_ascii_lowercase().as_str(),
                            "accept"
                                | "cache-control"
                                | "content-type"
                                | "accept-language"
                                | "disable-ad-ids"
                                | control_api::IF_MATCH_HEADER
                                | "x-request-id"
                                | CONTROL_TOKEN_HEADER
                        )
                    })
                }))
}

pub fn web_router(
    service: ControlService,
    assets: impl AsRef<std::path::Path>,
    auth: ControlAuth,
) -> Router {
    with_control_auth(
        Router::new().nest_service(
            "/__byok-api__",
            ServeDir::new(assets).append_index_html_on_directories(true),
        ),
        auth.clone(),
    )
    .merge(api_router(service, auth))
}

pub fn proxy_web_router(service: ControlService, target: Url, auth: ControlAuth) -> Router {
    with_control_auth(frontend_proxy_router(target), auth.clone()).merge(api_router(service, auth))
}

fn frontend_proxy_router(target: Url) -> Router {
    let state = FrontendProxy {
        client: reqwest::Client::new(),
        target: target.as_str().trim_end_matches('/').to_string(),
    };
    Router::new()
        .route("/__byok-api__/", any(proxy_frontend))
        .route("/__byok-api__/{*path}", any(proxy_frontend))
        .with_state(state)
}

#[derive(Clone)]
struct FrontendProxy {
    client: reqwest::Client,
    target: String,
}

async fn proxy_frontend(
    State(proxy): State<FrontendProxy>,
    request: AxumRequest,
) -> Response<Body> {
    let (parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or("/__byok-api__/");
    let mut upstream = proxy
        .client
        .request(parts.method, format!("{}{path}", proxy.target));
    for (name, value) in &parts.headers {
        if name != header::HOST && name != header::CONNECTION && name != CONTROL_TOKEN_HEADER {
            upstream = upstream.header(name, value);
        }
    }
    let body = match to_bytes(body, 64 * 1024 * 1024).await {
        Ok(body) => body,
        Err(error) => return proxy_error(error),
    };
    let upstream = match upstream.body(body).send().await {
        Ok(response) => response,
        Err(error) => return proxy_error(error),
    };
    let status = upstream.status();
    let headers = upstream.headers().clone();
    let body = match upstream.bytes().await {
        Ok(body) => body,
        Err(error) => return proxy_error(error),
    };
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    for (name, value) in &headers {
        if name != header::CONNECTION
            && name != header::TRANSFER_ENCODING
            && name != header::CONTENT_LENGTH
        {
            response.headers_mut().insert(name, value.clone());
        }
    }
    response
}

fn proxy_error(error: impl std::fmt::Display) -> Response<Body> {
    tracing::warn!(%error, "frontend development proxy failed");
    Response::builder()
        .status(StatusCode::BAD_GATEWAY)
        .body(Body::from("frontend development server is unavailable"))
        .expect("static proxy error response")
}

pub fn api_router(service: ControlService, auth: ControlAuth) -> Router {
    let router = Router::new()
        .nest(
            control_api::CONTROL_API_V2_PREFIX,
            v2::router(service.startup.clone()),
        )
        .with_state(service);
    with_control_auth(router, auth)
}

fn desktop_cors(auth: ControlAuth) -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(move |origin, request| {
            auth.allows_origin(origin, &request.headers)
        }))
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::POST,
            Method::PUT,
            Method::DELETE,
        ])
        .allow_headers([
            CONTENT_TYPE,
            header::ACCEPT,
            header::ACCEPT_LANGUAGE,
            header::CACHE_CONTROL,
            header::HeaderName::from_static("disable-ad-ids"),
            header::HeaderName::from_static(CONTROL_TOKEN_HEADER),
            header::HeaderName::from_static(control_api::IF_MATCH_HEADER),
        ])
        .expose_headers([
            header::HeaderName::from_static(control_api::ETAG_HEADER),
            header::HeaderName::from_static("x-request-id"),
        ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use tower::ServiceExt;

    const TOKEN: &str = "e7f0b46b2f1c4a9e8d3a55c6b7f81023";
    const PROBE: &str = "/__byok-api__/api/probe";

    fn auth() -> ControlAuth {
        ControlAuth::new(Arc::from(TOKEN), "127.0.0.1:8080".parse().unwrap()).unwrap()
    }

    fn guarded(auth: ControlAuth) -> Router {
        with_control_auth(Router::new().route(PROBE, get(|| async { "ok" })), auth)
    }

    async fn send(
        router: Router,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
    ) -> Response<Body> {
        let mut request = AxumRequest::builder().method(method).uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        router
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    async fn probe(headers: &[(&str, &str)]) -> StatusCode {
        send(guarded(auth()), Method::GET, PROBE, headers)
            .await
            .status()
    }

    #[tokio::test]
    async fn minted_webview_sessions_authenticate_until_they_are_not_offered() {
        let auth = auth();
        let router = guarded(auth.clone());
        let minted = auth.mint_session();
        assert_ne!(minted, auth.mint_session());
        assert_eq!(
            send(
                router.clone(),
                Method::GET,
                PROBE,
                &[("host", "127.0.0.1:8080"), (CONTROL_TOKEN_HEADER, &minted)]
            )
            .await
            .status(),
            StatusCode::OK
        );
        assert_eq!(
            send(
                router,
                Method::GET,
                PROBE,
                &[("host", "127.0.0.1:8080"), (CONTROL_TOKEN_HEADER, "wrong")]
            )
            .await
            .status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn desktop_can_read_expired_session_response_and_retry_with_fresh_token() {
        async fn request(router: &Router, origin: &str, token: &str) -> Response<Body> {
            send(
                router.clone(),
                Method::GET,
                PROBE,
                &[
                    ("host", "127.0.0.1:8080"),
                    ("origin", origin),
                    (CONTROL_TOKEN_HEADER, token),
                ],
            )
            .await
        }

        let auth = auth().with_desktop_webview_origins();
        let router = guarded(auth.clone());
        for origin in crate::config::DESKTOP_WEBVIEW_ORIGINS {
            let token = auth.mint_session();
            assert_eq!(
                request(&router, origin, &token).await.status(),
                StatusCode::OK
            );

            auth.sessions.write().insert(token.clone(), Instant::now());
            let expired = request(&router, origin, &token).await;
            assert_eq!(expired.status(), StatusCode::UNAUTHORIZED);
            assert_eq!(
                expired.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN),
                Some(&HeaderValue::from_static(origin))
            );
            assert_eq!(expired.headers()[header::CACHE_CONTROL], "no-store");

            let renewed = auth.mint_session();
            assert_eq!(
                request(&router, origin, &renewed).await.status(),
                StatusCode::OK
            );
            assert_eq!(
                request(&router, origin, &token).await.status(),
                StatusCode::UNAUTHORIZED
            );
        }

        let denied = request(&router, "https://untrusted.example", "expired").await;
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        assert!(!denied
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    }

    #[tokio::test]
    async fn requires_exactly_one_valid_token() {
        for token in [
            None,
            Some("wrong"),
            Some(""),
            Some("short"),
            Some("e7f0b46b2f1c4a9e8d3a55c6b7f81024"),
        ] {
            let mut headers = vec![("host", "127.0.0.1:8080")];
            if let Some(token) = token {
                headers.push((CONTROL_TOKEN_HEADER, token));
            }
            assert_eq!(probe(&headers).await, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(
            probe(&[("host", "localhost:8080"), (CONTROL_TOKEN_HEADER, TOKEN)]).await,
            StatusCode::OK
        );
        assert_eq!(
            probe(&[
                ("host", "127.0.0.1:8080"),
                (CONTROL_TOKEN_HEADER, TOKEN),
                (CONTROL_TOKEN_HEADER, TOKEN)
            ])
            .await,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn rejects_rebinding_missing_duplicate_and_wrong_port_hosts() {
        for host in [
            "attacker.example:8080",
            "127.0.0.1:8081",
            "192.168.1.20:8080",
            "127.0.0.1:8080@attacker.example:8080",
        ] {
            assert_eq!(
                probe(&[("host", host), (CONTROL_TOKEN_HEADER, TOKEN)]).await,
                StatusCode::MISDIRECTED_REQUEST,
                "{host}"
            );
        }
        assert_eq!(
            probe(&[(CONTROL_TOKEN_HEADER, TOKEN)]).await,
            StatusCode::MISDIRECTED_REQUEST
        );
        assert_eq!(
            probe(&[
                ("host", "127.0.0.1:8080"),
                ("host", "localhost:8080"),
                (CONTROL_TOKEN_HEADER, TOKEN)
            ])
            .await,
            StatusCode::MISDIRECTED_REQUEST
        );
    }

    #[tokio::test]
    async fn accepts_desktop_webview_origins_only_when_enabled() {
        let webview = auth().with_desktop_webview_origins();
        let router = guarded(webview);
        for origin in crate::config::DESKTOP_WEBVIEW_ORIGINS {
            let response = send(
                router.clone(),
                Method::GET,
                PROBE,
                &[
                    ("host", "127.0.0.1:8080"),
                    ("origin", origin),
                    (CONTROL_TOKEN_HEADER, TOKEN),
                ],
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK, "{origin}");
            assert_eq!(
                response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
                origin
            );
            // The origin is a second layer, never a replacement for the token.
            assert_eq!(
                send(
                    router.clone(),
                    Method::GET,
                    PROBE,
                    &[("host", "127.0.0.1:8080"), ("origin", origin)]
                )
                .await
                .status(),
                StatusCode::UNAUTHORIZED,
                "{origin}"
            );
        }

        // A page that is not the desktop WebView still cannot read the API.
        for origin in [
            "null",
            "tauri://evil",
            "https://tauri.localhost.evil.example",
            "file://localhost",
        ] {
            assert_eq!(
                send(
                    router.clone(),
                    Method::GET,
                    PROBE,
                    &[
                        ("host", "127.0.0.1:8080"),
                        ("origin", origin),
                        (CONTROL_TOKEN_HEADER, TOKEN),
                    ],
                )
                .await
                .status(),
                StatusCode::FORBIDDEN,
                "{origin}"
            );
        }

        // Without the flag the same origin is refused, so only the desktop
        // shell widens the allowlist.
        assert_eq!(
            probe(&[
                ("host", "127.0.0.1:8080"),
                ("origin", crate::config::DESKTOP_WEBVIEW_ORIGINS[0]),
                (CONTROL_TOKEN_HEADER, TOKEN),
            ])
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn desktop_webview_origin_can_preflight_the_token_header() {
        let webview = auth().with_desktop_webview_origins();
        let origin = crate::config::DESKTOP_WEBVIEW_ORIGINS[0];
        let response = send(
            guarded(webview),
            Method::OPTIONS,
            PROBE,
            &[
                ("host", "127.0.0.1:8080"),
                ("origin", origin),
                ("access-control-request-method", "PUT"),
                (
                    "access-control-request-headers",
                    "content-type,x-byok-token",
                ),
            ],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            origin
        );
    }

    #[tokio::test]
    async fn rejects_other_browser_origins_even_with_the_token() {
        for origin in [
            "http://attacker.example",
            "http://127.0.0.1:1420",
            "http://localhost:8080",
            "https://127.0.0.1:8080",
            "http://192.168.1.20:5173",
            "tauri://localhost",
            "null",
            "http://127.0.0.1:8080/",
        ] {
            assert_eq!(
                probe(&[
                    ("host", "127.0.0.1:8080"),
                    ("origin", origin),
                    (CONTROL_TOKEN_HEADER, TOKEN)
                ])
                .await,
                StatusCode::FORBIDDEN,
                "{origin}"
            );
        }
        assert_eq!(
            probe(&[
                ("host", "127.0.0.1:8080"),
                ("origin", "http://127.0.0.1:8080"),
                (CONTROL_TOKEN_HEADER, TOKEN)
            ])
            .await,
            StatusCode::OK
        );
        assert_eq!(
            probe(&[
                ("host", "127.0.0.1:8080"),
                ("origin", "http://127.0.0.1:8080"),
                ("origin", "http://attacker.example"),
                (CONTROL_TOKEN_HEADER, TOKEN)
            ])
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn configured_development_origin_gets_preflight_but_still_requires_token() {
        let auth = auth()
            .with_development_origin(&"http://127.0.0.1:1420".parse().unwrap())
            .unwrap();
        let router = guarded(auth);
        let response = send(
            router.clone(),
            Method::OPTIONS,
            PROBE,
            &[
                ("host", "127.0.0.1:8080"),
                ("origin", "http://127.0.0.1:1420"),
                ("access-control-request-method", "PUT"),
                (
                    "access-control-request-headers",
                    "content-type,x-byok-token",
                ),
            ],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "http://127.0.0.1:1420"
        );
        assert!(!response.headers().contains_key(CONTROL_TOKEN_HEADER));
        assert!(to_bytes(response.into_body(), 1024)
            .await
            .unwrap()
            .is_empty());
        let headers = [
            ("host", "127.0.0.1:8080"),
            ("origin", "http://127.0.0.1:1420"),
        ];
        assert_eq!(
            send(router.clone(), Method::GET, PROBE, &headers)
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let response = send(
            router.clone(),
            Method::GET,
            PROBE,
            &[
                ("host", "127.0.0.1:8080"),
                ("origin", "http://127.0.0.1:1420"),
                (CONTROL_TOKEN_HEADER, TOKEN),
            ],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "http://127.0.0.1:1420"
        );
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            send(
                router,
                Method::GET,
                PROBE,
                &[
                    ("host", "127.0.0.1:8080"),
                    ("origin", "http://127.0.0.1:1421"),
                    (CONTROL_TOKEN_HEADER, TOKEN),
                ]
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn rejects_invalid_preflights_without_disclosing_the_token() {
        for (origin, method, headers) in [
            ("http://attacker.example", "GET", "x-byok-token"),
            ("http://127.0.0.1:8080", "PATCH", "x-byok-token"),
            ("http://127.0.0.1:8080", "POST", "authorization"),
        ] {
            let response = send(
                guarded(auth()),
                Method::OPTIONS,
                PROBE,
                &[
                    ("host", "127.0.0.1:8080"),
                    ("origin", origin),
                    ("access-control-request-method", method),
                    ("access-control-request-headers", headers),
                ],
            )
            .await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            assert!(!String::from_utf8_lossy(&body).contains(TOKEN));
        }
        assert_eq!(
            send(
                guarded(auth()),
                Method::OPTIONS,
                PROBE,
                &[("host", "127.0.0.1:8080")]
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn public_html_contains_no_token_and_is_host_guarded() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("index.html"),
            include_str!("../../../apps/desktop/index.html"),
        )
        .unwrap();
        let router = with_control_auth(
            Router::new().nest_service(
                "/__byok-api__",
                ServeDir::new(directory.path()).append_index_html_on_directories(true),
            ),
            auth(),
        );
        let response = send(
            router.clone(),
            Method::GET,
            "/__byok-api__/",
            &[("host", "127.0.0.1:8080")],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let html = String::from_utf8(
            to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("<html"));
        for secret_marker in [
            TOKEN,
            "byok-control-token",
            "__CONTROL_TOKEN__",
            "__BYOK_CONTROL_TOKEN__",
        ] {
            assert!(!html.contains(secret_marker), "{secret_marker}");
        }
        assert_eq!(
            send(
                router,
                Method::GET,
                "/__byok-api__/",
                &[("host", "attacker.example:8080")]
            )
            .await
            .status(),
            StatusCode::MISDIRECTED_REQUEST
        );
    }

    #[tokio::test]
    async fn accepts_explicit_nonloopback_and_wildcard_listener_ips() {
        for (bind, host) in [
            ("192.168.1.20:8080", "192.168.1.20:8080"),
            ("0.0.0.0:8080", "10.0.0.5:8080"),
            ("[::]:8080", "[2001:db8::1]:8080"),
        ] {
            let router =
                guarded(ControlAuth::new(Arc::from(TOKEN), bind.parse().unwrap()).unwrap());
            assert_eq!(
                send(
                    router.clone(),
                    Method::GET,
                    PROBE,
                    &[("host", host), (CONTROL_TOKEN_HEADER, TOKEN)]
                )
                .await
                .status(),
                StatusCode::OK
            );
            assert_eq!(
                send(
                    router,
                    Method::GET,
                    PROBE,
                    &[
                        ("host", "attacker.example:8080"),
                        (CONTROL_TOKEN_HEADER, TOKEN)
                    ]
                )
                .await
                .status(),
                StatusCode::MISDIRECTED_REQUEST
            );
        }
    }

    #[tokio::test]
    async fn bound_address_updates_all_auth_clones() {
        let auth = ControlAuth::new(Arc::from(TOKEN), "127.0.0.1:0".parse().unwrap()).unwrap();
        let router = guarded(auth.clone());
        auth.set_address("127.0.0.1:8080".parse().unwrap());
        assert_eq!(
            send(
                router,
                Method::GET,
                PROBE,
                &[("host", "127.0.0.1:8080"), (CONTROL_TOKEN_HEADER, TOKEN)]
            )
            .await
            .status(),
            StatusCode::OK
        );
    }

    #[test]
    fn refuses_nonloopback_development_proxies_and_empty_tokens() {
        assert!(ControlAuth::new(Arc::from(""), "127.0.0.1:8080".parse().unwrap()).is_err());
        for target in [
            "http://192.168.1.20:1420",
            "https://attacker.example",
            "http://localhost:1420/subpath",
        ] {
            assert!(auth()
                .with_development_origin(&target.parse().unwrap())
                .is_err());
        }
    }
}
