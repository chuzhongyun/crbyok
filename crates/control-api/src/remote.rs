//! Control API v2 DTOs for native mobile remote control.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HarnessClient;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteClientStatus {
    pub id: HarnessClient,
    pub supported: bool,
    pub enabled: bool,
    pub connected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemoteRelayMode {
    Auto,
    Custom,
    DirectOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteControlSettings {
    pub enabled: bool,
    pub lan_discovery: bool,
    pub device_name: String,
    pub relay_mode: RemoteRelayMode,
    pub custom_relay_url: String,
    pub direct_udp_port: u16,
    pub public_address: String,
    #[serde(default)]
    pub exposed_clients: Vec<HarnessClient>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemoteNotifyProvider {
    None,
    Bark,
    Ntfy,
    Webhook,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteNotifySettings {
    pub enabled: bool,
    pub provider: RemoteNotifyProvider,
    pub endpoint_url: String,
    pub notify_needs_input: bool,
    pub notify_turn_done: bool,
    #[serde(default)]
    pub device_endpoints: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub show_title: bool,
    pub has_secret: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteNotifySettingsInput {
    pub enabled: bool,
    pub provider: RemoteNotifyProvider,
    pub endpoint_url: String,
    pub notify_needs_input: bool,
    pub notify_turn_done: bool,
    #[serde(default)]
    pub device_endpoints: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub show_title: bool,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub clear_secret: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemotePathKind {
    LanDirect,
    P2pDirect,
    Relay,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteDeviceStatus {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub paired_at_ms: i64,
    pub last_seen_ms: Option<i64>,
    pub online: bool,
    pub away: bool,
    pub path_kind: Option<RemotePathKind>,
    pub rtt_ms: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemotePairingQr {
    pub uri: String,
    pub svg: String,
    pub expires_at_secs: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemotePendingPairing {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub safety_code: String,
    pub approval_required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteAuditEntry {
    pub timestamp_ms: i64,
    pub device_name: String,
    pub action: String,
    pub summary: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoteStatus {
    pub enabled: bool,
    pub running: bool,
    pub clients: Vec<RemoteClientStatus>,
    pub device_id: String,
    pub fingerprint: String,
    pub relays: Vec<String>,
    pub direct_addrs: Vec<String>,
    pub active_qr: Option<RemotePairingQr>,
    pub pending_pairing: Option<RemotePendingPairing>,
    pub devices: Vec<RemoteDeviceStatus>,
    #[serde(default)]
    pub audit_log: Vec<RemoteAuditEntry>,
    pub error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default, Debug)]
#[serde(deny_unknown_fields)]
pub struct WebGrant {
    /// Consent covers network address disclosure only to an authenticated browser.
    #[serde(default)]
    pub direct: bool,
    pub roots: std::collections::BTreeSet<String>,
    pub messages: bool,
    pub approvals: bool,
    pub review: bool,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebAccountStatus {
    pub origin: Option<String>,
    pub account: Option<String>,
    pub login: String,
    pub enabled: bool,
    pub gateway_online: bool,
    pub cursor_connected: bool,
    pub ready: bool,
    pub workspaces: Vec<String>,
    pub binding: Option<WebBindingView>,
    pub connections: Vec<WebConnectionView>,
    pub browser_requests: Vec<WebBrowserRequest>,
    pub browser_grants: Vec<WebConnectionView>,
    pub first_computer: bool,
    pub revocation_pending: bool,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebBindingView {
    pub id: String,
    pub label: String,
    pub policy_version: i64,
    pub grant: WebGrant,
    pub state: String,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebConnectionView {
    pub id: String,
    pub name: String,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebSettingsInput {
    pub enabled: bool,
    pub consent: bool,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebLoginStart {
    pub url: String,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebBindInput {
    pub label: String,
    pub grant: WebGrant,
    pub consent: bool,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebPolicyInput {
    pub binding_id: String,
    pub expected_version: i64,
    pub grant: WebGrant,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebConnectionInput {
    pub id: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebBrowserRequest {
    pub id: String,
    pub name: String,
    pub generation: u64,
    pub code: String,
    pub expires_ms: u64,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct WebBrowserDecision {
    pub id: String,
    pub generation: u64,
    pub code: String,
    pub approve: bool,
}
