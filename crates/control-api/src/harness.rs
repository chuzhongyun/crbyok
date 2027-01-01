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
    ClaudeDesktop,
}

impl HarnessClient {
    pub const ALL: [Self; 4] = [
        Self::Cursor,
        Self::Codex,
        Self::ClaudeCode,
        Self::ClaudeDesktop,
    ];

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MoltenRelayState {
    #[default]
    Disabled,
    PendingTakeover,
    Applied,
    Outdated,
    NativeSupported,
    NotInstalled,
    PermissionDenied,
    UnsupportedBundle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CursorAccountMode {
    Real,
    Virtual,
    #[default]
    SignedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchCursorAccountTarget {
    Real,
    Virtual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SwitchCursorAccountRequest {
    pub mode: SwitchCursorAccountTarget,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CursorOfficialModels {
    #[default]
    ShowAll,
    HideAuto,
    AutoOnly,
    HideAll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCursorOfficialModelsRequest {
    pub mode: CursorOfficialModels,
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
    pub official_models: CursorOfficialModels,
    pub http2_preferred: bool,
    pub http1_fallback: bool,
    pub last_agent_http_version: Option<String>,
    pub agent_busy: bool,
    #[serde(default)]
    pub molten_relay_enabled: bool,
    #[serde(default)]
    pub molten_relay_configured: bool,
    #[serde(default)]
    pub molten_relay_state: MoltenRelayState,
    pub proxy_url: Option<String>,
    pub ca_install_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_running: Option<bool>,
    /// An earlier Windows launch may still be using an expired proxy environment.
    #[serde(default)]
    pub proxy_restart_required: bool,
    #[serde(default)]
    pub public_tab_outage_count: u64,
    #[serde(default)]
    pub account_mode: CursorAccountMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_email: Option<String>,
    #[serde(default)]
    pub has_real_account_backup: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestartCursorRequest {
    /// Pass the active proxy and public CA to this Windows launch only.
    pub use_local_proxy: bool,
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
    ModelMissing,
    CatalogMissing,
    SyncFailed,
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeDesktopHarnessConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opus_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sonnet_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haiku_model_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeDesktopHarnessStatus {
    pub installed: bool,
    pub enabled: bool,
    pub config_state: HarnessConfigState,
    pub config_path: String,
    pub profile_path: String,
    pub base_url: String,
    pub has_token: bool,
    pub restart_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_default_model_public_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_detail: Option<String>,
    #[serde(default)]
    pub runtimes: Vec<ClientRuntimePresence>,
    pub config: ClaudeDesktopHarnessConfig,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ClaudeDesktopLocalizationLanguage {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "zh-TW")]
    ZhTw,
    #[serde(rename = "zh-HK")]
    ZhHk,
}

impl ClaudeDesktopLocalizationLanguage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::ZhTw => "zh-TW",
            Self::ZhHk => "zh-HK",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeDesktopLocalizationState {
    Unsupported,
    NotInstalled,
    NotApplied,
    Applied,
    Outdated,
    Running,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeDesktopLocalizationAction {
    Install,
    Restore,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeDesktopLocalizationPhase {
    Downloading,
    Extracting,
    Patching,
    Restoring,
    Verifying,
    Completed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeDesktopLocalizationJob {
    pub action: ClaudeDesktopLocalizationAction,
    pub phase: ClaudeDesktopLocalizationPhase,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<ClaudeDesktopLocalizationLanguage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub logs: Vec<String>,
    pub started_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeDesktopLocalizationStatus {
    pub state: ClaudeDesktopLocalizationState,
    pub supported: bool,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_language: Option<ClaudeDesktopLocalizationLanguage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_patch_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_app_version: Option<String>,
    pub has_backup: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_patch_version: Option<String>,
    pub source_repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<ClaudeDesktopLocalizationJob>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaudeDesktopLocalizationUpdate {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallClaudeDesktopLocalizationRequest {
    #[serde(default)]
    pub language: ClaudeDesktopLocalizationLanguage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_version: Option<String>,
    #[serde(default)]
    pub allow_take_ownership: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CursorCliHarnessStatus {
    pub enabled: bool,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<String>,
    pub config_state: HarnessConfigState,
    pub proxy_ready: bool,
    #[serde(default)]
    pub profile_paths: Vec<String>,
    pub env_file_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GrokCliHarnessStatus {
    pub enabled: bool,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<String>,
    pub config_state: HarnessConfigState,
    pub config_path: String,
    pub base_url: String,
    pub synced_models: usize,
    pub has_token: bool,
}
