//! iroh QUIC/TLS 1.3 endpoint wrapper with LAN-direct, P2P hole-punching, and blind relay modes.
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    str::FromStr,
};

use iroh::{
    endpoint::{presets, Connection, RecvStream, SendStream},
    Endpoint, EndpointAddr, PublicKey, RelayMode, RelayUrl,
};
use serde::{Deserialize, Serialize};

use crate::{
    framing::{read_frame, write_frame},
    identity::DeviceIdentity,
    LinkError, Result, DEFAULT_DIRECT_UDP_PORT, LINK_ALPN,
};

fn with_port(address: &str, port: u16) -> String {
    if let Ok(ip) = address.parse::<IpAddr>() {
        return SocketAddr::new(ip, port).to_string();
    }
    if address.contains(':') && !address.ends_with(']') {
        address.to_owned()
    } else {
        format!("{address}:{port}")
    }
}

async fn resolve_addresses(hints: &[String]) -> (Vec<SocketAddr>, Option<bool>) {
    let mut all = Vec::new();
    let mut jobs = tokio::task::JoinSet::new();
    for hint in hints.iter().take(32) {
        let hint = hint.trim();
        if let Ok(ip) = hint.parse::<SocketAddr>() {
            all.push(ip);
        } else if !hint.is_empty() {
            let host = hint.to_owned();
            jobs.spawn(async move {
                tokio::net::lookup_host(host)
                    .await
                    .map(|a| a.collect::<Vec<_>>())
            });
        }
    }
    let mut resolved = (!jobs.is_empty()).then_some(false);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while let Some(result) = jobs.join_next().await {
            if let Ok(Ok(addrs)) = result {
                if !addrs.is_empty() {
                    resolved = Some(true);
                }
                all.extend(addrs);
            }
        }
    })
    .await;
    (all, resolved)
}

/// Default blind relays when `RelayModeConfig::Auto` is active.
/// Operators can override or host their own via `deploy/iroh-relay/`.
pub const DEFAULT_RELAYS: &[&str] = &[];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RelayModeConfig {
    /// Use built-in default relay pool (falls back to direct/LAN when empty).
    #[default]
    Auto,
    /// Use a single user-provided self-hosted `iroh-relay` URL.
    Custom { url: String },
    /// Disable all relays; bind a fixed UDP port for public IP / DDNS / LAN direct access.
    DirectOnly {
        #[serde(default = "default_direct_port")]
        udp_port: u16,
        #[serde(default)]
        public_address: Option<String>,
    },
}

fn default_direct_port() -> u16 {
    DEFAULT_DIRECT_UDP_PORT
}

#[derive(Clone, Debug)]
pub struct LinkNodeConfig {
    pub identity: DeviceIdentity,
    pub relay_mode: RelayModeConfig,
    /// Optional preferred UDP port to bind in `Auto` / `Custom` relay modes so desktop
    /// keeps a stable LAN address across restarts (falls back to ephemeral port if busy).
    pub preferred_udp_port: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathKind {
    LanDirect,
    P2pDirect,
    Relay,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionMetrics {
    pub dns_resolved: Option<bool>,
    pub path_kind: PathKind,
    pub rtt_ms: Option<u32>,
    pub remote_addr: Option<String>,
}

#[derive(Clone)]
pub struct LinkNode {
    endpoint: Endpoint,
    identity: DeviceIdentity,
    relay_mode: RelayModeConfig,
}

impl LinkNode {
    pub async fn bind(config: LinkNodeConfig) -> Result<Self> {
        let make_builder = |preferred_port: Option<u16>| -> Result<iroh::endpoint::Builder> {
            let mut builder = Endpoint::builder(presets::Minimal)
                .secret_key(config.identity.secret_key())
                .alpns(vec![LINK_ALPN.to_vec()]);

            match &config.relay_mode {
                RelayModeConfig::Auto => {
                    if DEFAULT_RELAYS.is_empty() {
                        builder = builder.relay_mode(RelayMode::Default);
                    } else {
                        let urls = DEFAULT_RELAYS
                            .iter()
                            .filter_map(|raw| RelayUrl::from_str(raw).ok())
                            .collect::<Vec<_>>();
                        builder = builder.relay_mode(RelayMode::custom(urls));
                    }
                    if let Some(port) = preferred_port.filter(|&p| p > 0) {
                        builder = builder
                            .clear_ip_transports()
                            .bind_addr((Ipv4Addr::UNSPECIFIED, port))
                            .map_err(|error| {
                                LinkError::Transport(format!("bind UDP port {port}: {error}"))
                            })?;
                    }
                }
                RelayModeConfig::Custom { url } => {
                    let parsed = RelayUrl::from_str(url.trim()).map_err(|error| {
                        LinkError::Transport(format!("invalid relay URL: {error}"))
                    })?;
                    builder = builder.relay_mode(RelayMode::custom([parsed]));
                    if let Some(port) = preferred_port.filter(|&p| p > 0) {
                        builder = builder
                            .clear_ip_transports()
                            .bind_addr((Ipv4Addr::UNSPECIFIED, port))
                            .map_err(|error| {
                                LinkError::Transport(format!("bind UDP port {port}: {error}"))
                            })?;
                    }
                }
                RelayModeConfig::DirectOnly { udp_port, .. } => {
                    builder = builder.relay_mode(RelayMode::Disabled);
                    if *udp_port != 0 {
                        builder = builder
                            .clear_ip_transports()
                            .bind_addr((Ipv4Addr::UNSPECIFIED, *udp_port))
                            .map_err(|error| {
                                LinkError::Transport(format!("bind UDP port {udp_port}: {error}"))
                            })?
                            .bind_addr((std::net::Ipv6Addr::UNSPECIFIED, *udp_port))
                            .map_err(|error| {
                                LinkError::Transport(format!(
                                    "bind IPv6 UDP port {udp_port}: {error}"
                                ))
                            })?;
                    }
                }
            }
            Ok(builder)
        };

        let endpoint = match config.preferred_udp_port.filter(|&p| p > 0) {
            Some(port) if !matches!(config.relay_mode, RelayModeConfig::DirectOnly { .. }) => {
                match make_builder(Some(port))?.bind().await {
                    Ok(ep) => ep,
                    Err(_) => make_builder(None)?.bind().await.map_err(|error| {
                        LinkError::Transport(format!("bind iroh endpoint: {error}"))
                    })?,
                }
            }
            _ => make_builder(None)?
                .bind()
                .await
                .map_err(|error| LinkError::Transport(format!("bind iroh endpoint: {error}")))?,
        };

        Ok(Self {
            endpoint,
            identity: config.identity,
            relay_mode: config.relay_mode,
        })
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    pub fn device_id(&self) -> String {
        self.identity.device_id()
    }

    pub fn direct_only(&self) -> bool {
        matches!(self.relay_mode, RelayModeConfig::DirectOnly { .. })
    }

    pub fn relay_urls(&self) -> Vec<String> {
        self.endpoint
            .addr()
            .relay_urls()
            .map(|url| url.to_string())
            .collect()
    }

    /// Returns up to 2 prioritized direct addresses suitable for compact pairing QR codes.
    /// Filters out loopback, link-local, multicast, and VPN fake-IP ranges so the QR stays sparse.
    pub fn pairing_direct_addrs(&self) -> Vec<String> {
        let mut ranked: Vec<(u8, String)> = Vec::new();

        if let RelayModeConfig::DirectOnly {
            public_address: Some(public),
            udp_port,
        } = &self.relay_mode
        {
            let trimmed = public.trim();
            if !trimmed.is_empty() {
                let formatted = with_port(trimmed, *udp_port);
                ranked.push((0, formatted));
            }
        }

        for addr in self.endpoint.addr().ip_addrs() {
            let priority = match addr.ip() {
                std::net::IpAddr::V4(v4) => {
                    let [a, b, _, _] = v4.octets();
                    if v4.is_loopback()
                        || v4.is_link_local()
                        || v4.is_unspecified()
                        || v4.is_multicast()
                        || v4.is_broadcast()
                        // Skip RFC 2544 benchmark / Clash fake-IP (198.18.0.0/15) & CGNAT (100.64.0.0/10)
                        || (a == 198 && (b == 18 || b == 19))
                    {
                        continue;
                    }
                    if v4.is_private() {
                        // Prefer 192.168.x.x (typical home/office Wi-Fi) over 10.x / 172.16.x
                        if a == 192 && b == 168 {
                            1
                        } else {
                            2
                        }
                    } else if a == 100 && (64..=127).contains(&b) {
                        4
                    } else {
                        3
                    }
                }
                std::net::IpAddr::V6(v6) => {
                    let seg0 = v6.segments()[0];
                    if v6.is_loopback()
                        || v6.is_unspecified()
                        || v6.is_multicast()
                        || (seg0 & 0xffc0) == 0xfe80 // link-local fe80::/10
                        || (seg0 & 0xfe00) == 0xfc00
                    // unique-local fc00::/7
                    {
                        continue;
                    }
                    5
                }
            };
            let s = addr.to_string();
            if !ranked.iter().any(|(_, existing)| existing == &s) {
                ranked.push((priority, s));
            }
        }

        ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        // Keep at most 2 addresses (and avoid long IPv6 strings if we already have an IPv4 address).
        let has_ipv4 = ranked.iter().any(|(p, _)| *p <= 4);
        ranked
            .into_iter()
            .filter(|(p, _)| !has_ipv4 || *p <= 4)
            .take(2)
            .map(|(_, s)| s)
            .collect()
    }

    pub fn direct_addrs(&self) -> Vec<String> {
        let mut addrs = Vec::new();
        for addr in self.endpoint.addr().ip_addrs() {
            addrs.push(addr.to_string());
        }
        if let RelayModeConfig::DirectOnly {
            public_address: Some(public),
            udp_port,
        } = &self.relay_mode
        {
            let trimmed = public.trim();
            if !trimmed.is_empty() {
                let formatted = with_port(trimmed, *udp_port);
                if !addrs.contains(&formatted) {
                    addrs.push(formatted);
                }
            }
        }
        addrs
    }

    pub fn bound_udp_port(&self) -> Option<u16> {
        self.endpoint
            .bound_sockets()
            .into_iter()
            .next()
            .map(|sock| sock.port())
            .or_else(|| self.endpoint.addr().ip_addrs().next().map(SocketAddr::port))
    }

    pub async fn accept(&self) -> Option<Result<LinkConnection>> {
        let incoming = self.endpoint.accept().await?;
        let conn = match incoming.await {
            Ok(conn) => conn,
            Err(error) => {
                return Some(Err(LinkError::Transport(format!(
                    "accept iroh connection: {error}"
                ))));
            }
        };
        Some(Ok(LinkConnection { conn, dns: None }))
    }

    pub async fn connect(
        &self,
        remote_pubkey: PublicKey,
        relay_hints: &[String],
        direct_addrs: &[String],
    ) -> Result<LinkConnection> {
        let mut addr = EndpointAddr::new(remote_pubkey);
        for raw in relay_hints.iter().filter(|_| !self.direct_only()) {
            if let Ok(relay) = RelayUrl::from_str(raw.trim()) {
                addr = addr.with_relay_url(relay);
            }
        }
        let (addrs, dns) = resolve_addresses(direct_addrs).await;
        for sock in addrs {
            addr = addr.with_ip_addr(sock);
        }
        if dns == Some(false) && addr.ip_addrs().next().is_none() && relay_hints.is_empty() {
            return Err(LinkError::Transport("DDNS resolution failed".into()));
        }
        let conn = self
            .endpoint
            .connect(addr, LINK_ALPN)
            .await
            .map_err(|error| LinkError::Transport(format!("connect iroh peer: {error}")))?;
        Ok(LinkConnection { conn, dns })
    }

    pub async fn close(self) {
        self.endpoint.close().await;
    }
}

#[derive(Clone)]
pub struct LinkConnection {
    dns: Option<bool>,
    conn: Connection,
}

impl LinkConnection {
    pub fn remote_public_key(&self) -> PublicKey {
        self.conn.remote_id()
    }

    pub fn remote_device_id(&self) -> String {
        hex::encode(self.conn.remote_id().as_bytes())
    }

    pub fn remote_public_bytes(&self) -> [u8; 32] {
        *self.conn.remote_id().as_bytes()
    }

    pub fn metrics(&self) -> ConnectionMetrics {
        let paths = self.conn.paths();
        let selected = paths
            .iter()
            .find(|path| path.is_selected())
            .or_else(|| paths.iter().next());
        let Some(path) = selected else {
            return ConnectionMetrics {
                dns_resolved: self.dns,
                path_kind: PathKind::Unknown,
                rtt_ms: None,
                remote_addr: None,
            };
        };
        let rtt_ms = Some(path.rtt().as_millis() as u32);
        let remote_addr = Some(path.remote_addr().to_string());
        let path_kind = if path.is_relay() {
            PathKind::Relay
        } else if let iroh::TransportAddr::Ip(sock) = path.remote_addr() {
            if is_lan_ip(sock.ip()) {
                PathKind::LanDirect
            } else {
                PathKind::P2pDirect
            }
        } else {
            PathKind::Unknown
        };
        ConnectionMetrics {
            dns_resolved: self.dns,
            path_kind,
            rtt_ms,
            remote_addr,
        }
    }

    pub async fn open_bi(&self) -> Result<(SendStream, RecvStream)> {
        self.conn
            .open_bi()
            .await
            .map_err(|error| LinkError::Transport(format!("open bi stream: {error}")))
    }

    pub async fn accept_bi(&self) -> Result<(SendStream, RecvStream)> {
        self.conn
            .accept_bi()
            .await
            .map_err(|error| LinkError::Transport(format!("accept bi stream: {error}")))
    }

    /// Runs a single request/response over a dedicated QUIC stream (for bulk payloads).
    pub async fn bulk_exchange(&self, payload: &[u8]) -> Result<Vec<u8>> {
        let (mut send, mut recv) = self.open_bi().await?;
        write_frame(&mut send, payload).await?;
        send.finish()
            .map_err(|error| LinkError::Transport(format!("finish bulk send: {error}")))?;
        read_frame(&mut recv)
            .await?
            .ok_or_else(|| LinkError::Transport("bulk stream closed without response".into()))
    }

    pub fn close(&self, code: u32, reason: &[u8]) {
        self.conn.close(code.into(), reason);
    }
}

fn is_lan_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unique_local() || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn domain_and_literal_addresses_coexist() {
        assert_eq!(with_port("example.org", 47200), "example.org:47200");
        assert_eq!(with_port("example.org:7000", 47200), "example.org:7000");
        assert_eq!(with_port("::1", 42), "[::1]:42");
        let (a, ok) = resolve_addresses(&["localhost:47200".into(), "[::1]:44".into()]).await;
        assert_eq!(ok, Some(true));
        assert!(a.iter().any(|x| x.port() == 47200));
        assert!(a.iter().any(|x| x.port() == 44));
    }

    #[tokio::test]
    async fn two_iroh_endpoints_exchange_encrypted_control_and_bulk_streams() {
        let desktop_id = DeviceIdentity::generate();
        let phone_id = DeviceIdentity::generate();

        let desktop = LinkNode::bind(LinkNodeConfig {
            identity: desktop_id.clone(),
            relay_mode: RelayModeConfig::DirectOnly {
                udp_port: 0,
                public_address: None,
            },
            preferred_udp_port: None,
        })
        .await
        .unwrap();

        let phone = LinkNode::bind(LinkNodeConfig {
            identity: phone_id.clone(),
            relay_mode: RelayModeConfig::DirectOnly {
                udp_port: 0,
                public_address: None,
            },
            preferred_udp_port: None,
        })
        .await
        .unwrap();

        let port = desktop.bound_udp_port().expect("bound UDP port");
        let addrs = vec![format!("127.0.0.1:{port}")];

        let accept_task = tokio::spawn({
            let desktop = desktop.clone();
            async move {
                let conn = desktop.accept().await.unwrap().unwrap();
                assert_eq!(conn.remote_device_id(), phone_id.device_id());
                let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                let req = read_frame(&mut recv).await.unwrap().unwrap();
                assert_eq!(req, b"ping-bulk");
                write_frame(&mut send, b"pong-bulk").await.unwrap();
                send.finish().unwrap();
                let _ = send.stopped().await;
            }
        });

        let conn = phone
            .connect(desktop_id.public_key(), &[], &addrs)
            .await
            .unwrap();
        assert_eq!(conn.remote_device_id(), desktop_id.device_id());
        let reply = conn.bulk_exchange(b"ping-bulk").await.unwrap();
        assert_eq!(reply, b"pong-bulk");

        let metrics = conn.metrics();
        assert!(
            matches!(metrics.path_kind, PathKind::LanDirect | PathKind::P2pDirect),
            "expected direct local path, got {:?}",
            metrics.path_kind
        );

        accept_task.await.unwrap();
        phone.close().await;
        desktop.close().await;
    }
}
