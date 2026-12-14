//! Local client harness, CA trust, and self-test DTOs.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Supported client harnesses that consume configured providers and models.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum HarnessClient {
    Cursor,
    Codex,
    ClaudeCode,
}

impl HarnessClient {
    pub const ALL: [Self; 3] = [Self::Cursor, Self::Codex, Self::ClaudeCode];

    pub fn all() -> Vec<Self> {
        Self::ALL.to_vec()
    }

    /// Deduplicates and sorts clients in canonical display order.
    pub fn normalize(clients: &[Self]) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|candidate| clients.contains(candidate))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaState {
    Missing,
    Untrusted,
    Ready,
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationState {
    Disabled,
    Enabling,
    Enabled,
    Disabling,
    Degraded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CursorCompatibility {
    InRange,
    Older,
    Newer,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CursorHarnessStatus {
    pub platform: String,
    pub cursor_version: Option<String>,
    pub compatibility: CursorCompatibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility_min_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility_max_version: Option<String>,
    pub ca: CaState,
    pub configured_models: usize,
    pub enabled_models: usize,
    pub integration: IntegrationState,
    pub settings_applied: bool,
    pub auto_update_enabled: bool,
    pub proxy_url: Option<String>,
    pub ca_install_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_running: Option<bool>,
    #[serde(default)]
    pub public_tab_outage_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetCursorEnabledRequest {
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReinstallCursorCaRequest {
    #[serde(default)]
    pub regenerate: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CursorSelfTestInput {
    pub model_id: Option<String>,
    #[serde(default)]
    pub paid_model_test: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelfTestCheckStatus {
    Passed,
    Failed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CursorSelfTestCheck {
    pub layer: String,
    pub status: SelfTestCheckStatus,
    pub code: String,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CursorSelfTestReport {
    pub passed: bool,
    pub full_cursor_roundtrip: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    pub paid_model_test: bool,
    pub checks: Vec<CursorSelfTestCheck>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinuxCaTrustStatus {
    pub supported: bool,
    pub argv_path: Option<String>,
    pub authority_configured: bool,
    pub nss_available: bool,
    pub nss_trusted: bool,
    pub nss_note: Option<String>,
    pub system_trusted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientRuntimeKind {
    Cli,
    Desktop,
    Extension,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClientRuntimePresence {
    pub kind: ClientRuntimeKind,
    pub label: String,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HarnessConfigState {
    NotTakenOver,
    Applied,
    Conflict,
    PortMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetHarnessEnabledRequest {
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodexHarnessConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodexHarnessStatus {
    pub enabled: bool,
    pub config_state: HarnessConfigState,
    pub config_path: String,
    pub base_url: String,
    pub has_token: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_model_public_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_detail: Option<String>,
    pub runtimes: Vec<ClientRuntimePresence>,
    pub config: CodexHarnessConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeCodeHarnessConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opus_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sonnet_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haiku_model_id: Option<String>,
    #[serde(default = "default_skip_onboarding")]
    pub skip_onboarding: bool,
}

fn default_skip_onboarding() -> bool {
    true
}

impl Default for ClaudeCodeHarnessConfig {
    fn default() -> Self {
        Self {
            default_model_id: None,
            opus_model_id: None,
            sonnet_model_id: None,
            haiku_model_id: None,
            skip_onboarding: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeCodeHarnessStatus {
    pub enabled: bool,
    pub config_state: HarnessConfigState,
    pub config_path: String,
    pub onboarding_path: String,
    pub base_url: String,
    pub has_token: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_default_model_public_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_detail: Option<String>,
    pub runtimes: Vec<ClientRuntimePresence>,
    pub config: ClaudeCodeHarnessConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HarnessConnectivityResult {
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    pub duration_ms: u64,
    pub message: String,
}
