//! Model configuration records.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::harness::HarnessClient;

/// Provider family a model speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModelType {
    #[serde(rename = "openai")]
    OpenAi,
    Anthropic,
    Gemini,
}

/// What to do with the stored credential when writing a model.
///
/// The value never round-trips: reads only expose [`Model::has_secret`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum CredentialMutation {
    /// Leave the credential already stored for this model untouched.
    #[default]
    Keep,
    /// Store this value under the model's opaque secret reference.
    Replace { value: String },
    /// Delete the stored credential.
    Clear,
}

/// A configured model as read by the desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Model {
    /// Stable random identifier. Never derived from configuration content.
    pub id: String,
    pub sort_order: i64,
    pub display_name: String,
    pub group_name: Option<String>,
    #[serde(default)]
    pub provider_icon: String,
    #[serde(default = "HarnessClient::all")]
    pub visible_clients: Vec<HarnessClient>,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    pub use_full_url: bool,
    /// Whether a credential is stored. The value itself never leaves the OS
    /// credential store.
    pub has_secret: bool,
    pub tooltip_data: String,
    pub model_id: String,
    pub reasoning_effort: Option<String>,
    pub openai_endpoint: String,
    pub openai_extra_params_enabled: bool,
    pub openai_extra_params: BTreeMap<String, Value>,
    pub custom_headers_enabled: bool,
    pub custom_headers: BTreeMap<String, String>,
    pub anthropic_extra_params_enabled: bool,
    pub anthropic_extra_params: BTreeMap<String, Value>,
    pub context_window_tokens: Option<u64>,
    pub max_completion_tokens: Option<u64>,
    pub anthropic_max_tokens: Option<u64>,
    pub anthropic_thinking_effort: Option<String>,
    pub thinking_budget_tokens: Option<u64>,
    #[serde(default)]
    pub preset_context: Option<String>,
    #[serde(default)]
    pub preset_effort: Option<String>,
    #[serde(default)]
    pub preset_fast: Option<bool>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Write shape for a model. `id` is assigned by the backend on create.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelInput {
    #[serde(default)]
    pub sort_order: i64,
    pub display_name: String,
    #[serde(default)]
    pub group_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_clients: Option<Vec<HarnessClient>>,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    #[serde(default)]
    pub use_full_url: bool,
    #[serde(default)]
    pub credential: CredentialMutation,
    #[serde(default)]
    pub tooltip_data: String,
    pub model_id: String,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub supported_reasoning_levels: Option<Vec<String>>,
    #[serde(default)]
    pub openai_endpoint: String,
    #[serde(default)]
    pub openai_extra_params_enabled: bool,
    #[serde(default)]
    pub openai_extra_params: BTreeMap<String, Value>,
    #[serde(default)]
    pub custom_headers_enabled: bool,
    #[serde(default)]
    pub custom_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub anthropic_extra_params_enabled: bool,
    #[serde(default)]
    pub anthropic_extra_params: BTreeMap<String, Value>,
    #[serde(default)]
    pub context_window_tokens: Option<u64>,
    #[serde(default)]
    pub max_completion_tokens: Option<u64>,
    #[serde(default)]
    pub anthropic_max_tokens: Option<u64>,
    #[serde(default)]
    pub anthropic_thinking_effort: Option<String>,
    #[serde(default)]
    pub thinking_budget_tokens: Option<u64>,
    #[serde(default)]
    pub preset_context: Option<String>,
    #[serde(default)]
    pub preset_effort: Option<String>,
    #[serde(default)]
    pub preset_fast: Option<bool>,
}

/// A model list together with the revision it was read at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelList {
    pub revision: String,
    pub items: Vec<Model>,
}

/// Body of `POST /models`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CreateModelsRequest {
    pub models: Vec<ModelInput>,
}

/// Body of `PUT /models/order`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReorderModelsRequest {
    pub model_ids: Vec<String>,
    /// Revision the caller's order was computed from.
    pub revision: String,
}

/// Input for an ad-hoc upstream model listing; never persisted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelDiscoveryInput {
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    /// Supplied once for this request. Not stored and not logged.
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub custom_headers_enabled: bool,
    #[serde(default)]
    pub custom_headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiscoveredModels {
    pub models: Vec<String>,
}

/// Result of a one-shot provider connectivity check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelConnectivityResult {
    pub duration_ms: u64,
    pub first_valid_response_ms: Option<u64>,
    pub output_tokens: u64,
    pub tokens_per_second: f64,
    pub tokens_estimated: bool,
    pub output: String,
}
