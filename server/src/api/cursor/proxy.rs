//! Selects local handling or the configured official Cursor upstream.
use std::time::{Duration, Instant};

use axum::{
    body::{Body, Bytes, HttpBody},
    extract::Extension,
    http::{header, Request, Response, StatusCode},
};

use crate::{
    api::cursor::body,
    storage::{TabMode, TabSettings, PUBLIC_TAB_SERVICE_URL},
    Error, Result,
};

const CURSOR_UPSTREAM: &str = "https://api2.cursor.sh";
pub(crate) const CLIENT_HTTP_HEADER: &str = "x-crbyok-client-http";
pub(crate) fn client_http_version(version: axum::http::Version) -> Option<&'static str> {
    match version {
        axum::http::Version::HTTP_11 => Some("HTTP/1.1"),
        axum::http::Version::HTTP_2 => Some("HTTP/2"),
        _ => None,
    }
}
pub const UPSTREAM_URL_HEADER: &str = "x-server-upstream-url";
const PUBLIC_TAB_HEADER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct CursorProxy {
    clients: crate::network::NetworkClients,
    upstream: String,
}

pub struct BufferedResponse {
    pub status: axum::http::StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: Bytes,
}

impl BufferedResponse {
    pub fn into_response(self) -> Response<Body> {
        let body = self.body.clone();
        self.with_body(body)
    }

    pub fn with_body(mut self, body: Bytes) -> Response<Body> {
        self.headers.insert(
            header::CONTENT_LENGTH,
            body.len()
                .to_string()
                .parse()
                .expect("body length is always a valid header value"),
        );
        let mut response = Response::new(Body::from(body));
        *response.status_mut() = self.status;
        *response.headers_mut() = self.headers;
        response
    }
}

impl CursorProxy {
    pub fn cursor(clients: crate::network::NetworkClients) -> Self {
        Self {
            clients,
            upstream: CURSOR_UPSTREAM.into(),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test_upstream(
        clients: crate::network::NetworkClients,
        upstream: String,
    ) -> Self {
        Self {
            upstream,
            ..Self::cursor(clients)
        }
    }

    async fn client(&self) -> Result<reqwest::Client> {
        self.clients.cursor_client().await
    }
}

pub async fn forward(
    Extension(proxy): Extension<CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    forward_request(&proxy, request, None).await
}

pub(crate) async fn forward_tab(
    proxy: &CursorProxy,
    request: Request<Body>,
    settings: &TabSettings,
) -> Result<Response<Body>> {
    match settings.mode {
        TabMode::Direct => forward_request(proxy, request, None).await,
        TabMode::Custom => forward_request(proxy, request, Some(&settings.address)).await,
        TabMode::Public => forward_public_tab(proxy, request, PUBLIC_TAB_SERVICE_URL).await,
    }
}

async fn forward_public_tab(
    proxy: &CursorProxy,
    request: Request<Body>,
    service_url: &str,
) -> Result<Response<Body>> {
    let (mut parts, payload) = request.into_parts();
    let payload = body::read(payload, body::UNARY_LIMIT).await?;
    // The public relay uses its own account. Keep the user's Cursor session local.
    parts.headers.remove(header::AUTHORIZATION);
    parts.headers.remove(header::COOKIE);
    let request = Request::from_parts(parts, Body::from(payload));
    let result = tokio::time::timeout(
        PUBLIC_TAB_HEADER_TIMEOUT,
        forward_request(proxy, request, Some(service_url)),
    )
    .await
    .unwrap_or_else(|_| Err(Error::Provider("public TAB service timed out".into())));

    match &result {
        Ok(response) if !public_tab_unavailable(response.status()) => {
            proxy.clients.record_public_tab_success();
        }
        _ => proxy.clients.record_public_tab_all_failed(),
    }
    result
}

fn public_tab_unavailable(status: StatusCode) -> bool {
    status.is_server_error()
        || matches!(
            status,
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::NOT_FOUND
                | StatusCode::TOO_MANY_REQUESTS
        )
}

fn build_streaming_response(upstream: reqwest::Response) -> Response<Body> {
    let status = upstream.status();
    let mut response_headers = upstream.headers().clone();
    remove_hop_by_hop_headers(&mut response_headers);
    let mut response = Response::new(Body::from_stream(upstream.bytes_stream()));
    *response.status_mut() = status;
    *response.headers_mut() = response_headers;
    response
}

async fn forward_request(
    proxy: &CursorProxy,
    request: Request<Body>,
    service_url: Option<&str>,
) -> Result<Response<Body>> {
    let started = Instant::now();
    let (parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", |value| value.as_str())
        .to_owned();
    let url = match service_url {
        Some(service_url) => format!("{}{}", service_url.trim_end_matches('/'), path),
        None => upstream_url(&parts.headers, &proxy.upstream, &path)?,
    };

    let mut headers = parts.headers;
    headers.remove(UPSTREAM_URL_HEADER);
    headers.remove(header::HOST);
    remove_hop_by_hop_headers(&mut headers);

    // wrap_stream loses the size hint. Avoid chunked uploads through proxies
    // when the body already has a known length.
    if let Some(len) = body.size_hint().exact().filter(|&len| len > 0) {
        headers.insert(header::CONTENT_LENGTH, len.into());
    }

    let client = proxy.client().await?;
    let upstream = client
        .request(parts.method.clone(), url)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await;

    let upstream = match upstream {
        Ok(response) => response,
        Err(error) => {
            tracing::error!(
                method = %parts.method,
                path,
                elapsed_ms = started.elapsed().as_millis(),
                %error,
                "Cursor upstream request failed"
            );
            return Err(error.into());
        }
    };

    let status = upstream.status();
    let response = build_streaming_response(upstream);

    tracing::info!(
        method = %parts.method,
        path,
        %status,
        elapsed_ms = started.elapsed().as_millis(),
        "forwarded Cursor backend request"
    );
    Ok(response)
}

pub async fn forward_buffered(
    proxy: &CursorProxy,
    request: Request<Body>,
) -> Result<BufferedResponse> {
    let (parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", |value| value.as_str());
    let url = upstream_url(&parts.headers, &proxy.upstream, path)?;
    let mut headers = parts.headers;
    headers.remove(UPSTREAM_URL_HEADER);
    headers.remove(header::HOST);
    remove_hop_by_hop_headers(&mut headers);
    headers.insert(
        "connect-accept-encoding",
        axum::http::HeaderValue::from_static("identity"),
    );
    headers.insert(
        header::ACCEPT_ENCODING,
        axum::http::HeaderValue::from_static("identity"),
    );
    let body = body::read(body, body::UNARY_LIMIT).await?;
    let upstream = proxy
        .client()
        .await?
        .request(parts.method, url)
        .headers(headers)
        .body(body)
        .send()
        .await?;
    let status = upstream.status();
    let mut headers = upstream.headers().clone();
    remove_hop_by_hop_headers(&mut headers);
    let body = body::read(
        Body::from_stream(upstream.bytes_stream()),
        body::UNARY_LIMIT,
    )
    .await?;
    Ok(BufferedResponse {
        status,
        headers,
        body,
    })
}

fn upstream_url(headers: &axum::http::HeaderMap, fallback: &str, path: &str) -> Result<String> {
    let Some(value) = headers.get(UPSTREAM_URL_HEADER) else {
        return Ok(format!("{fallback}{path}"));
    };
    let value = value
        .to_str()
        .map_err(|error| crate::Error::Protocol(format!("invalid upstream URL header: {error}")))?;
    let url = reqwest::Url::parse(value)
        .map_err(|error| crate::Error::Protocol(format!("invalid upstream URL: {error}")))?;
    let host = url.host_str().unwrap_or_default();
    if url.scheme() != "https" || !crate::local_app::proxy_host_allowed(host) {
        return Err(crate::Error::Protocol(
            "upstream URL must target a Cursor HTTPS host".into(),
        ));
    }
    Ok(url.into())
}

pub(super) fn remove_hop_by_hop_headers(headers: &mut axum::http::HeaderMap) {
    let connection_headers = headers
        .get(header::CONNECTION)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for name in connection_headers {
        headers.remove(name);
    }
    for name in [
        header::CONNECTION,
        header::PROXY_AUTHENTICATE,
        header::PROXY_AUTHORIZATION,
        header::TE,
        header::TRAILER,
        header::TRANSFER_ENCODING,
        header::UPGRADE,
    ] {
        headers.remove(name);
    }
    headers.remove("keep-alive");
}

#[cfg(test)]
mod tests {
    use axum::{body::to_bytes, http::HeaderMap, routing::post, Router};

    use super::*;
    use crate::storage::Store;

    async fn mock_service(status: StatusCode) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/aiserver.v1.AiService/CppConfig",
            post(
                move |uri: axum::http::Uri, headers: HeaderMap, body: Bytes| async move {
                    let auth = headers.contains_key(header::AUTHORIZATION);
                    let cookie = headers.contains_key(header::COOKIE);
                    let body = String::from_utf8_lossy(&body);
                    (status, format!("{uri} {auth} {cookie} {body}"))
                },
            ),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}/")
    }

    fn tab_request() -> Request<Body> {
        Request::post("/aiserver.v1.AiService/CppConfig?x=1")
            .header(header::AUTHORIZATION, "Bearer test")
            .header(header::COOKIE, "test=1")
            .body(Body::from("data"))
            .unwrap()
    }

    #[tokio::test]
    async fn public_tab_preserves_path_query_and_body_without_cursor_credentials() {
        assert_eq!(PUBLIC_TAB_SERVICE_URL, "https://crbyok-tab.cznova.com/");
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let proxy = CursorProxy::cursor(crate::network::NetworkClients::new(store));
        let url = mock_service(StatusCode::OK).await;
        let response = forward_public_tab(&proxy, tab_request(), &url)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            body,
            "/aiserver.v1.AiService/CppConfig?x=1 false false data"
        );
    }

    #[tokio::test]
    async fn public_tab_outage_is_counted_once_until_recovery() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let proxy = CursorProxy::cursor(crate::network::NetworkClients::new(store));
        let down = mock_service(StatusCode::SERVICE_UNAVAILABLE).await;
        let up = mock_service(StatusCode::OK).await;
        for (url, expected) in [(&down, 1), (&down, 1), (&up, 1), (&down, 2)] {
            forward_public_tab(&proxy, tab_request(), url)
                .await
                .unwrap();
            assert_eq!(proxy.clients.public_tab_outage_count(), expected);
        }
    }

    #[tokio::test]
    async fn direct_and_custom_tab_keep_their_own_routes() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let direct = mock_service(StatusCode::OK).await;
        let custom = mock_service(StatusCode::BAD_GATEWAY).await;
        let proxy = CursorProxy::for_test_upstream(
            crate::network::NetworkClients::new(store),
            direct.trim_end_matches('/').to_owned(),
        );
        for (mode, status) in [
            (TabMode::Direct, StatusCode::OK),
            (TabMode::Custom, StatusCode::BAD_GATEWAY),
        ] {
            let settings = TabSettings {
                mode,
                address: custom.clone(),
            };
            let response = forward_tab(&proxy, tab_request(), &settings).await.unwrap();
            assert_eq!(response.status(), status);
            let body = to_bytes(response.into_body(), 1024).await.unwrap();
            assert_eq!(body, "/aiserver.v1.AiService/CppConfig?x=1 true true data");
        }
        assert_eq!(proxy.clients.public_tab_outage_count(), 0);
    }
}
