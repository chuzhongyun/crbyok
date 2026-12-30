//! Owns reusable outbound HTTP clients configured from persisted proxy settings.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use tokio::sync::RwLock;

use crate::{
    storage::{ProxySettingsSecret, Store},
    Error, Result,
};

const LOCAL_NO_PROXY: &str = "127.0.0.1,localhost,127.0.0.0/8,::1";
const LOOPBACK_HOSTS: [&str; 4] = ["127.0.0.1", "localhost", "127.0.0.0/8", "::1"];

/// Merges mandatory loopback bypass hosts into an existing `NO_PROXY` list.
pub fn merged_loopback_no_proxy(existing: Option<&str>) -> String {
    let mut entries = Vec::<String>::new();
    if let Some(raw) = existing {
        for item in raw
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !entries.iter().any(|e| e.eq_ignore_ascii_case(item)) {
                entries.push(item.to_owned());
            }
        }
    }
    for host in LOOPBACK_HOSTS {
        if !entries.iter().any(|e| e.eq_ignore_ascii_case(host)) {
            entries.push(host.to_owned());
        }
    }
    entries.join(",")
}

/// Ensures child processes (such as Deno plugin workers) always bypass proxies
/// for local loopback addresses via both uppercase and lowercase `NO_PROXY`.
pub fn apply_loopback_no_proxy_env(command: &mut tokio::process::Command) {
    let existing = std::env::var("NO_PROXY")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("no_proxy")
                .ok()
                .filter(|v| !v.trim().is_empty())
        });
    let merged = merged_loopback_no_proxy(existing.as_deref());
    command.env("NO_PROXY", &merged).env("no_proxy", &merged);
}

#[derive(Default)]
struct PublicTabOutageState {
    currently_down: AtomicBool,
    outage_count: AtomicU64,
}

#[derive(Clone)]
pub struct NetworkClients {
    pub(crate) positions: crate::provider::routing::Positions,
    pub(crate) health: crate::provider::routing::Health,
    store: Store,
    cache: Arc<RwLock<ClientCache>>,
    public_tab_outage: Arc<PublicTabOutageState>,
}

#[derive(Default)]
struct ClientCache {
    default: Option<reqwest::Client>,
    cursor: Option<reqwest::Client>,
    provider: Option<(Duration, reqwest::Client)>,
}

impl NetworkClients {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            cache: Arc::new(RwLock::new(ClientCache::default())),
            positions: Default::default(),
            health: Default::default(),
            public_tab_outage: Arc::new(PublicTabOutageState::default()),
        }
    }

    pub fn record_public_tab_success(&self) {
        self.public_tab_outage
            .currently_down
            .store(false, Ordering::Release);
    }

    pub fn record_public_tab_all_failed(&self) {
        if !self
            .public_tab_outage
            .currently_down
            .swap(true, Ordering::AcqRel)
        {
            self.public_tab_outage
                .outage_count
                .fetch_add(1, Ordering::AcqRel);
        }
    }

    pub fn public_tab_outage_count(&self) -> u64 {
        self.public_tab_outage.outage_count.load(Ordering::Acquire)
    }

    pub async fn default_client(&self) -> Result<reqwest::Client> {
        if let Some(client) = self.cache.read().await.default.clone() {
            return Ok(client);
        }
        let mut cache = self.cache.write().await;
        if let Some(client) = cache.default.clone() {
            return Ok(client);
        }
        let client = client_builder(&self.store).await?.build()?;
        cache.default = Some(client.clone());
        Ok(client)
    }

    pub async fn cursor_client(&self) -> Result<reqwest::Client> {
        if let Some(client) = self.cache.read().await.cursor.clone() {
            return Ok(client);
        }
        let mut cache = self.cache.write().await;
        if let Some(client) = cache.cursor.clone() {
            return Ok(client);
        }
        let client = client_builder(&self.store)
            .await?
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        cache.cursor = Some(client.clone());
        Ok(client)
    }

    pub async fn provider_client(&self, timeout: Duration) -> Result<reqwest::Client> {
        if let Some((_, client)) = self
            .cache
            .read()
            .await
            .provider
            .as_ref()
            .filter(|(cached_timeout, _)| *cached_timeout == timeout)
        {
            return Ok(client.clone());
        }
        let mut cache = self.cache.write().await;
        if let Some((_, client)) = cache
            .provider
            .as_ref()
            .filter(|(cached_timeout, _)| *cached_timeout == timeout)
        {
            return Ok(client.clone());
        }
        let client = client_builder(&self.store)
            .await?
            .timeout(timeout)
            .build()?;
        cache.provider = Some((timeout, client.clone()));
        Ok(client)
    }

    pub async fn invalidate(&self) {
        *self.cache.write().await = ClientCache::default();
    }
}

pub async fn client_builder(store: &Store) -> Result<reqwest::ClientBuilder> {
    let settings = store.proxy_settings_secret().await?;
    // Use the platform TLS stack for compatibility with provider gateways that
    // only offer legacy TLS 1.2 cipher suites unsupported by rustls.
    let mut builder = reqwest::Client::builder().use_native_tls();
    if settings.mode.is_custom() {
        builder = builder.proxy(custom_proxy(&settings)?);
    } else if let Some(proxy) = env_proxy_with_loopback_bypass() {
        builder = builder.proxy(proxy);
    }
    Ok(builder)
}

pub async fn client(store: &Store) -> Result<reqwest::Client> {
    Ok(client_builder(store).await?.build()?)
}

pub async fn blocking_client_builder(store: &Store) -> Result<reqwest::blocking::ClientBuilder> {
    let settings = store.proxy_settings_secret().await?;
    let mut builder = reqwest::blocking::Client::builder().use_native_tls();
    if settings.mode.is_custom() {
        builder = builder.proxy(custom_proxy(&settings)?);
    } else if let Some(proxy) = env_proxy_with_loopback_bypass() {
        builder = builder.proxy(proxy);
    }
    Ok(builder)
}

fn env_proxy_with_loopback_bypass() -> Option<reqwest::Proxy> {
    let http = read_env_var_ci("HTTP_PROXY");
    let https = read_env_var_ci("HTTPS_PROXY");
    let all = read_env_var_ci("ALL_PROXY");
    if http.is_none() && https.is_none() && all.is_none() {
        return None;
    }
    let no_proxy_raw = merged_loopback_no_proxy(read_env_var_ci("NO_PROXY").as_deref());
    env_proxy_from_values(http, https, all, Some(no_proxy_raw))
}

fn read_env_var_ci(upper: &str) -> Option<String> {
    let lower = upper.to_ascii_lowercase();
    std::env::var(&lower)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var(upper)
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
}

fn env_proxy_from_values(
    http: Option<String>,
    https: Option<String>,
    all: Option<String>,
    no_proxy: Option<String>,
) -> Option<reqwest::Proxy> {
    let http_url = http.and_then(|v| url::Url::parse(v.trim()).ok());
    let https_url = https.and_then(|v| url::Url::parse(v.trim()).ok());
    let all_url = all.and_then(|v| url::Url::parse(v.trim()).ok());
    if http_url.is_none() && https_url.is_none() && all_url.is_none() {
        return None;
    }
    let no_proxy_list = merged_loopback_no_proxy(no_proxy.as_deref());
    let proxy = reqwest::Proxy::custom(move |target| {
        if url_host_is_loopback(target) {
            return None;
        }
        match target.scheme() {
            "http" => http_url.clone().or_else(|| all_url.clone()),
            "https" => https_url.clone().or_else(|| all_url.clone()),
            _ => all_url.clone(),
        }
    })
    .no_proxy(reqwest::NoProxy::from_string(&no_proxy_list));
    Some(proxy)
}

fn custom_proxy(settings: &ProxySettingsSecret) -> Result<reqwest::Proxy> {
    let mut proxy = reqwest::Proxy::all(&settings.address)?
        .no_proxy(reqwest::NoProxy::from_string(LOCAL_NO_PROXY));
    if settings.auth_enabled {
        proxy = proxy.basic_auth(&settings.username, &settings.password);
    }
    Ok(proxy)
}

pub fn reject_self_proxy(address: &str, local_proxy_port: u16) -> Result<()> {
    if local_proxy_port == 0 {
        return Ok(());
    }
    let url = url::Url::parse(address)
        .map_err(|error| Error::Config(format!("invalid proxy address: {error}")))?;
    if url.port_or_known_default() == Some(local_proxy_port) && url_host_is_loopback(&url) {
        return Err(Error::Config(
            "proxy address cannot point to the CR BYOK local proxy".into(),
        ));
    }
    Ok(())
}

fn url_host_is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => {
            host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
        }
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::storage::ProxyMode;

    fn custom_settings(address: String) -> ProxySettingsSecret {
        ProxySettingsSecret {
            mode: ProxyMode::Custom,
            address,
            auth_enabled: false,
            username: String::new(),
            password: String::new(),
        }
    }

    #[test]
    fn rejects_only_own_loopback_proxy_port() {
        for address in [
            "http://localhost:15721",
            "http://localhost.:15721",
            "http://127.0.0.2:15721",
            "http://[::1]:15721",
        ] {
            assert!(reject_self_proxy(address, 15721).is_err(), "{address}");
        }
        assert!(reject_self_proxy("http://127.0.0.1:7890", 15721).is_ok());
        assert!(reject_self_proxy("http://192.168.1.2:15721", 15721).is_ok());
        assert!(reject_self_proxy("http://127.0.0.1:15721", 0).is_ok());
    }

    #[tokio::test]
    async fn custom_proxy_bypasses_loopback_destinations() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_address = proxy_listener.local_addr().unwrap();
        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_address = target_listener.local_addr().unwrap();
        let target = tokio::spawn(async move {
            let (mut socket, _) = target_listener.accept().await.unwrap();
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
        });
        let settings = custom_settings(format!("http://{proxy_address}"));
        let client = reqwest::Client::builder()
            .proxy(custom_proxy(&settings).unwrap())
            .build()
            .unwrap();

        let body = client
            .get(format!("http://{target_address}"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        assert_eq!(body, "ok");
        target.await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), proxy_listener.accept())
                .await
                .is_err(),
            "loopback destination unexpectedly reached the configured proxy"
        );
    }

    #[tokio::test]
    async fn env_proxy_bypasses_loopback_even_when_no_proxy_is_absent() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_address = proxy_listener.local_addr().unwrap();
        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_address = target_listener.local_addr().unwrap();
        let target = tokio::spawn(async move {
            let (mut socket, _) = target_listener.accept().await.unwrap();
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
        });
        let proxy =
            env_proxy_from_values(Some(format!("http://{proxy_address}")), None, None, None)
                .expect("env proxy should be constructed");
        let client = reqwest::Client::builder().proxy(proxy).build().unwrap();
        let body = client
            .get(format!("http://{target_address}"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(body, "ok");
        target.await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), proxy_listener.accept())
                .await
                .is_err(),
            "loopback destination unexpectedly reached the env proxy"
        );
    }

    #[test]
    fn merged_loopback_no_proxy_preserves_existing_and_appends_loopback() {
        let merged = merged_loopback_no_proxy(Some("corp.internal, LOCALHOST"));
        assert!(merged.contains("corp.internal"));
        assert!(merged.contains("127.0.0.1"));
        assert!(merged.contains("127.0.0.0/8"));
        assert!(merged.contains("::1"));
        assert_eq!(
            merged
                .split(',')
                .filter(|item| item.eq_ignore_ascii_case("localhost"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn native_tls_clients_advertise_h2_over_alpn() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let capture = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0_u8; 4096];
            let read = socket.read(&mut buf).await.unwrap_or(0);
            buf[..read].to_vec()
        });
        let client = reqwest::Client::builder()
            .use_native_tls()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        let _ = client.get(format!("https://{addr}/")).send().await;
        let hello = capture.await.unwrap();
        // TLS ALPN extension (0x0010) encodes protocol names as length-prefixed bytes:
        // `\x02h2` and `\x08http/1.1`.
        assert!(
            hello.windows(3).any(|w| w == b"\x02h2"),
            "native-tls ClientHello did not advertise h2 over ALPN (len={})",
            hello.len()
        );
        assert!(
            hello.windows(9).any(|w| w == b"\x08http/1.1"),
            "native-tls ClientHello did not advertise http/1.1 over ALPN (len={})",
            hello.len()
        );
    }
}
