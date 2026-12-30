//! Provider-first configuration contract types.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    harness::HarnessClient,
    models::{CredentialMutation, ModelType},
};

/// Read shape of one enabled model under a provider.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderModel {
    #[serde(default)]
    pub image_generation: bool,
    pub id: String,
    pub provider_id: String,
    pub sort_order: i64,
    pub model_id: String,
    pub display_name: String,
    pub tooltip_data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_clients: Option<Vec<HarnessClient>>,
    pub reasoning_effort: Option<String>,
    pub supported_reasoning_levels: Vec<String>,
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

/// Write shape for enabling one model under a provider.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderModelInput {
    #[serde(default)]
    pub image_generation: bool,
    pub model_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub tooltip_data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_clients: Option<Vec<HarnessClient>>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub supported_reasoning_levels: Vec<String>,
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

/// Write shape for editing overrides on one enabled provider model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderModelUpdateInput {
    #[serde(default)]
    pub image_generation: bool,
    pub display_name: String,
    #[serde(default)]
    pub tooltip_data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_clients: Option<Vec<HarnessClient>>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub supported_reasoning_levels: Vec<String>,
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

/// Read shape of a configured provider and its enabled models.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Provider {
    pub id: String,
    pub sort_order: i64,
    pub name: String,
    pub icon: String,
    pub enabled: bool,
    #[serde(default = "HarnessClient::all")]
    pub enabled_clients: Vec<HarnessClient>,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    pub use_full_url: bool,
    pub has_secret: bool,
    pub openai_endpoint: String,
    pub openai_extra_params_enabled: bool,
    pub openai_extra_params: BTreeMap<String, Value>,
    pub custom_headers_enabled: bool,
    pub custom_headers: BTreeMap<String, String>,
    pub anthropic_extra_params_enabled: bool,
    pub anthropic_extra_params: BTreeMap<String, Value>,
    pub discovered_models: Vec<String>,
    pub discovered_at_ms: Option<i64>,
    pub models: Vec<ProviderModel>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Write shape for creating or updating a provider.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderInput {
    #[serde(default)]
    pub sort_order: i64,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "HarnessClient::all")]
    pub enabled_clients: Vec<HarnessClient>,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    #[serde(default)]
    pub use_full_url: bool,
    #[serde(default)]
    pub credential: CredentialMutation,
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
    pub discovered_models: Vec<String>,
    #[serde(default)]
    pub models: Vec<ProviderModelInput>,
}

fn default_true() -> bool {
    true
}

/// Provider list together with the revision it was read at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderList {
    pub revision: String,
    pub items: Vec<Provider>,
}

/// Body of `PUT /providers/{provider_id}/models`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SyncProviderModelsRequest {
    pub models: Vec<ProviderModelInput>,
}

/// Body of `POST /providers/favicon`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FetchFaviconRequest {
    pub base_url: String,
}

/// Response of `POST /providers/favicon`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FetchFaviconResponse {
    pub icon: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ProviderReachability {
    pub http_status: Option<u16>,
    pub duration_ms: u64,
    pub timed_out: bool,
}
