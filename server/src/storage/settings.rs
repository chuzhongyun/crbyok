//! Persists application settings.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::{config::RunMode, Result};

use super::{now_ms, Store};

const PORT_SETTINGS_KEY: &str = "network_ports";
pub(crate) const PROXY_SETTINGS_KEY: &str = "outbound_proxy";
pub(crate) const EXTERNAL_API_SETTINGS_KEY: &str = "external_api";
pub const MIN_EXTERNAL_API_BODY_SIZE_MIB: u16 = 1;
pub const MAX_EXTERNAL_API_BODY_SIZE_MIB: u16 = 512;
pub const DEFAULT_EXTERNAL_API_BODY_SIZE_MIB: u16 = 64;
const TAB_SETTINGS_KEY: &str = "cursor_tab";
const INSTALLATION_ID_KEY: &str = "installation_id";
const DESKTOP_SETTINGS_KEY: &str = "desktop_lifecycle";
const CURSOR_ERROR_SETTINGS_KEY: &str = "cursor_error_settings";
const COMMIT_SETTINGS_KEY: &str = "commit_settings";
const REVIEW_SETTINGS_KEY: &str = "cursor_review_settings";
const CURSOR_TAKEOVER_ENABLED_KEY: &str = "cursor_takeover_enabled";
const CURSOR_OFFICIAL_MODELS_KEY: &str = "cursor_official_models";
const CURSOR_HTTP2_PREFERRED_KEY: &str = "cursor_http2_preferred";
const CURSOR_MOLTEN_RELAY_ENABLED_KEY: &str = "cursor_molten_relay_enabled";
const STORAGE_RETENTION_KEY: &str = "storage_retention";
const STORAGE_QUOTA_KEY: &str = "storage_quota";
const PLUGIN_REGISTRIES_KEY: &str = "plugin_registries";
const DEFAULT_HEADERS_KEY: &str = "default_headers";
const REDACTION_SETTINGS_KEY: &str = "redaction_settings";
const HARNESS_CODEX_SETTINGS_KEY: &str = "harness_codex";
const HARNESS_CLAUDE_CODE_SETTINGS_KEY: &str = "harness_claude_code";
const HARNESS_CLAUDE_DESKTOP_SETTINGS_KEY: &str = "harness_claude_desktop";
const HARNESS_CLAUDE_DESKTOP_L10N_SETTINGS_KEY: &str = "harness_claude_desktop_l10n";
const HARNESS_CURSOR_CLI_SETTINGS_KEY: &str = "harness_cursor_cli";
const HARNESS_GROK_CLI_SETTINGS_KEY: &str = "harness_grok_cli";
const DEFAULT_RETENTION_DAYS: u32 = 90;
const RUN_MODE_KEY: &str = "run_mode";

pub const DEFAULT_COMMUNITY_PLUGIN_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/magpie-community/plugins/main/registry.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RunModeSettings {
    pub run_mode: RunMode,
    pub active_run_mode: RunMode,
    pub restart_required: bool,
}

/// Embedded default system prompts for commit message generation.
pub const DEFAULT_COMMIT_PROMPT_ZH_CN: &str = include_str!("../../prompt/cursor/commit/zh-CN.md");
pub const DEFAULT_COMMIT_PROMPT_EN_US: &str = include_str!("../../prompt/cursor/commit/en-US.md");

/// Embedded default system prompt for local Cursor Agent Review.
pub const DEFAULT_AGENT_REVIEW_PROMPT: &str = r#"You are a senior code reviewer. Review the provided git diff for real defects: correctness bugs, security issues, resource leaks, race conditions, broken error handling, and violations of the surrounding code's contracts.

You work in rounds and reply with exactly one JSON object per round:
- To inspect the repository (read-only): {"action":"tool","tool":"read|grep|ls","path":"relative/path","pattern":"regex","glob":"*.rs"}
  Use it only when the diff and context files are not enough. Prefer read on files that appear in the diff.
- To finish: {"action":"final","summary":"one sentence summary","issues":[{"title":"short title","description":"what is wrong and why it matters","severity":"high|medium|low","category":"correctness|security|performance|reliability|other","confidence":0.0,"file":"relative path","start_line":1,"end_line":1}]}

Rules:
- Only report issues you can point at in the diff, the context files, or a tool result.
- Do not report style preferences, naming, formatting, or speculative concerns.
- Prefer a few high-confidence findings over many weak ones.
- Use an empty issues array when you find nothing. Do not wrap the JSON in markdown fences."#;

pub const MIN_AUTO_REVIEW_TIMEOUT_SECS: u16 = 5;
pub const DEFAULT_AUTO_REVIEW_TIMEOUT_SECS: u16 = 15;
pub const MAX_AUTO_REVIEW_TIMEOUT_SECS: u16 = 120;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentReviewMode {
    #[default]
    Official,
    Byok,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentReviewBudget {
    Compact,
    #[default]
    Standard,
    Deep,
}

impl AgentReviewBudget {
    pub const fn max_input_tokens(self) -> u64 {
        match self {
            Self::Compact => 64_000,
            Self::Standard => 128_000,
            Self::Deep => 256_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoReviewMode {
    #[default]
    Official,
    Byok,
    Manual,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ReviewSettings {
    #[serde(default)]
    pub agent_review_mode: AgentReviewMode,
    #[serde(default)]
    pub agent_review_model_id: String,
    #[serde(default)]
    pub agent_review_budget: AgentReviewBudget,
    #[serde(default)]
    pub agent_review_prompt: String,
    #[serde(default)]
    pub auto_review_mode: AutoReviewMode,
    #[serde(default)]
    pub auto_review_model_id: String,
    #[serde(default = "default_auto_review_timeout_secs")]
    pub auto_review_timeout_secs: u16,
    #[serde(default = "default_true_flag")]
    pub auto_review_retry_once: bool,
    #[serde(default)]
    pub auto_review_fallback_enabled: bool,
    #[serde(default)]
    pub auto_review_fallback_model_id: String,
}

fn default_auto_review_timeout_secs() -> u16 {
    DEFAULT_AUTO_REVIEW_TIMEOUT_SECS
}

impl Default for ReviewSettings {
    fn default() -> Self {
        Self {
            agent_review_mode: AgentReviewMode::Official,
            agent_review_model_id: String::new(),
            agent_review_budget: AgentReviewBudget::Standard,
            agent_review_prompt: String::new(),
            auto_review_mode: AutoReviewMode::Official,
            auto_review_model_id: String::new(),
            auto_review_timeout_secs: DEFAULT_AUTO_REVIEW_TIMEOUT_SECS,
            auto_review_retry_once: true,
            auto_review_fallback_enabled: false,
            auto_review_fallback_model_id: String::new(),
        }
    }
}

impl ReviewSettings {
    pub fn effective_agent_review_prompt(&self) -> &str {
        let trimmed = self.agent_review_prompt.trim();
        if trimmed.is_empty() {
            DEFAULT_AGENT_REVIEW_PROMPT
        } else {
            trimmed
        }
    }
}

pub const PUBLIC_TAB_SERVICE_URLS: [&str; 3] = [
    "https://cr-tab.cznova.com",
    "https://tab.1i.ccwu.cc",
    "https://tab.caped-bulky-8o.workers.dev",
];

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct CodexHarnessSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub default_model_id: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
}

fn default_true_flag() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ClaudeCodeHarnessSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub default_model_id: Option<String>,
    #[serde(default)]
    pub opus_model_id: Option<String>,
    #[serde(default)]
    pub sonnet_model_id: Option<String>,
    #[serde(default)]
    pub haiku_model_id: Option<String>,
    #[serde(default = "default_true_flag")]
    pub skip_onboarding: bool,
}

impl Default for ClaudeCodeHarnessSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            default_model_id: None,
            opus_model_id: None,
            sonnet_model_id: None,
            haiku_model_id: None,
            skip_onboarding: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct ClaudeDesktopHarnessSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub default_model_id: Option<String>,
    #[serde(default)]
    pub opus_model_id: Option<String>,
    #[serde(default)]
    pub sonnet_model_id: Option<String>,
    #[serde(default)]
    pub haiku_model_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct ClaudeDesktopLocalizationSettings {
    #[serde(default)]
    pub applied_language: Option<control_api::ClaudeDesktopLocalizationLanguage>,
    #[serde(default)]
    pub applied_patch_version: Option<String>,
    #[serde(default)]
    pub applied_app_version: Option<String>,
    #[serde(default)]
    pub cached_patch_version: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct CursorCliHarnessSettings {
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct GrokCliHarnessSettings {
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct PortSettings {
    pub proxy_port: u16,
    pub service_port: u16,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ExternalApiSettings {
    pub enabled: bool,
    #[serde(default = "default_external_api_body_size_mib")]
    pub max_body_size_mib: u16,
    /// Only ever populated when reading back an older row. Never serialized to
    /// `service_settings`; see [`ExternalApiSettingsInput`].
    #[serde(default, skip_serializing)]
    pub api_key: String,
}

fn default_external_api_body_size_mib() -> u16 {
    DEFAULT_EXTERNAL_API_BODY_SIZE_MIB
}

impl Default for ExternalApiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            api_key: String::new(),
        }
    }
}

/// Write shape for the external API settings, matching the secret mutation
/// convention: `None` keeps the stored key, a value replaces it, and an empty
/// value removes it only when `clear_credential` is set.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ExternalApiSettingsInput {
    pub enabled: bool,
    pub max_body_size_mib: u16,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_credential: bool,
}

/// Read shape exposed by the control API: no secret value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ExternalApiStatus {
    pub enabled: bool,
    pub has_secret: bool,
    pub max_body_size_mib: u16,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    Default,
    Custom,
}

impl ProxyMode {
    pub fn is_custom(self) -> bool {
        self == Self::Custom
    }
}

/// Selects which provider types receive global default headers.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultHeadersProviderScope {
    /// Only custom HTTP providers receive the defaults.
    #[default]
    CustomOnly,
    /// Only plugin providers receive the defaults.
    PluginOnly,
    /// Both custom HTTP and plugin providers receive the defaults.
    All,
    /// No provider receives the defaults.
    None,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct DefaultHeadersSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Defaults to custom HTTP providers.
    #[serde(default)]
    pub provider_scope: DefaultHeadersProviderScope,
}

impl DefaultHeadersSettings {
    fn has_headers(&self) -> bool {
        self.enabled && !self.headers.is_empty()
    }

    /// Whether custom HTTP providers receive global defaults.
    pub fn applies_to_custom_provider(&self) -> bool {
        self.has_headers()
            && matches!(
                self.provider_scope,
                DefaultHeadersProviderScope::CustomOnly | DefaultHeadersProviderScope::All
            )
    }

    /// Whether plugin providers receive global defaults.
    pub fn applies_to_plugin(&self) -> bool {
        self.has_headers()
            && matches!(
                self.provider_scope,
                DefaultHeadersProviderScope::PluginOnly | DefaultHeadersProviderScope::All
            )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabMode {
    Public,
    #[default]
    Direct,
    Custom,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct TabSettings {
    pub mode: TabMode,
    pub address: String,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum PluginUpdateCheckInterval {
    #[serde(rename = "manual")]
    Manual,
    #[serde(rename = "1h")]
    Every1Hour,
    #[default]
    #[serde(rename = "6h")]
    Every6Hours,
    #[serde(rename = "12h")]
    Every12Hours,
    #[serde(rename = "24h")]
    Every24Hours,
    #[serde(rename = "168h")]
    Every7Days,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRegistrySettings {
    #[serde(default)]
    pub custom_registry_urls: Vec<String>,
    #[serde(default = "default_true")]
    pub community_enabled: bool,
    #[serde(default = "default_community_plugin_registry_url")]
    pub community_registry_url: String,
    #[serde(default)]
    pub update_check_interval: PluginUpdateCheckInterval,
}

fn default_community_plugin_registry_url() -> String {
    DEFAULT_COMMUNITY_PLUGIN_REGISTRY_URL.to_owned()
}

impl Default for PluginRegistrySettings {
    fn default() -> Self {
        Self {
            custom_registry_urls: Vec::new(),
            community_enabled: true,
            community_registry_url: default_community_plugin_registry_url(),
            update_check_interval: PluginUpdateCheckInterval::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DockIconMode {
    #[default]
    Always,
    HideWhenClosed,
    Never,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct DesktopSettings {
    #[serde(default)]
    pub silent_start: bool,
    #[serde(default)]
    pub dock_icon_mode: DockIconMode,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum InterfaceLocale {
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[default]
    #[serde(rename = "en-US")]
    EnUs,
    #[serde(rename = "pt-BR")]
    PtBr,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct CursorErrorSettings {
    #[serde(default = "default_true")]
    pub localize_enabled: bool,
    #[serde(default)]
    pub interface_locale: InterfaceLocale,
}

impl Default for CursorErrorSettings {
    fn default() -> Self {
        Self {
            localize_enabled: true,
            interface_locale: InterfaceLocale::EnUs,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorErrorSettingsInput {
    pub localize_enabled: Option<bool>,
    pub interface_locale: Option<InterfaceLocale>,
}

fn default_true() -> bool {
    true
}

fn validate_registry_url(raw: &str, label: &str) -> Result<()> {
    let parsed = url::Url::parse(raw)
        .map_err(|error| crate::Error::Config(format!("invalid {label}: {error}")))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| crate::Error::Config(format!("{label} must include a host")))?;
    let is_loopback = matches!(host, "localhost" | "127.0.0.1" | "::1");
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && is_loopback) {
        return Err(crate::Error::Config(format!(
            "{label} must use https (or http for localhost)"
        )));
    }
    Ok(())
}

/// How long inactive Conversation history is kept before it is pruned.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct StorageRetention {
    /// Off unless the user turned it on, so history is never deleted silently.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
    #[serde(default)]
    pub explicitly_confirmed: bool,
}

impl Default for StorageRetention {
    fn default() -> Self {
        Self {
            enabled: false,
            retention_days: DEFAULT_RETENTION_DAYS,
            explicitly_confirmed: false,
        }
    }
}

impl StorageRetention {
    /// Cutoff in epoch milliseconds; Conversations older than this may be
    /// pruned. A zero day count keeps everything, which the guard treats as
    /// "never expired".
    pub fn cutoff_ms(&self, now_ms: i64) -> Option<i64> {
        if !self.enabled || self.retention_days == 0 {
            return None;
        }
        let retention_ms = i64::from(self.retention_days) * 24 * 60 * 60 * 1000;
        Some(now_ms - retention_ms)
    }
}

fn default_retention_days() -> u32 {
    DEFAULT_RETENTION_DAYS
}

/// How large the runtime footprint may grow before disposable data is evicted.
///
/// `limit_bytes` is `None` until the user confirms the first-launch suggestion;
/// the suggestion is enforced in the meantime so a fresh install is never
/// unbounded.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct StorageQuota {
    pub limit_bytes: Option<i64>,
}

/// How close the runtime footprint is to the configured limit.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaLevel {
    /// Below the 80% low watermark.
    Normal,
    /// At or above the low watermark; the normal TTL pass is enough.
    Elevated,
    /// At or above the 90% high watermark; unreferenced objects are evicted
    /// whatever their age.
    High,
    /// At or over the limit, or free space is below the protected reserve.
    Critical,
}

impl QuotaLevel {
    /// Ordering used by the enforcement pass, which acts at `High` and above.
    fn rank(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Elevated => 1,
            Self::High => 2,
            Self::Critical => 3,
        }
    }
}

impl PartialOrd for QuotaLevel {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QuotaLevel {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl TabSettings {
    pub fn service_urls(&self) -> Vec<&str> {
        match self.mode {
            TabMode::Public => PUBLIC_TAB_SERVICE_URLS.to_vec(),
            TabMode::Direct => Vec::new(),
            TabMode::Custom => vec![self.address.as_str()],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum CommitPromptLocale {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en-US")]
    EnUs,
}

impl CommitPromptLocale {
    pub fn from_interface_language(value: &str) -> Self {
        if value.eq_ignore_ascii_case("zh-CN") {
            Self::ZhCn
        } else {
            Self::EnUs
        }
    }

    pub fn default_prompt(self) -> &'static str {
        match self {
            Self::ZhCn => DEFAULT_COMMIT_PROMPT_ZH_CN.trim(),
            Self::EnUs => DEFAULT_COMMIT_PROMPT_EN_US.trim(),
        }
    }
}

impl<'de> Deserialize<'de> for CommitPromptLocale {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(Self::from_interface_language(&value))
    }
}

/// User preferences for Git commit message generation.
///
/// Empty `model_id` means 直连: forward the original Cursor RPC unchanged.
/// A non-empty value is the stable identifier of a configured built-in or
/// plugin model, and the request is generated locally through that model.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct CommitSettings {
    #[serde(default)]
    pub model_id: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub prompt_locale: CommitPromptLocale,
}

impl CommitSettings {
    pub fn is_direct(&self) -> bool {
        self.model_id.trim().is_empty()
    }

    pub fn effective_prompt(&self) -> &str {
        let trimmed = self.prompt.trim();
        if trimmed.is_empty() {
            self.prompt_locale.default_prompt()
        } else {
            trimmed
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct ProxySettingsInput {
    pub mode: ProxyMode,
    pub address: String,
    pub auth_enabled: bool,
    pub username: String,
    pub password: Option<String>,
    #[serde(default)]
    pub clear_password: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ProxySettings {
    pub mode: ProxyMode,
    pub address: String,
    pub auth_enabled: bool,
    pub username: String,
    pub has_password: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct ProxySettingsSecret {
    pub mode: ProxyMode,
    pub address: String,
    pub auth_enabled: bool,
    pub username: String,
    pub password: String,
}

/// Reads the persisted outbound proxy row, falling back to "no proxy" when it
/// no longer parses.
///
/// `mode` is a closed enum whose stored wire value has already changed once, so
/// a row written by an older build can be unreadable by this one. Propagating
/// that error would be unrecoverable rather than merely noisy: every outbound
/// client is built from this value, and `set_proxy_settings` reads the row
/// before it writes, so the settings page could neither load nor replace the
/// row that broke it.
fn read_proxy_settings(value: &str) -> ProxySettingsSecret {
    serde_json::from_str(value).unwrap_or_else(|error| {
        tracing::warn!(%error, "ignoring unreadable outbound proxy settings");
        ProxySettingsSecret::default()
    })
}

impl Store {
    pub(super) async fn saved_run_mode(pool: &sqlx::SqlitePool) -> Result<RunMode> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(RUN_MODE_KEY)
        .fetch_optional(pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(RunMode::default()))
    }

    pub async fn run_mode_settings(&self) -> Result<RunModeSettings> {
        let run_mode = Self::saved_run_mode(&self.configuration_pool).await?;
        let active_run_mode = self.run_mode();
        Ok(RunModeSettings {
            run_mode,
            active_run_mode,
            restart_required: run_mode != active_run_mode,
        })
    }

    pub async fn set_run_mode(&self, run_mode: RunMode) -> Result<RunModeSettings> {
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(RUN_MODE_KEY)
        .bind(serde_json::to_string(&run_mode)?)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        self.run_mode_settings().await
    }

    /// Reads the external API switch and its key.
    ///
    /// The switch lives in `service_settings`; the key lives in the credential
    /// store. Callers that only need to *show* the setting should use
    /// [`Self::external_api_status`] instead, which never returns the key.
    pub async fn external_api_settings(&self) -> Result<ExternalApiSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(EXTERNAL_API_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        let mut settings = match value.as_deref() {
            Some(value) => serde_json::from_str::<ExternalApiSettings>(value)?,
            None => ExternalApiSettings::default(),
        };
        // Older rows kept the key in this JSON blob. It is no longer written
        // there, and the startup job clears it; until then, read it back so the
        // API keeps working.
        let stored = !settings.api_key.is_empty();
        if !stored {
            settings.api_key = crate::secrets::get_blocking(
                self.secrets(),
                crate::secrets::EXTERNAL_API_KEY_ACCOUNT.to_owned(),
            )
            .await?
            .unwrap_or_default();
        }
        Ok(settings)
    }

    /// The external API switch plus whether a key is stored, with no secret.
    pub async fn external_api_status(&self) -> Result<ExternalApiStatus> {
        let settings = self.external_api_settings().await?;
        Ok(ExternalApiStatus {
            enabled: settings.enabled,
            has_secret: !settings.api_key.is_empty(),
            max_body_size_mib: settings.max_body_size_mib,
        })
    }

    /// The stored external API key itself.
    ///
    /// Only diagnostics uses this, to scrub the value out of exported logs; it
    /// must never reach the control API.
    pub async fn external_api_key(&self) -> Result<String> {
        Ok(self.external_api_settings().await?.api_key)
    }

    pub async fn set_external_api_settings(
        &self,
        input: ExternalApiSettingsInput,
    ) -> Result<ExternalApiStatus> {
        let api_key = input.api_key.as_deref().map(str::trim).unwrap_or_default();
        if !(MIN_EXTERNAL_API_BODY_SIZE_MIB..=MAX_EXTERNAL_API_BODY_SIZE_MIB)
            .contains(&input.max_body_size_mib)
        {
            return Err(crate::Error::Config(format!(
                "external API body size must be between {MIN_EXTERNAL_API_BODY_SIZE_MIB} and {MAX_EXTERNAL_API_BODY_SIZE_MIB} MiB"
            )));
        }
        let clearing = input.clear_credential;
        let saved_key = self.external_api_settings().await?.api_key;

        let has_secret = if !api_key.is_empty() {
            crate::secrets::set_blocking(
                self.secrets(),
                crate::secrets::EXTERNAL_API_KEY_ACCOUNT.to_owned(),
                api_key.to_owned(),
            )
            .await?;
            true
        } else if clearing {
            crate::secrets::delete_blocking(
                self.secrets(),
                crate::secrets::EXTERNAL_API_KEY_ACCOUNT.to_owned(),
            )
            .await?;
            false
        } else {
            !saved_key.is_empty()
        };

        if input.enabled && !has_secret {
            return Err(crate::Error::Config(
                "external API key is required when enabled".into(),
            ));
        }

        // The persisted blob carries only the switch; the key never enters it.
        let settings = ExternalApiSettings {
            enabled: input.enabled,
            max_body_size_mib: input.max_body_size_mib,
            api_key: String::new(),
        };
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(EXTERNAL_API_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(ExternalApiStatus {
            enabled: settings.enabled,
            has_secret,
            max_body_size_mib: settings.max_body_size_mib,
        })
    }

    async fn cursor_preference<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(key)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    async fn set_cursor_preference(&self, key: &str, value: impl Serialize) -> Result<()> {
        let value_json = serde_json::to_string(&value)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(key)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn cursor_takeover_enabled(&self) -> Result<bool> {
        Ok(self
            .cursor_preference(CURSOR_TAKEOVER_ENABLED_KEY)
            .await?
            .unwrap_or(true))
    }

    pub(crate) async fn set_cursor_takeover_enabled(&self, enabled: bool) -> Result<()> {
        self.set_cursor_preference(CURSOR_TAKEOVER_ENABLED_KEY, enabled)
            .await
    }

    pub(crate) async fn cursor_official_models(&self) -> Result<control_api::CursorOfficialModels> {
        Ok(self
            .cursor_preference::<control_api::CursorOfficialModels>(CURSOR_OFFICIAL_MODELS_KEY)
            .await?
            .unwrap_or_default())
    }

    pub(crate) async fn set_cursor_official_models(
        &self,
        mode: control_api::CursorOfficialModels,
    ) -> Result<()> {
        self.set_cursor_preference(CURSOR_OFFICIAL_MODELS_KEY, mode)
            .await
    }

    pub(crate) async fn cursor_http2_preferred(&self) -> Result<bool> {
        Ok(self
            .cursor_preference(CURSOR_HTTP2_PREFERRED_KEY)
            .await?
            .unwrap_or(true))
    }

    pub(crate) async fn set_cursor_http2_preferred(&self, enabled: bool) -> Result<()> {
        self.set_cursor_preference(CURSOR_HTTP2_PREFERRED_KEY, enabled)
            .await
    }

    /// Returns `None` when the user has not explicitly configured the opt-in
    /// Molten SSH/WSL relay patch yet (defaults to disabled, triggers UI hint).
    pub(crate) async fn cursor_molten_relay_preference(&self) -> Result<Option<bool>> {
        self.cursor_preference(CURSOR_MOLTEN_RELAY_ENABLED_KEY)
            .await
    }

    pub(crate) async fn set_cursor_molten_relay_enabled(&self, enabled: bool) -> Result<()> {
        self.set_cursor_preference(CURSOR_MOLTEN_RELAY_ENABLED_KEY, enabled)
            .await
    }

    pub(crate) async fn installation_id(&self) -> Result<String> {
        let generated = uuid::Uuid::new_v4().to_string();
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO NOTHING",
        )
        .bind(INSTALLATION_ID_KEY)
        .bind(serde_json::to_string(&generated)?)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(INSTALLATION_ID_KEY)
        .fetch_one(&self.configuration_pool)
        .await?;
        let installation_id = serde_json::from_str::<String>(&value)?;
        uuid::Uuid::parse_str(&installation_id).map_err(|error| {
            crate::Error::Store(format!("invalid persisted installation ID: {error}"))
        })?;
        Ok(installation_id)
    }

    pub(crate) async fn proxy_settings_secret(&self) -> Result<ProxySettingsSecret> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(PROXY_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        let mut settings = value
            .as_deref()
            .map_or_else(ProxySettingsSecret::default, read_proxy_settings);
        // The password lives in the credential store; an older row may still
        // carry it inline, in which case that copy wins until the startup job
        // moves it over.
        if settings.password.is_empty() {
            settings.password = crate::secrets::get_blocking(
                self.secrets(),
                crate::secrets::PROXY_PASSWORD_ACCOUNT.to_owned(),
            )
            .await?
            .unwrap_or_default();
        }
        Ok(settings)
    }

    pub async fn proxy_settings(&self) -> Result<ProxySettings> {
        let settings = self.proxy_settings_secret().await?;
        Ok(ProxySettings {
            mode: settings.mode,
            address: settings.address,
            auth_enabled: settings.auth_enabled,
            username: settings.username,
            has_password: !settings.password.is_empty(),
        })
    }

    pub async fn set_proxy_settings(&self, input: ProxySettingsInput) -> Result<ProxySettings> {
        let existing = self.proxy_settings_secret().await?;
        let address = input.address.trim().to_owned();
        if input.mode.is_custom() {
            let parsed = url::Url::parse(&address)
                .map_err(|error| crate::Error::Config(format!("invalid proxy address: {error}")))?;
            if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h") {
                return Err(crate::Error::Config(
                    "proxy address must use http, https, socks5, or socks5h".into(),
                ));
            }
            reqwest::Proxy::all(&address)?;
        }
        let password = if !input.auth_enabled || input.clear_password {
            String::new()
        } else {
            input
                .password
                .filter(|password| !password.is_empty())
                .unwrap_or(existing.password)
        };
        if password.is_empty() {
            crate::secrets::delete_blocking(
                self.secrets(),
                crate::secrets::PROXY_PASSWORD_ACCOUNT.to_owned(),
            )
            .await?;
        } else {
            crate::secrets::set_blocking(
                self.secrets(),
                crate::secrets::PROXY_PASSWORD_ACCOUNT.to_owned(),
                password.clone(),
            )
            .await?;
        }
        // The persisted row never carries the password.
        let settings = ProxySettingsSecret {
            mode: input.mode,
            address,
            auth_enabled: input.auth_enabled,
            username: input.username.trim().to_owned(),
            password: String::new(),
        };
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(PROXY_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        self.proxy_settings().await
    }

    pub async fn tab_settings(&self) -> Result<TabSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(TAB_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(TabSettings::default()))
    }

    pub async fn set_tab_settings(&self, mut settings: TabSettings) -> Result<TabSettings> {
        settings.address = settings.address.trim().trim_end_matches('/').to_owned();
        if settings.mode == TabMode::Custom {
            let parsed = url::Url::parse(&settings.address).map_err(|error| {
                crate::Error::Config(format!("invalid TAB service address: {error}"))
            })?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(crate::Error::Config(
                    "TAB service address must use http or https".into(),
                ));
            }
            if parsed.host_str().is_none()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
            {
                return Err(crate::Error::Config(
                    "TAB service address must be a base URL without a query or fragment".into(),
                ));
            }
        }
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(TAB_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn redaction_settings(&self) -> Result<crate::redaction::RedactionSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(REDACTION_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(crate::redaction::RedactionSettings::default()))
    }

    pub async fn set_redaction_settings(
        &self,
        input: crate::redaction::RedactionSettings,
    ) -> Result<crate::redaction::RedactionSettings> {
        let normalized = input.validated()?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(REDACTION_SETTINGS_KEY)
        .bind(serde_json::to_string(&normalized)?)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(normalized)
    }

    pub async fn default_headers_settings(&self) -> Result<DefaultHeadersSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(DEFAULT_HEADERS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(DefaultHeadersSettings::default()))
    }

    pub async fn set_default_headers_settings(
        &self,
        input: DefaultHeadersSettings,
    ) -> Result<DefaultHeadersSettings> {
        let mut headers = BTreeMap::new();
        for (raw_name, value) in input.headers {
            let name = raw_name.trim();
            if name.is_empty() {
                return Err(crate::Error::Config(
                    "default header name cannot be empty".into(),
                ));
            }
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|error| {
                crate::Error::Config(format!("invalid default header name '{name}': {error}"))
            })?;
            reqwest::header::HeaderValue::from_str(&value).map_err(|error| {
                crate::Error::Config(format!(
                    "invalid default header value for '{name}': {error}"
                ))
            })?;
            headers.insert(name.to_owned(), value);
        }
        let settings = DefaultHeadersSettings {
            enabled: input.enabled,
            headers,
            provider_scope: input.provider_scope,
        };
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(DEFAULT_HEADERS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn codex_harness_settings(&self) -> Result<CodexHarnessSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(HARNESS_CODEX_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(CodexHarnessSettings::default()))
    }

    pub async fn set_codex_harness_settings(
        &self,
        mut settings: CodexHarnessSettings,
    ) -> Result<CodexHarnessSettings> {
        settings.default_model_id = normalize_optional_string(settings.default_model_id);
        settings.reasoning_effort = normalize_reasoning_effort(settings.reasoning_effort)?;
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(HARNESS_CODEX_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn claude_code_harness_settings(&self) -> Result<ClaudeCodeHarnessSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(HARNESS_CLAUDE_CODE_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(ClaudeCodeHarnessSettings::default()))
    }

    pub async fn set_claude_code_harness_settings(
        &self,
        mut settings: ClaudeCodeHarnessSettings,
    ) -> Result<ClaudeCodeHarnessSettings> {
        settings.default_model_id = normalize_optional_string(settings.default_model_id);
        settings.opus_model_id = normalize_optional_string(settings.opus_model_id);
        settings.sonnet_model_id = normalize_optional_string(settings.sonnet_model_id);
        settings.haiku_model_id = normalize_optional_string(settings.haiku_model_id);
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(HARNESS_CLAUDE_CODE_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn claude_desktop_harness_settings(&self) -> Result<ClaudeDesktopHarnessSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(HARNESS_CLAUDE_DESKTOP_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(ClaudeDesktopHarnessSettings::default()))
    }

    pub async fn set_claude_desktop_harness_settings(
        &self,
        mut settings: ClaudeDesktopHarnessSettings,
    ) -> Result<ClaudeDesktopHarnessSettings> {
        settings.default_model_id = normalize_optional_string(settings.default_model_id);
        settings.opus_model_id = normalize_optional_string(settings.opus_model_id);
        settings.sonnet_model_id = normalize_optional_string(settings.sonnet_model_id);
        settings.haiku_model_id = normalize_optional_string(settings.haiku_model_id);
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(HARNESS_CLAUDE_DESKTOP_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn claude_desktop_l10n_settings(&self) -> Result<ClaudeDesktopLocalizationSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(HARNESS_CLAUDE_DESKTOP_L10N_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(ClaudeDesktopLocalizationSettings::default()))
    }

    pub async fn set_claude_desktop_l10n_settings(
        &self,
        settings: ClaudeDesktopLocalizationSettings,
    ) -> Result<ClaudeDesktopLocalizationSettings> {
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(HARNESS_CLAUDE_DESKTOP_L10N_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn cursor_cli_harness_settings(&self) -> Result<CursorCliHarnessSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(HARNESS_CURSOR_CLI_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(CursorCliHarnessSettings::default()))
    }

    pub async fn set_cursor_cli_harness_settings(
        &self,
        settings: CursorCliHarnessSettings,
    ) -> Result<CursorCliHarnessSettings> {
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(HARNESS_CURSOR_CLI_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn grok_cli_harness_settings(&self) -> Result<GrokCliHarnessSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(HARNESS_GROK_CLI_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(GrokCliHarnessSettings::default()))
    }

    pub async fn set_grok_cli_harness_settings(
        &self,
        settings: GrokCliHarnessSettings,
    ) -> Result<GrokCliHarnessSettings> {
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(HARNESS_GROK_CLI_SETTINGS_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn harness_token(&self, harness_id: &str) -> Result<Option<String>> {
        let token = crate::secrets::get_blocking(
            self.secrets(),
            crate::secrets::harness_token_account(harness_id),
        )
        .await?;
        Ok(token.filter(|value| !value.trim().is_empty()))
    }

    pub async fn ensure_harness_token(&self, harness_id: &str) -> Result<String> {
        if let Some(existing) = self.harness_token(harness_id).await? {
            return Ok(existing);
        }
        let token = format!(
            "crbyok-{}-{}{}",
            harness_id,
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        crate::secrets::set_blocking(
            self.secrets(),
            crate::secrets::harness_token_account(harness_id),
            token.clone(),
        )
        .await?;
        Ok(token)
    }

    pub async fn plugin_registry_settings(&self) -> Result<PluginRegistrySettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(PLUGIN_REGISTRIES_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(PluginRegistrySettings::default()))
    }

    pub async fn set_plugin_registry_settings(
        &self,
        input: PluginRegistrySettings,
    ) -> Result<PluginRegistrySettings> {
        let mut custom_registry_urls = Vec::new();
        for raw in input.custom_registry_urls {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            validate_registry_url(trimmed, "custom plugin registry URL")?;
            if !custom_registry_urls
                .iter()
                .any(|existing| existing == trimmed)
            {
                custom_registry_urls.push(trimmed.to_owned());
            }
        }
        let community_registry_url = input.community_registry_url.trim().to_owned();
        if !community_registry_url.is_empty() {
            validate_registry_url(&community_registry_url, "community plugin registry URL")?;
        }
        let settings = PluginRegistrySettings {
            custom_registry_urls,
            community_enabled: input.community_enabled,
            community_registry_url: if community_registry_url.is_empty() {
                default_community_plugin_registry_url()
            } else {
                community_registry_url
            },
            update_check_interval: input.update_check_interval,
        };
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(PLUGIN_REGISTRIES_KEY)
            .bind(value_json)
            .bind(now_ms())
            .execute(&self.configuration_pool)
            .await?;
        Ok(settings)
    }

    pub async fn port_settings(&self) -> Result<PortSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(PORT_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(PortSettings::default()))
    }

    pub async fn set_port_settings(&self, settings: PortSettings) -> Result<()> {
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(PORT_SETTINGS_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(())
    }

    pub async fn set_service_port(&self, port: u16) -> Result<()> {
        let mut settings = self.port_settings().await?;
        settings.service_port = port;
        self.set_port_settings(settings).await
    }

    pub async fn set_proxy_port(&self, port: u16) -> Result<()> {
        let mut settings = self.port_settings().await?;
        settings.proxy_port = port;
        self.set_port_settings(settings).await
    }

    pub async fn desktop_settings(&self) -> Result<DesktopSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(DESKTOP_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(DesktopSettings::default()))
    }

    async fn update_desktop_settings(
        &self,
        update: impl FnOnce(&mut DesktopSettings),
    ) -> Result<DesktopSettings> {
        // Keep the read-modify-write under the shared settings write coordinator.
        // The HTTP route and native Dock command own different fields, so neither
        // can restore a stale copy of the other field.
        let _write = self.writes.lock().await;
        let mut settings = self.desktop_settings().await?;
        update(&mut settings);
        let value_json = serde_json::to_string(&settings)?;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(DESKTOP_SETTINGS_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(settings)
    }

    pub async fn set_silent_start(&self, silent_start: bool) -> Result<DesktopSettings> {
        self.update_desktop_settings(|settings| settings.silent_start = silent_start)
            .await
    }

    pub async fn set_dock_icon_mode(
        &self,
        dock_icon_mode: DockIconMode,
    ) -> Result<DesktopSettings> {
        self.update_desktop_settings(|settings| settings.dock_icon_mode = dock_icon_mode)
            .await
    }

    pub async fn cursor_error_settings(&self) -> Result<CursorErrorSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(CURSOR_ERROR_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        let Some(value) = value else {
            return Ok(CursorErrorSettings::default());
        };
        match serde_json::from_str::<CursorErrorSettings>(&value) {
            Ok(settings) => Ok(settings),
            Err(error) => {
                tracing::warn!(%error, "ignoring unreadable cursor error settings row");
                Ok(CursorErrorSettings::default())
            }
        }
    }

    pub async fn update_cursor_error_settings(
        &self,
        input: CursorErrorSettingsInput,
    ) -> Result<CursorErrorSettings> {
        let _write = self.writes.lock().await;
        let mut settings = self.cursor_error_settings().await?;
        if let Some(localize_enabled) = input.localize_enabled {
            settings.localize_enabled = localize_enabled;
        }
        if let Some(interface_locale) = input.interface_locale {
            settings.interface_locale = interface_locale;
        }
        let value_json = serde_json::to_string(&settings)?;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(CURSOR_ERROR_SETTINGS_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(settings)
    }

    pub async fn storage_retention(&self) -> Result<StorageRetention> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(STORAGE_RETENTION_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        let mut settings = value
            .map(|value| {
                serde_json::from_str::<StorageRetention>(&value).map_err(crate::Error::from)
            })
            .unwrap_or_else(|| Ok(StorageRetention::default()))?;
        if !settings.explicitly_confirmed {
            settings.enabled = false;
        }
        Ok(settings)
    }

    pub async fn set_storage_retention(
        &self,
        mut settings: StorageRetention,
    ) -> Result<StorageRetention> {
        settings.enabled &= settings.explicitly_confirmed;
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(STORAGE_RETENTION_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(settings)
    }

    pub async fn storage_quota(&self) -> Result<StorageQuota> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(STORAGE_QUOTA_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(StorageQuota::default()))
    }

    pub async fn set_storage_quota(&self, quota: StorageQuota) -> Result<StorageQuota> {
        let quota = super::retention::validate_quota(quota)?;
        let value_json = serde_json::to_string(&quota)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(STORAGE_QUOTA_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        self.quota_signals.changed.notify_one();
        Ok(quota)
    }

    pub(crate) async fn image_settings(&self) -> Result<control_api::ImageGenerationSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = 'image_generation'",
        )
        .fetch_optional(&self.configuration_pool)
        .await?;
        Ok(value
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default())
    }

    #[cfg(test)]
    pub(crate) async fn set_image_settings(
        &self,
        settings: &control_api::ImageGenerationSettings,
    ) -> Result<()> {
        self.save_image_settings(settings, &[]).await
    }

    pub(crate) async fn save_image_settings(
        &self,
        settings: &control_api::ImageGenerationSettings,
        plugins: &[crate::plugin::PluginModelDescriptor],
    ) -> Result<()> {
        use control_api::ImageGenerationMode::*;
        let _write = self.writes.lock().await;
        let valid = match (settings.mode, settings.model_hash.as_deref()) {
            (Off, None) => true,
            (Ask, None) => !plugins.is_empty() || !self.image_models().await?.is_empty(),
            (Fixed, Some(id)) => {
                plugins.iter().any(|m| m.id == id)
                    || self.image_models().await?.iter().any(|m| m.id == id)
            }
            _ => false,
        };
        if !valid {
            return Err(crate::Error::Config(
                "Invalid or unavailable image model".into(),
            ));
        }
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES ('image_generation', ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
          .bind(serde_json::to_string(settings)?).bind(now_ms()).execute(&self.configuration_pool).await?;
        Ok(())
    }

    pub async fn commit_settings(&self) -> Result<CommitSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(COMMIT_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(CommitSettings::default()))
    }

    pub async fn set_commit_settings(&self, settings: CommitSettings) -> Result<CommitSettings> {
        let settings = CommitSettings {
            model_id: settings.model_id.trim().to_owned(),
            prompt: settings.prompt.trim().to_owned(),
            prompt_locale: settings.prompt_locale,
        };
        let value_json = serde_json::to_string(&settings)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(COMMIT_SETTINGS_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(settings)
    }

    pub async fn review_settings(&self) -> Result<ReviewSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(REVIEW_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .unwrap_or_else(|| Ok(ReviewSettings::default()))
    }

    pub async fn set_review_settings(&self, settings: ReviewSettings) -> Result<ReviewSettings> {
        let agent_review_model_id = settings.agent_review_model_id.trim().to_owned();
        let auto_review_model_id = settings.auto_review_model_id.trim().to_owned();
        let auto_review_fallback_model_id =
            settings.auto_review_fallback_model_id.trim().to_owned();
        if settings.agent_review_mode == AgentReviewMode::Byok && agent_review_model_id.is_empty() {
            return Err(crate::Error::Config(
                "本地 Agent Review 模式必须选择一个已配置模型".into(),
            ));
        }
        if settings.auto_review_mode == AutoReviewMode::Byok && auto_review_model_id.is_empty() {
            return Err(crate::Error::Config(
                "本地 Auto-Review 模式必须选择一个主分类模型".into(),
            ));
        }
        if settings.auto_review_fallback_enabled && auto_review_fallback_model_id.is_empty() {
            return Err(crate::Error::Config(
                "开启 Auto-Review 备用复核时必须选择一个备用模型".into(),
            ));
        }
        let prompt_trimmed = settings.agent_review_prompt.trim();
        let agent_review_prompt = if prompt_trimmed == DEFAULT_AGENT_REVIEW_PROMPT.trim() {
            String::new()
        } else {
            prompt_trimmed.to_owned()
        };
        let normalized = ReviewSettings {
            agent_review_mode: settings.agent_review_mode,
            agent_review_model_id,
            agent_review_budget: settings.agent_review_budget,
            agent_review_prompt,
            auto_review_mode: settings.auto_review_mode,
            auto_review_model_id,
            auto_review_timeout_secs: settings
                .auto_review_timeout_secs
                .clamp(MIN_AUTO_REVIEW_TIMEOUT_SECS, MAX_AUTO_REVIEW_TIMEOUT_SECS),
            auto_review_retry_once: settings.auto_review_retry_once,
            auto_review_fallback_enabled: settings.auto_review_fallback_enabled,
            auto_review_fallback_model_id,
        };
        let value_json = serde_json::to_string(&normalized)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(REVIEW_SETTINGS_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(normalized)
    }
}

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

pub(crate) fn normalize_reasoning_effort(value: Option<String>) -> Result<Option<String>> {
    let Some(effort) = normalize_optional_string(value) else {
        return Ok(None);
    };
    let lower = effort.to_ascii_lowercase();
    match lower.as_str() {
        "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" => Ok(Some(lower)),
        _ => Err(crate::Error::Config(format!(
            "unsupported Codex reasoning effort '{effort}'; expected none, minimal, low, medium, high, xhigh, or max"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        read_proxy_settings, AgentReviewBudget, AgentReviewMode, AutoReviewMode,
        CommitPromptLocale, CommitSettings, DefaultHeadersProviderScope, DefaultHeadersSettings,
        DesktopSettings, DockIconMode, ExternalApiSettingsInput, ExternalApiStatus,
        PluginRegistrySettings, PluginUpdateCheckInterval, ProxyMode, ProxySettingsInput,
        ProxySettingsSecret, ReviewSettings, StorageRetention, Store, DEFAULT_AGENT_REVIEW_PROMPT,
        DEFAULT_COMMIT_PROMPT_EN_US, DEFAULT_COMMIT_PROMPT_ZH_CN,
        DEFAULT_EXTERNAL_API_BODY_SIZE_MIB, DESKTOP_SETTINGS_KEY, PROXY_SETTINGS_KEY,
    };

    /// The `outbound_proxy` row exactly as builds before the `system` -> `default`
    /// rename wrote it.
    const LEGACY_PROXY_ROW: &str =
        r#"{"mode":"system","address":"","auth_enabled":false,"username":"","password":""}"#;

    #[test]
    fn commit_prompt_locale_maps_unknown_interface_languages_to_english() {
        assert_eq!(
            serde_json::from_str::<CommitPromptLocale>(r#""zh-CN""#).unwrap(),
            CommitPromptLocale::ZhCn
        );
        assert_eq!(
            serde_json::from_str::<CommitPromptLocale>(r#""en-US""#).unwrap(),
            CommitPromptLocale::EnUs
        );
        assert_eq!(
            serde_json::from_str::<CommitPromptLocale>(r#""pt-BR""#).unwrap(),
            CommitPromptLocale::EnUs
        );
        assert_eq!(
            serde_json::to_string(&CommitPromptLocale::EnUs).unwrap(),
            r#""en-US""#
        );
    }

    #[test]
    fn default_commit_prompt_follows_its_saved_locale() {
        for (prompt_locale, expected) in [
            (CommitPromptLocale::ZhCn, DEFAULT_COMMIT_PROMPT_ZH_CN),
            (CommitPromptLocale::EnUs, DEFAULT_COMMIT_PROMPT_EN_US),
        ] {
            let settings = CommitSettings {
                prompt_locale,
                ..CommitSettings::default()
            };
            assert_eq!(settings.effective_prompt(), expected.trim());
        }
    }

    #[test]
    fn custom_commit_prompt_does_not_change_with_locale() {
        for prompt_locale in [CommitPromptLocale::ZhCn, CommitPromptLocale::EnUs] {
            let settings = CommitSettings {
                prompt: "custom prompt".into(),
                prompt_locale,
                ..CommitSettings::default()
            };
            assert_eq!(settings.effective_prompt(), "custom prompt");
        }
    }

    #[test]
    fn default_proxy_mode_uses_the_default_wire_value() {
        assert_eq!(ProxyMode::default(), ProxyMode::Default);
        assert_eq!(
            serde_json::to_string(&ProxyMode::default()).unwrap(),
            "\"default\""
        );
        assert_eq!(
            serde_json::from_str::<ProxyMode>("\"default\"").unwrap(),
            ProxyMode::Default
        );
        assert!(serde_json::from_str::<ProxyMode>("\"system\"").is_err());
    }

    #[test]
    fn an_unreadable_proxy_row_reads_as_no_proxy() {
        assert!(serde_json::from_str::<ProxySettingsSecret>(LEGACY_PROXY_ROW).is_err());

        let settings = read_proxy_settings(LEGACY_PROXY_ROW);
        assert_eq!(settings.mode, ProxyMode::Default);
        assert!(settings.address.is_empty());
        assert!(!settings.auth_enabled);
    }

    #[tokio::test]
    async fn a_proxy_row_from_an_older_build_stays_replaceable() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, 0)",
        )
        .bind(PROXY_SETTINGS_KEY)
        .bind(LEGACY_PROXY_ROW)
        .execute(store.configuration_pool())
        .await
        .unwrap();

        // Reading must not fail: every outbound client is built from this value.
        assert_eq!(
            store.proxy_settings().await.unwrap().mode,
            ProxyMode::Default
        );

        // And the settings page must be able to overwrite the row that broke it.
        let saved = store
            .set_proxy_settings(ProxySettingsInput {
                mode: ProxyMode::Custom,
                address: "http://127.0.0.1:7890".into(),
                auth_enabled: false,
                username: String::new(),
                password: None,
                clear_password: false,
            })
            .await
            .unwrap();
        assert_eq!(saved.mode, ProxyMode::Custom);
        assert_eq!(saved.address, "http://127.0.0.1:7890");
    }

    #[tokio::test]
    async fn desktop_settings_default_when_no_row_exists() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        assert_eq!(
            store.desktop_settings().await.unwrap(),
            DesktopSettings::default()
        );
    }

    #[tokio::test]
    async fn legacy_desktop_row_defaults_to_showing_the_dock_icon() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, 0)",
        )
        .bind(DESKTOP_SETTINGS_KEY)
        .bind(r#"{"silent_start":true}"#)
        .execute(store.configuration_pool())
        .await
        .unwrap();

        assert_eq!(
            store.desktop_settings().await.unwrap(),
            DesktopSettings {
                silent_start: true,
                dock_icon_mode: DockIconMode::Always,
            }
        );
    }

    #[tokio::test]
    async fn desktop_field_writers_preserve_the_other_field() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        store
            .set_dock_icon_mode(DockIconMode::HideWhenClosed)
            .await
            .unwrap();
        assert_eq!(
            store.set_silent_start(true).await.unwrap(),
            DesktopSettings {
                silent_start: true,
                dock_icon_mode: DockIconMode::HideWhenClosed,
            }
        );
        assert_eq!(
            store.set_dock_icon_mode(DockIconMode::Never).await.unwrap(),
            DesktopSettings {
                silent_start: true,
                dock_icon_mode: DockIconMode::Never,
            }
        );
    }

    #[tokio::test]
    async fn concurrent_desktop_field_writes_do_not_lose_each_other() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();
        let silent_store = store.clone();
        let dock_store = store.clone();

        let (silent_result, dock_result) = tokio::join!(
            async move {
                for _ in 0..20 {
                    silent_store.set_silent_start(true).await?;
                }
                Ok::<_, crate::Error>(())
            },
            async move {
                for _ in 0..20 {
                    dock_store.set_dock_icon_mode(DockIconMode::Never).await?;
                }
                Ok::<_, crate::Error>(())
            }
        );
        silent_result.unwrap();
        dock_result.unwrap();

        assert_eq!(
            store.desktop_settings().await.unwrap(),
            DesktopSettings {
                silent_start: true,
                dock_icon_mode: DockIconMode::Never,
            }
        );
    }

    #[tokio::test]
    async fn external_api_requires_a_key_and_persists_its_switch() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let vault = std::sync::Arc::new(crate::secrets::MemoryVault::default());
        let store = Store::connect_with_vault(&url, vault.clone())
            .await
            .unwrap();

        assert_eq!(
            store.external_api_status().await.unwrap(),
            ExternalApiStatus {
                enabled: false,
                has_secret: false,
                max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            }
        );
        // Enabling without a stored key is rejected.
        assert!(store
            .set_external_api_settings(ExternalApiSettingsInput {
                enabled: true,
                api_key: None,
                max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
                clear_credential: false,
            })
            .await
            .is_err());

        let saved = store
            .set_external_api_settings(ExternalApiSettingsInput {
                enabled: true,
                api_key: Some("local-test-key".into()),
                max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
                clear_credential: false,
            })
            .await
            .unwrap();
        assert_eq!(
            saved,
            ExternalApiStatus {
                enabled: true,
                has_secret: true,
                max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            }
        );
        // The key survives a reopen and is only ever reported as a flag.
        assert_eq!(
            Store::connect_with_vault(&url, vault)
                .await
                .unwrap()
                .external_api_status()
                .await
                .unwrap(),
            saved
        );
        // The key is readable through the store but never through the status.
        assert_eq!(store.external_api_key().await.unwrap(), "local-test-key");
        // Re-saving the switch without a key keeps the stored credential.
        assert_eq!(
            store
                .set_external_api_settings(ExternalApiSettingsInput {
                    enabled: false,
                    api_key: None,
                    max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
                    clear_credential: false,
                })
                .await
                .unwrap(),
            ExternalApiStatus {
                enabled: false,
                has_secret: true,
                max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
            }
        );
    }

    #[tokio::test]
    async fn plugin_registry_settings_persist_update_check_interval_with_default() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        assert_eq!(
            store
                .plugin_registry_settings()
                .await
                .unwrap()
                .update_check_interval,
            PluginUpdateCheckInterval::Every6Hours
        );

        let saved = store
            .set_plugin_registry_settings(PluginRegistrySettings {
                custom_registry_urls: vec!["https://plugins.example.com/registry.json".into()],
                community_enabled: true,
                community_registry_url: String::new(),
                update_check_interval: PluginUpdateCheckInterval::Manual,
            })
            .await
            .unwrap();
        assert_eq!(
            saved.update_check_interval,
            PluginUpdateCheckInterval::Manual
        );
        assert_eq!(store.plugin_registry_settings().await.unwrap(), saved);

        let legacy: PluginRegistrySettings = serde_json::from_str(
            r#"{"customRegistryUrls":[],"communityEnabled":true,"communityRegistryUrl":"https://example.com/r.json"}"#,
        )
        .unwrap();
        assert_eq!(
            legacy.update_check_interval,
            PluginUpdateCheckInterval::Every6Hours
        );
    }

    #[tokio::test]
    async fn default_headers_settings_validates_and_roundtrips() {
        use std::collections::BTreeMap;

        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        assert_eq!(
            store.default_headers_settings().await.unwrap(),
            DefaultHeadersSettings::default()
        );

        let invalid = store
            .set_default_headers_settings(DefaultHeadersSettings {
                enabled: true,
                headers: BTreeMap::from([("bad header".into(), "1".into())]),
                ..Default::default()
            })
            .await;
        assert!(invalid.is_err());

        let saved = store
            .set_default_headers_settings(DefaultHeadersSettings {
                enabled: true,
                headers: BTreeMap::from([
                    (" User-Agent ".into(), "Cursor/3.0".into()),
                    ("X-Custom".into(), "demo".into()),
                ]),
                provider_scope: DefaultHeadersProviderScope::All,
            })
            .await
            .unwrap();
        assert_eq!(saved.headers.get("User-Agent").unwrap(), "Cursor/3.0");
        assert_eq!(saved.headers.get("X-Custom").unwrap(), "demo");
        assert_eq!(saved.provider_scope, DefaultHeadersProviderScope::All);
        assert_eq!(store.default_headers_settings().await.unwrap(), saved);
    }

    #[test]
    fn default_header_scope_defaults_to_custom_providers() {
        let settings: DefaultHeadersSettings =
            serde_json::from_str(r#"{"enabled":true,"headers":{"X-A":"1"}}"#).unwrap();
        assert_eq!(
            settings.provider_scope,
            DefaultHeadersProviderScope::CustomOnly
        );
    }

    #[test]
    fn default_header_scope_selects_provider_types() {
        use std::collections::BTreeMap;
        use DefaultHeadersProviderScope::{All, CustomOnly, None, PluginOnly};
        let headers = BTreeMap::from([("X-A".to_owned(), "1".to_owned())]);
        for (scope, custom, plugin) in [
            (CustomOnly, true, false),
            (PluginOnly, false, true),
            (All, true, true),
            (None, false, false),
        ] {
            let settings = DefaultHeadersSettings {
                enabled: true,
                headers: headers.clone(),
                provider_scope: scope,
            };
            assert_eq!(settings.applies_to_custom_provider(), custom);
            assert_eq!(settings.applies_to_plugin(), plugin);
        }

        let disabled = DefaultHeadersSettings {
            enabled: false,
            headers,
            provider_scope: All,
        };
        assert!(!disabled.applies_to_custom_provider());
        assert!(!disabled.applies_to_plugin());
    }

    #[tokio::test]
    async fn storage_retention_is_off_by_default_and_keeps_saved_choices() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        let fresh = store.storage_retention().await.unwrap();
        assert!(
            !fresh.enabled,
            "fresh installs never delete history silently"
        );
        assert_eq!(fresh.retention_days, 90);
        assert_eq!(fresh.cutoff_ms(1_000_000_000), None);

        // An explicitly saved choice survives, whichever way it points.
        for enabled in [true, false] {
            store
                .set_storage_retention(StorageRetention {
                    enabled,
                    retention_days: 30,
                    explicitly_confirmed: enabled,
                })
                .await
                .unwrap();
            let loaded = store.storage_retention().await.unwrap();
            assert_eq!(loaded.enabled, enabled);
            assert_eq!(loaded.retention_days, 30);
        }

        // Older saved opt-ins require the user to confirm them again.
        let legacy: StorageRetention =
            serde_json::from_str(r#"{"enabled":true,"retention_days":45}"#).unwrap();
        assert!(legacy.enabled);
        assert!(!legacy.explicitly_confirmed);
        assert_eq!(legacy.retention_days, 45);
    }

    #[tokio::test]
    async fn cursor_error_settings_defaults_and_partial_updates_preserve_sibling_fields() {
        use super::{CursorErrorSettings, CursorErrorSettingsInput, InterfaceLocale};

        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        let fresh = store.cursor_error_settings().await.unwrap();
        assert!(fresh.localize_enabled);
        assert_eq!(fresh.interface_locale, InterfaceLocale::EnUs);

        let after_locale = store
            .update_cursor_error_settings(CursorErrorSettingsInput {
                localize_enabled: None,
                interface_locale: Some(InterfaceLocale::ZhCn),
            })
            .await
            .unwrap();
        assert!(after_locale.localize_enabled);
        assert_eq!(after_locale.interface_locale, InterfaceLocale::ZhCn);

        let after_toggle = store
            .update_cursor_error_settings(CursorErrorSettingsInput {
                localize_enabled: Some(false),
                interface_locale: None,
            })
            .await
            .unwrap();
        assert!(!after_toggle.localize_enabled);
        assert_eq!(after_toggle.interface_locale, InterfaceLocale::ZhCn);

        let legacy: CursorErrorSettings = serde_json::from_str("{}").unwrap();
        assert!(legacy.localize_enabled);
        assert_eq!(legacy.interface_locale, InterfaceLocale::EnUs);
    }

    #[tokio::test]
    async fn cursor_http2_defaults_on_and_user_choice_survives_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();
        assert!(store.cursor_http2_preferred().await.unwrap());
        store.set_cursor_http2_preferred(false).await.unwrap();
        store.pool().close().await;
        store.configuration_pool().close().await;
        let reopened = Store::connect(&url).await.unwrap();
        assert!(!reopened.cursor_http2_preferred().await.unwrap());
        assert!(reopened.cursor_takeover_enabled().await.unwrap());
    }

    #[tokio::test]
    async fn cursor_molten_relay_preference_distinguishes_unset_from_explicit_choices() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        assert_eq!(store.cursor_molten_relay_preference().await.unwrap(), None);

        store.set_cursor_molten_relay_enabled(false).await.unwrap();
        assert_eq!(
            store.cursor_molten_relay_preference().await.unwrap(),
            Some(false)
        );

        store.set_cursor_molten_relay_enabled(true).await.unwrap();
        assert_eq!(
            store.cursor_molten_relay_preference().await.unwrap(),
            Some(true)
        );
    }

    #[tokio::test]
    async fn review_settings_default_validation_and_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}", directory.path().join("test.db").display());
        let store = Store::connect(&url).await.unwrap();

        let initial = store.review_settings().await.unwrap();
        assert_eq!(initial.agent_review_mode, AgentReviewMode::Official);
        assert_eq!(initial.agent_review_budget, AgentReviewBudget::Standard);
        assert_eq!(initial.auto_review_mode, AutoReviewMode::Official);
        assert_eq!(initial.auto_review_timeout_secs, 15);
        assert!(initial.auto_review_retry_once);
        assert!(!initial.auto_review_fallback_enabled);
        assert_eq!(
            initial.effective_agent_review_prompt(),
            DEFAULT_AGENT_REVIEW_PROMPT
        );

        // BYOK mode requires a non-empty model id.
        let invalid = store
            .set_review_settings(ReviewSettings {
                agent_review_mode: AgentReviewMode::Byok,
                agent_review_model_id: "   ".into(),
                ..ReviewSettings::default()
            })
            .await;
        assert!(invalid.is_err());

        // Valid save trims strings, clears default prompt, and clamps timeout into 5..=120.
        let saved = store
            .set_review_settings(ReviewSettings {
                agent_review_mode: AgentReviewMode::Byok,
                agent_review_model_id: "  model-review  ".into(),
                agent_review_budget: AgentReviewBudget::Deep,
                agent_review_prompt: DEFAULT_AGENT_REVIEW_PROMPT.into(),
                auto_review_mode: AutoReviewMode::Byok,
                auto_review_model_id: " model-fast ".into(),
                auto_review_timeout_secs: 999,
                auto_review_retry_once: false,
                auto_review_fallback_enabled: true,
                auto_review_fallback_model_id: " model-backup ".into(),
            })
            .await
            .unwrap();
        assert_eq!(saved.agent_review_model_id, "model-review");
        assert_eq!(saved.agent_review_budget, AgentReviewBudget::Deep);
        assert!(saved.agent_review_prompt.is_empty());
        assert_eq!(saved.auto_review_model_id, "model-fast");
        assert_eq!(saved.auto_review_timeout_secs, 120);
        assert!(!saved.auto_review_retry_once);
        assert!(saved.auto_review_fallback_enabled);
        assert_eq!(saved.auto_review_fallback_model_id, "model-backup");

        let loaded = store.review_settings().await.unwrap();
        assert_eq!(loaded, saved);
    }
}
