//! Cursor local harness, CA trust, and self-test DTOs.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
