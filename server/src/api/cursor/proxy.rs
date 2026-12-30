//! Selects local handling or the configured official Cursor upstream.
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::Extension,
    http::{header, Request, Response, StatusCode},
};

use crate::{api::cursor::body, Error, Result};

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
const TAB_FAILOVER_HEADER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct CursorProxy {
    clients: crate::network::NetworkClients,
    upstream: String,
    preferred_tab_index: Arc<AtomicUsize>,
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
            preferred_tab_index: Arc::new(AtomicUsize::new(0)),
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

pub(crate) async fn forward_to_services(
    proxy: &CursorProxy,
    request: Request<Body>,
    service_urls: &[&str],
) -> Result<Response<Body>> {
    match service_urls {
        [] => forward_request(proxy, request, None).await,
        [single] => forward_request(proxy, request, Some(single)).await,
        multiple => forward_request_with_failover(proxy, request, multiple).await,
    }
}

fn should_failover_tab_status(status: StatusCode) -> bool {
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

async fn forward_request_with_failover(
    proxy: &CursorProxy,
    request: Request<Body>,
    service_urls: &[&str],
) -> Result<Response<Body>> {
    let started = Instant::now();
    let (parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", |value| value.as_str())
        .to_owned();
    let body_bytes = body::read(body, body::UNARY_LIMIT).await?;

    let mut headers = parts.headers;
    headers.remove(UPSTREAM_URL_HEADER);
    headers.remove(header::HOST);
    remove_hop_by_hop_headers(&mut headers);

    let client = proxy.client().await?;
    let start_index = proxy.preferred_tab_index.load(Ordering::Relaxed) % service_urls.len();
    let mut last_error: Option<Error> = None;
    let mut last_response: Option<(usize, reqwest::Response)> = None;

    for offset in 0..service_urls.len() {
        let index = (start_index + offset) % service_urls.len();
        let service_url = service_urls[index];
        let is_last = offset + 1 == service_urls.len();
        let url = format!("{}{}", service_url.trim_end_matches('/'), path);
        let send_future = client
            .request(parts.method.clone(), url)
            .headers(headers.clone())
            .body(body_bytes.clone())
            .send();

        let attempt = tokio::time::timeout(TAB_FAILOVER_HEADER_TIMEOUT, send_future).await;

        match attempt {
            Ok(Ok(upstream)) => {
                let status = upstream.status();
                if should_failover_tab_status(status) && !is_last {
                    tracing::warn!(
                        method = %parts.method,
                        path,
                        service_url,
                        %status,
                        "public TAB service returned failover status, trying next endpoint"
                    );
                    last_response = Some((index, upstream));
                    continue;
                }
                if !should_failover_tab_status(status) {
                    proxy.preferred_tab_index.store(index, Ordering::Relaxed);
                    proxy.clients.record_public_tab_success();
                } else {
                    proxy.clients.record_public_tab_all_failed();
                }
                tracing::info!(
                    method = %parts.method,
                    path,
                    service_url,
                    %status,
                    elapsed_ms = started.elapsed().as_millis(),
                    "forwarded public TAB request"
                );
                return Ok(build_streaming_response(upstream));
            }
            Ok(Err(error)) => {
                tracing::warn!(
                    method = %parts.method,
                    path,
                    service_url,
                    %error,
                    "public TAB service request failed, trying next endpoint"
                );
                last_error = Some(error.into());
            }
            Err(_) => {
                tracing::warn!(
                    method = %parts.method,
                    path,
                    service_url,
                    timeout_ms = TAB_FAILOVER_HEADER_TIMEOUT.as_millis(),
                    "public TAB service timed out waiting for headers, trying next endpoint"
                );
                last_error = Some(Error::Provider(format!(
                    "public TAB service {service_url} timed out"
                )));
            }
        }
    }

    proxy.clients.record_public_tab_all_failed();
    if let Some((_, upstream)) = last_response {
        return Ok(build_streaming_response(upstream));
    }
    Err(last_error.unwrap_or_else(|| Error::Provider("all public TAB services failed".into())))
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
    use std::sync::atomic::AtomicUsize;

    use axum::{body::to_bytes, routing::post, Router};

    use super::*;
    use crate::storage::{Store, TabMode, TabSettings, PUBLIC_TAB_SERVICE_URLS};

    async fn spawn_mock_server(
        status: StatusCode,
        label: &'static str,
        hits: Arc<AtomicUsize>,
    ) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/aiserver.v1.AiService/CppConfig",
            post(move |body: Bytes| {
                let hits = Arc::clone(&hits);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    let text = format!("{label}:{}", String::from_utf8_lossy(&body));
                    (status, text)
                }
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    #[test]
    fn public_tab_mode_lists_all_three_builtin_endpoints() {
        let settings = TabSettings {
            mode: TabMode::Public,
            address: String::new(),
        };
        let urls = settings.service_urls();
        assert_eq!(urls.as_slice(), PUBLIC_TAB_SERVICE_URLS.as_slice());
        assert_eq!(urls.len(), 3);
        assert!(urls.contains(&"https://tab.caped-bulky-8o.workers.dev"));
        assert!(urls.contains(&"https://tab.1i.ccwu.cc"));
        assert!(urls.contains(&"https://cr-tab.cznova.com"));
    }

    #[tokio::test]
    async fn failover_skips_unreachable_and_error_endpoints_and_sticks_to_healthy_one() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let proxy = CursorProxy::cursor(crate::network::NetworkClients::new(store));

        // Bind then drop to guarantee an immediately refused local port.
        let closed_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_url = format!("http://{}", closed_listener.local_addr().unwrap());
        drop(closed_listener);

        let failed_hits = Arc::new(AtomicUsize::new(0));
        let failed_url =
            spawn_mock_server(StatusCode::BAD_GATEWAY, "broken", Arc::clone(&failed_hits)).await;

        let healthy_hits = Arc::new(AtomicUsize::new(0));
        let healthy_url =
            spawn_mock_server(StatusCode::OK, "healthy", Arc::clone(&healthy_hits)).await;

        let urls = [
            closed_url.as_str(),
            failed_url.as_str(),
            healthy_url.as_str(),
        ];

        // First request fails over from closed_url -> failed_url (502) -> healthy_url (200).
        let req1 = Request::builder()
            .method("POST")
            .uri("/aiserver.v1.AiService/CppConfig")
            .body(Body::from("payload-1"))
            .unwrap();
        let resp1 = forward_to_services(&proxy, req1, &urls).await.unwrap();
        assert_eq!(resp1.status(), StatusCode::OK);
        let body1 = to_bytes(resp1.into_body(), 1024).await.unwrap();
        assert_eq!(body1, "healthy:payload-1");
        assert_eq!(failed_hits.load(Ordering::SeqCst), 1);
        assert_eq!(healthy_hits.load(Ordering::SeqCst), 1);

        // Second request sticks to healthy_url directly without retrying broken endpoints.
        let req2 = Request::builder()
            .method("POST")
            .uri("/aiserver.v1.AiService/CppConfig")
            .body(Body::from("payload-2"))
            .unwrap();
        let resp2 = forward_to_services(&proxy, req2, &urls).await.unwrap();
        assert_eq!(resp2.status(), StatusCode::OK);
        let body2 = to_bytes(resp2.into_body(), 1024).await.unwrap();
        assert_eq!(body2, "healthy:payload-2");
        assert_eq!(failed_hits.load(Ordering::SeqCst), 1);
        assert_eq!(healthy_hits.load(Ordering::SeqCst), 2);
        assert_eq!(proxy.clients.public_tab_outage_count(), 0);
    }

    #[tokio::test]
    async fn all_public_tab_endpoints_failing_records_single_outage_episode() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let clients = crate::network::NetworkClients::new(store);
        let proxy = CursorProxy::cursor(clients.clone());

        let hits_a = Arc::new(AtomicUsize::new(0));
        let url_a = spawn_mock_server(StatusCode::BAD_GATEWAY, "a", Arc::clone(&hits_a)).await;
        let hits_b = Arc::new(AtomicUsize::new(0));
        let url_b =
            spawn_mock_server(StatusCode::SERVICE_UNAVAILABLE, "b", Arc::clone(&hits_b)).await;
        let urls = [url_a.as_str(), url_b.as_str()];

        // First all-failed request transitions healthy -> down and increments once.
        let req1 = Request::builder()
            .method("POST")
            .uri("/aiserver.v1.AiService/CppConfig")
            .body(Body::from("p1"))
            .unwrap();
        let resp1 = forward_to_services(&proxy, req1, &urls).await.unwrap();
        assert_eq!(resp1.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(clients.public_tab_outage_count(), 1);

        // Consecutive all-failed request keeps the same episode count (no alert spam).
        let req2 = Request::builder()
            .method("POST")
            .uri("/aiserver.v1.AiService/CppConfig")
            .body(Body::from("p2"))
            .unwrap();
        let resp2 = forward_to_services(&proxy, req2, &urls).await.unwrap();
        assert_eq!(resp2.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(clients.public_tab_outage_count(), 1);
    }
}
