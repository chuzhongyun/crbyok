//! A HEAD probe never receives provider credentials or follows redirects.
use reqwest::Client;
use std::time::{Duration, Instant};
use url::Url;

pub(super) async fn probe(client: &Client, mut url: Url) -> control_api::ProviderReachability {
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    let start = Instant::now();
    let result = client
        .head(url)
        .timeout(Duration::from_secs(5))
        .send()
        .await;
    control_api::ProviderReachability {
        http_status: result.as_ref().ok().map(|r| r.status().as_u16()),
        timed_out: result.as_ref().is_err_and(reqwest::Error::is_timeout),
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[tokio::test]
    async fn reachable_unauthorized_does_not_send_secrets() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let request = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            stream
                .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8_lossy(&buf[..n]).to_lowercase()
        });
        let result = probe(
            &Client::builder().no_proxy().build().unwrap(),
            Url::parse(&format!("http://user:pass@{addr}/api?key=secret")).unwrap(),
        )
        .await;
        assert_eq!(result.http_status, Some(401));
        let raw = request.await.unwrap();
        assert!(raw.starts_with("head /api "));
        assert!(!raw.contains("authorization") && !raw.contains("secret"));
    }
}
