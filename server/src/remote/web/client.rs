use super::{
    denied,
    identity::{random, Identity},
};
use crate::Result;
use futures_util::{SinkExt, StreamExt};
use remote_web_crypto::route;
use std::time::Duration;
use tokio_tungstenite::{
    tungstenite::{
        handshake::{client::generate_key, derive_accept_key},
        protocol::{Role, WebSocketConfig},
        Message,
    },
    WebSocketStream,
};

pub(super) type Socket = WebSocketStream<reqwest::Upgraded>;
#[derive(Clone)]
pub(in crate::remote) struct Endpoint {
    pub origin: String,
    pub issuer: String,
    pub http: reqwest::Client,
}

const OFFICIAL_ORIGIN: &str = "https://remote.cznova.com";

impl Endpoint {
    // Release builds never read fixture origins, issuers or trust anchors.
    pub fn configured_origin() -> Result<String> {
        #[cfg(debug_assertions)]
        if std::env::var_os("CRBYOK_WEB_REMOTE_ORIGIN").is_some() {
            let origin = std::env::var("CRBYOK_WEB_REMOTE_ORIGIN").map_err(|_| denied())?;
            if std::env::var_os("CRBYOK_DATA_DIR").is_none() || !fixture_origin(&origin) {
                return Err(denied());
            }
            return Ok(origin);
        }
        Ok(OFFICIAL_ORIGIN.to_owned())
    }

    pub fn configured() -> Result<Self> {
        let origin = Self::configured_origin()?;
        #[cfg(debug_assertions)]
        if origin != OFFICIAL_ORIGIN {
            return Self::fixture(origin);
        }
        Ok(Self {
            issuer: format!("{origin}/realms/crbyok"),
            origin,
            http: http_client().build().map_err(|_| denied())?,
        })
    }

    #[cfg(debug_assertions)]
    fn fixture(origin: String) -> Result<Self> {
        let issuer = std::env::var("CRBYOK_WEB_REMOTE_TEST_ISSUER")
            .unwrap_or_else(|_| format!("{origin}/realms/crbyok"));
        let url = url::Url::parse(&issuer).map_err(|_| denied())?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str() != Some("127.0.0.1") {
            return Err(denied());
        }
        let mut http = http_client().no_proxy().tls_built_in_root_certs(false);
        if let Some(path) = std::env::var_os("CRBYOK_WEB_REMOTE_TEST_CERT_DER") {
            let der = std::fs::read(path)?;
            http = http
                .add_root_certificate(reqwest::Certificate::from_der(&der).map_err(|_| denied())?);
        }
        Ok(Self {
            origin,
            issuer,
            http: http.build().map_err(|_| denied())?,
        })
    }

    pub async fn socket(&self, role: &str) -> Result<Socket> {
        // Upgrade the same HTTPS client used for binding. A separate TCP
        // connection would silently bypass the system proxy on macOS.
        let key = generate_key();
        let response = self
            .http
            .get(format!("{}/v1/{role}", self.origin))
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", &key)
            .send()
            .await
            .map_err(|_| denied())?;
        if response.status() != reqwest::StatusCode::SWITCHING_PROTOCOLS
            || !valid_upgrade(response.headers(), &key)
        {
            return Err(denied());
        }
        let stream = response.upgrade().await.map_err(|_| denied())?;
        let cfg = WebSocketConfig::default()
            .max_message_size(Some(48 * 1024 + 16))
            .max_frame_size(Some(48 * 1024 + 16));
        Ok(WebSocketStream::from_raw_socket(stream, Role::Client, Some(cfg)).await)
    }
    pub async fn connect(
        &self,
        identity: &Identity,
        salt: &[u8; 32],
        ticket: &str,
    ) -> Result<Socket> {
        let mut socket = self.socket("desktop").await?;
        let nonce = binary(&mut socket).await?;
        let (id, mut proof) = route::register(
            &identity.signing,
            salt,
            nonce.as_slice().try_into().map_err(|_| denied())?,
        );
        proof.extend(hex::decode(ticket).map_err(|_| denied())?);
        send(&mut socket, proof).await?;
        if !matches!(socket.next().await,Some(Ok(Message::Text(ref registered))) if registered.as_str()==id)
        {
            return Err(denied());
        }
        Ok(socket)
    }
}

fn valid_upgrade(headers: &reqwest::header::HeaderMap, key: &str) -> bool {
    let mut accept = headers.get_all("sec-websocket-accept").into_iter();
    accept
        .next()
        .is_some_and(|v| v == &derive_accept_key(key.as_bytes()))
        && accept.next().is_none()
        && headers
            .get("upgrade")
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"))
        && headers.get_all("connection").iter().any(|v| {
            v.to_str().is_ok_and(|value| {
                value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
            })
        })
        && !headers.contains_key("sec-websocket-extensions")
        && !headers.contains_key("sec-websocket-protocol")
}

fn http_client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .use_rustls_tls()
        .http1_only()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
}

#[cfg(debug_assertions)]
fn fixture_origin(origin: &str) -> bool {
    url::Url::parse(origin).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("127.0.0.1")
            && url.origin().ascii_serialization() == origin
    })
}

pub(super) async fn binary(s: &mut Socket) -> Result<Vec<u8>> {
    loop {
        match s.next().await {
            Some(Ok(Message::Ping(_))) => s.flush().await.map_err(|_| denied())?,
            Some(Ok(Message::Pong(_))) => continue,
            Some(Ok(Message::Binary(data))) => return Ok(data.to_vec()),
            _ => return Err(denied()),
        }
    }
}
pub(super) async fn send(s: &mut Socket, data: Vec<u8>) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), s.send(Message::Binary(data.into())))
        .await
        .map_err(|_| denied())?
        .map_err(|_| denied())
}
pub fn retry_delay(attempt: u32) -> Duration {
    let cap = (500u64 << attempt.min(6)).min(30_000);
    let jitter = u16::from_be_bytes(random().unwrap_or([0, 0])) as u64;
    Duration::from_millis(cap / 2 + jitter % (cap / 2 + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_account_and_relay_share_one_https_origin() {
        let endpoint = Endpoint::configured().unwrap();
        assert_eq!(endpoint.origin, "https://remote.cznova.com");
        assert_eq!(endpoint.issuer, "https://remote.cznova.com/realms/crbyok");
    }

    #[test]
    fn upgrade_requires_matching_key_and_no_unsolicited_protocol() {
        let key = generate_key();
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("connection", "keep-alive, Upgrade".parse().unwrap());
        headers.insert("upgrade", "WebSocket".parse().unwrap());
        headers.insert(
            "sec-websocket-accept",
            derive_accept_key(key.as_bytes()).parse().unwrap(),
        );
        assert!(valid_upgrade(&headers, &key));
        assert!(!valid_upgrade(&headers, &generate_key()));
        for name in ["connection", "upgrade", "sec-websocket-accept"] {
            let mut invalid = headers.clone();
            invalid.remove(name);
            assert!(!valid_upgrade(&invalid, &key));
        }
        for name in [
            "sec-websocket-extensions",
            "sec-websocket-protocol",
            "sec-websocket-accept",
        ] {
            let mut invalid = headers.clone();
            invalid.append(name, "unexpected".parse().unwrap());
            assert!(!valid_upgrade(&invalid, &key));
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn local_fixture_cannot_override_the_official_service() {
        assert!(fixture_origin("https://127.0.0.1:4443"));
        for origin in [
            OFFICIAL_ORIGIN,
            "http://127.0.0.1",
            "https://127.0.0.1/other",
            "https://127.0.0.1?test",
            "https://127.0.0.1.example.org",
            "https://user@127.0.0.1",
        ] {
            assert!(!fixture_origin(origin));
        }
    }

    #[tokio::test]
    #[ignore = "contacts the official service without credentials"]
    async fn official_desktop_handshakes() {
        let endpoint = Endpoint::configured().unwrap();
        assert_eq!(endpoint.origin, OFFICIAL_ORIGIN);
        let (_login, url) = super::super::account::Login::start(None).await.unwrap();
        let url = url::Url::parse(&url).unwrap();
        assert_eq!(url.origin().ascii_serialization(), endpoint.origin);
        let params: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(params["client_id"], "desktop");
        assert_eq!(params["code_challenge_method"], "S256");
        assert!(params["redirect_uri"].starts_with("http://127.0.0.1:"));
        assert!(params["redirect_uri"].ends_with("/callback"));
        let response = endpoint
            .http
            .get(format!("{}/api/v1/me", endpoint.origin))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
        tokio::time::timeout(Duration::from_secs(20), async {
            let mut presence = endpoint.socket("presence").await.unwrap();
            let hello = presence.next().await.unwrap().unwrap().into_text().unwrap();
            let hello: serde_json::Value = serde_json::from_str(&hello).unwrap();
            assert_eq!(hello["nonce"].as_array().unwrap().len(), 32);
            presence.close(None).await.unwrap();
            let mut relay = endpoint.socket("desktop").await.unwrap();
            assert_eq!(binary(&mut relay).await.unwrap().len(), 32);
            relay.close(None).await.unwrap();
        })
        .await
        .unwrap();
    }

    #[test]
    fn re_registration_delay_is_bounded_and_saturates() {
        for attempt in [0, 1, 2, 6, 100, u32::MAX] {
            let delay = super::retry_delay(attempt).as_millis();
            let cap = (500u128 << attempt.min(6)).min(30_000);
            assert!((cap / 2..=cap).contains(&delay));
        }
    }
}
