//! Typed settings DTOs.
//!
//! Secret-bearing settings (`ExternalApiSettings`, `ProxySettings`) never echo
//! secrets back; writes use [`CredentialMutation`] (`keep | replace | clear`).
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::models::CredentialMutation;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelDisplaySettings {
    pub revision: String,
    pub items: Vec<ModelDisplayItem>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelDisplayItem {
    pub model_id: String,
    pub client: crate::HarnessClient,
    pub shown: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ObservabilitySettings {
    pub detailed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    Standard,
    Lite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunModeSettings {
    pub run_mode: RunMode,
    pub active_run_mode: RunMode,
    pub restart_required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunModeInput {
    pub run_mode: RunMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PortSettings {
    pub proxy_port: u16,
    pub service_port: u16,
}

/// Read shape for external API settings: exposes `has_secret`, never the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExternalApiSettings {
    pub enabled: bool,
    pub has_secret: bool,
    pub max_body_size_mib: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExternalApiSettingsInput {
    pub enabled: bool,
    pub max_body_size_mib: u16,
    #[serde(default)]
    pub credential: CredentialMutation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    Default,
    Custom,
}

/// Read shape for outbound proxy settings: exposes `has_secret`, never the password.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProxySettings {
    pub mode: ProxyMode,
    pub address: String,
    pub auth_enabled: bool,
    pub username: String,
    pub has_secret: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProxySettingsInput {
    pub mode: ProxyMode,
    pub address: String,
    pub auth_enabled: bool,
    pub username: String,
    #[serde(default)]
    pub credential: CredentialMutation,
}

/// Which provider types receive the global default headers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DefaultHeadersSettings {
    pub enabled: bool,
    pub headers: BTreeMap<String, String>,
    /// Omitted by clients defaults to custom HTTP providers.
    #[serde(default)]
    pub provider_scope: DefaultHeadersProviderScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DefaultHeaderPreset {
    pub id: String,
    pub headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DefaultHeadersPresetsResponse {
    pub presets: Vec<DefaultHeaderPreset>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RedactionAction {
    Mask,
    Warn,
    Block,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CustomRedactionRule {
    pub label: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub regex: String,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RedactionSettings {
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub record_audit_log: bool,
    pub mask_secrets: bool,
    pub mask_personal: bool,
    pub shape_secrets: bool,
    pub custom_words: Vec<String>,
    pub custom_words_ignore_case: bool,
    pub custom_words_whole_word: bool,
    pub custom_rules: Vec<CustomRedactionRule>,
    pub allowlist: Vec<String>,
    pub actions: BTreeMap<String, RedactionAction>,
    pub unmasked_providers: Vec<String>,
    pub sensitive_route_model_id: Option<String>,
    pub local_model_enabled: bool,
    pub local_model_min_score: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RedactionPreviewInput {
    pub text: String,
    pub settings: RedactionSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RedactionPreviewHit {
    pub kind: String,
    pub finder: String,
    pub placeholder: String,
    pub action: RedactionAction,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RedactionPreview {
    pub masked_text: String,
    pub blocked: bool,
    pub model_degraded: bool,
    pub hits: Vec<RedactionPreviewHit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RedactionLocalModelState {
    NotDownloaded,
    Downloading,
    Ready,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RedactionLocalModelStatus {
    pub model_id: String,
    pub state: RedactionLocalModelState,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub loaded: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TabMode {
    Public,
    Direct,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TabSettings {
    pub mode: TabMode,
    pub address: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DockIconMode {
    #[default]
    Always,
    HideWhenClosed,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DesktopSettings {
    pub silent_start: bool,
    pub dock_icon_mode: DockIconMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DesktopSettingsInput {
    pub silent_start: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum InterfaceLocale {
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[default]
    #[serde(rename = "en-US")]
    EnUs,
    #[serde(rename = "pt-BR")]
    PtBr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CursorErrorSettings {
    #[serde(default = "default_true")]
    pub localize_enabled: bool,
    #[serde(default)]
    pub interface_locale: InterfaceLocale,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CursorErrorSettingsInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub localize_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface_locale: Option<InterfaceLocale>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum CommitPromptLocale {
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en-US")]
    EnUs,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommitSettings {
    pub model_id: String,
    pub prompt: String,
    pub prompt_locale: CommitPromptLocale,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommitSettingsView {
    pub model_id: String,
    pub prompt: String,
    pub prompt_locale: CommitPromptLocale,
    pub default_prompt: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentReviewMode {
    #[default]
    Official,
    Byok,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentReviewBudget {
    Compact,
    #[default]
    Standard,
    Deep,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutoReviewMode {
    #[default]
    Official,
    Byok,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewSettings {
    pub agent_review_mode: AgentReviewMode,
    pub agent_review_model_id: String,
    pub agent_review_budget: AgentReviewBudget,
    pub agent_review_prompt: String,
    pub auto_review_mode: AutoReviewMode,
    pub auto_review_model_id: String,
    pub auto_review_timeout_secs: u16,
    pub auto_review_retry_once: bool,
    pub auto_review_fallback_enabled: bool,
    pub auto_review_fallback_model_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewSettingsView {
    pub agent_review_mode: AgentReviewMode,
    pub agent_review_model_id: String,
    pub agent_review_budget: AgentReviewBudget,
    pub agent_review_prompt: String,
    pub default_agent_review_prompt: String,
    pub auto_review_mode: AutoReviewMode,
    pub auto_review_model_id: String,
    pub auto_review_timeout_secs: u16,
    pub auto_review_retry_once: bool,
    pub auto_review_fallback_enabled: bool,
    pub auto_review_fallback_model_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginRegistrySettings {
    pub custom_registry_urls: Vec<String>,
    pub community_enabled: bool,
    pub community_registry_url: String,
    #[serde(default)]
    pub update_check_interval: PluginUpdateCheckInterval,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SidebarClientItem {
    pub client: crate::HarnessClient,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SidebarClientsSettings {
    pub pending: bool,
    pub items: Vec<SidebarClientItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateSidebarClientsInput {
    pub items: Vec<SidebarClientItem>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageGenerationMode {
    #[default]
    Off,
    Fixed,
    Ask,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageGenerationSettings {
    pub mode: ImageGenerationMode,
    pub model_hash: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ImageGenerationView {
    pub plugin_models: Vec<crate::PluginModelDescriptor>,
    pub settings: ImageGenerationSettings,
    pub models: Vec<crate::models::Model>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ImageGenerationTest {
    pub model_hash: String,
    pub confirm_paid: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ImageGenerationPreview {
    pub preview: String,
    pub elapsed_ms: u64,
}
