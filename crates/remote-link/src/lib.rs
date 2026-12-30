//! Native identity, pairing and iroh QUIC transport for CR BYOK.

pub mod framing;
pub mod identity;
pub mod iroh_node;
pub mod pairing;

pub use framing::{read_frame, write_frame, MAX_FRAME_BYTES};
pub use identity::{compute_safety_code, format_fingerprint, DeviceIdentity};
pub use iroh_node::{
    ConnectionMetrics, LinkConnection, LinkNode, LinkNodeConfig, PathKind, RelayModeConfig,
};
pub use pairing::{PairingPayload, PairingToken, PAIRING_TTL_SECS, PAIRING_URI_PREFIX};

/// ALPN negotiated during iroh TLS 1.3 / QUIC handshake.
pub const LINK_ALPN: &[u8] = b"crbyok/link/1";

/// Protocol version carried inside QR payloads and mDNS TXT records.
pub const LINK_PROTOCOL_VERSION: u32 = 2;

/// DNS-SD service type advertised on the local network.
pub const MDNS_SERVICE_TYPE: &str = "_crbyok._tcp.local.";

/// Default UDP port used when the desktop is configured in `DirectOnly` mode.
pub const DEFAULT_DIRECT_UDP_PORT: u16 = 47_200;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("invalid identity or key material: {0}")]
    Identity(String),
    #[error("invalid pairing payload: {0}")]
    Pairing(String),
    #[error("frame protocol error: {0}")]
    Framing(String),
    #[error("transport error: {0}")]
    Transport(String),
    #[error("protocol error ({code}): {message}")]
    Rpc { code: String, message: String },
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, LinkError>;
