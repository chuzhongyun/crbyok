//! Defines model and provider configuration.
use std::{fmt, str::FromStr};

use control_api::HarnessClient;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result};

use run_core::ModelSpec;

pub const OPENAI_RESPONSES_ENDPOINT: &str = "/v1/responses";
pub const OPENAI_CHAT_ENDPOINT: &str = "/v1/chat/completions";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum ProviderType {
    #[serde(rename = "openai-images")]
    OpenAiImages,
    #[serde(rename = "openai-chat")]
    OpenAiChat,
    #[serde(rename = "openai-responses")]
    OpenAiResponses,
    #[serde(rename = "anthropic")]
    Anthropic,
    #[serde(rename = "gemini")]
    Gemini,
    /// 插件执行的调用;协议细节在插件内部,核心只按统一事件流记录。
    #[serde(rename = "plugin")]
    Plugin,
}

impl ProviderType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAiImages => "openai-images",
            Self::OpenAiChat => "openai-chat",
            Self::OpenAiResponses => "openai-responses",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::Plugin => "plugin",
        }
    }
}

impl fmt::Display for ProviderType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ProviderType {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "openai-images" => Ok(Self::OpenAiImages),
            "openai-chat" => Ok(Self::OpenAiChat),
            "openai-responses" => Ok(Self::OpenAiResponses),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            "plugin" => Ok(Self::Plugin),
            _ => Err(Error::Config(format!("unsupported provider type: {value}"))),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModelType {
    OpenAi,
    Anthropic,
    Gemini,
}

impl ModelType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }
}

impl FromStr for ModelType {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "openai" => Ok(Self::OpenAi),
            "anthropic" => Ok(Self::Anthropic),
            "gemini" => Ok(Self::Gemini),
            _ => Err(Error::Config(format!("unsupported model type: {value}"))),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ModelConfigInput {
    #[serde(default)]
    pub sort_order: i64,
    pub display_name: String,
    /// 自定义分组 / 供应商名称；留空时默认使用 base_url 主机名。
    #[serde(default)]
    pub group_name: Option<String>,
    #[serde(default)]
    pub visible_clients: Option<Vec<HarnessClient>>,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    #[serde(default)]
    pub use_full_url: bool,
    /// 写入路径:缺省表示保留已保存的密钥;非空表示替换。
    /// 空串只在 `clear_credential` 为真时清除,否则忽略。
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_credential: bool,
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
    #[serde(default = "empty_object")]
    pub openai_extra_params: serde_json::Value,
    #[serde(default)]
    pub custom_headers_enabled: bool,
    #[serde(default = "empty_object")]
    pub custom_headers: serde_json::Value,
    #[serde(default)]
    pub anthropic_extra_params_enabled: bool,
    #[serde(default = "empty_object")]
    pub anthropic_extra_params: serde_json::Value,
    pub context_window_tokens: Option<u64>,
    pub max_completion_tokens: Option<u64>,
    pub anthropic_max_tokens: Option<u64>,
    #[serde(default)]
    pub anthropic_thinking_effort: Option<String>,
    pub thinking_budget_tokens: Option<u64>,
    #[serde(default)]
    pub preset_context: Option<String>,
    #[serde(default)]
    pub preset_effort: Option<String>,
    #[serde(default)]
    pub preset_fast: Option<bool>,
}

impl ModelConfigInput {
    /// The credential this input asks for, if any.
    ///
    /// `None` means "leave the saved secret alone"; an empty string is only a
    /// deletion when `clear_credential` is set.
    pub fn credential_mutation(&self) -> Option<&str> {
        match self.api_key.as_deref().map(str::trim) {
            Some(value) if !value.is_empty() => Some(value),
            Some(_) if self.clear_credential => Some(""),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelConfig {
    /// Stable random identifier. Never derived from configuration content, so
    /// it does not change when any field changes and never encodes a secret.
    pub id: String,
    pub provider_id: String,
    pub sort_order: i64,
    pub display_name: String,
    pub group_name: Option<String>,
    pub provider_icon: String,
    pub visible_clients: Vec<HarnessClient>,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    pub use_full_url: bool,
    /// Whether an API key is stored for this model. The key itself never leaves
    /// the OS credential store.
    pub has_secret: bool,
    pub tooltip_data: String,
    pub model_id: String,
    pub reasoning_effort: Option<String>,
    pub openai_endpoint: String,
    pub openai_extra_params_enabled: bool,
    pub openai_extra_params: serde_json::Value,
    pub custom_headers_enabled: bool,
    pub custom_headers: serde_json::Value,
    pub anthropic_extra_params_enabled: bool,
    pub anthropic_extra_params: serde_json::Value,
    pub context_window_tokens: Option<u64>,
    pub max_completion_tokens: Option<u64>,
    pub anthropic_max_tokens: Option<u64>,
    pub anthropic_thinking_effort: Option<String>,
    pub thinking_budget_tokens: Option<u64>,
    pub preset_context: Option<String>,
    pub preset_effort: Option<String>,
    pub preset_fast: Option<bool>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl ModelConfig {
    pub fn visible_for(&self, client: HarnessClient) -> bool {
        self.visible_clients.contains(&client)
    }

    pub fn provider_type(&self) -> ProviderType {
        match self.model_type {
            ModelType::Anthropic => ProviderType::Anthropic,
            ModelType::Gemini => ProviderType::Gemini,
            ModelType::OpenAi if self.openai_endpoint == OPENAI_RESPONSES_ENDPOINT => {
                ProviderType::OpenAiResponses
            }
            ModelType::OpenAi => ProviderType::OpenAiChat,
        }
    }

    pub fn request_url(&self) -> Result<String> {
        resolve_request_url(
            self.model_type,
            &self.base_url,
            &self.openai_endpoint,
            self.use_full_url,
        )
    }

    pub fn max_output_tokens(&self) -> Option<u64> {
        match self.model_type {
            ModelType::OpenAi | ModelType::Gemini => self.max_completion_tokens,
            ModelType::Anthropic => self.anthropic_max_tokens.or(self.max_completion_tokens),
        }
    }

    pub fn extra_params(&self) -> &serde_json::Value {
        match self.model_type {
            ModelType::OpenAi if self.openai_extra_params_enabled => &self.openai_extra_params,
            ModelType::Anthropic if self.anthropic_extra_params_enabled => {
                &self.anthropic_extra_params
            }
            _ => empty_object_ref(),
        }
    }

    pub fn configure(&self, model: &mut ModelSpec) {
        model.display_name = Some(self.display_name.clone());
        // A request-selected context is authoritative. Use the saved preset
        // or model context window only when Cursor did not send a context parameter.
        if model.context_window_tokens.is_none() {
            model.context_window_tokens = self
                .preset_context
                .as_deref()
                .and_then(crate::model::parse_token_count)
                .or(self.context_window_tokens);
        }
        if model.reasoning.effort.is_none() {
            model.reasoning.effort = self
                .preset_effort
                .clone()
                .or_else(|| match self.model_type {
                    ModelType::OpenAi | ModelType::Gemini => self.reasoning_effort.clone(),
                    ModelType::Anthropic => self.anthropic_thinking_effort.clone(),
                });
        }
        if !model.latency_explicit && self.preset_fast == Some(true) {
            model.latency = run_core::ModelLatency::Fast;
        }
        if model.reasoning.budget_tokens.is_none() {
            model.reasoning.budget_tokens = self.thinking_budget_tokens;
        }
        model.reasoning.enabled |=
            model.reasoning.effort.is_some() || model.reasoning.budget_tokens.is_some();
    }
}

pub fn normalize_model_input(input: &ModelConfigInput) -> Result<ModelConfigInput> {
    let display_name = required(&input.display_name, "model display name")?;
    let group_name = input
        .group_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(String::from);
    let base_url = normalize_request_url(&input.base_url)?;
    // The key is optional here: an update that does not supply one keeps the
    // saved credential. Whether a key exists at all is checked by the store,
    // which is the only place that can see the vault.
    let api_key = input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(String::from);
    let tooltip_data = input.tooltip_data.trim().to_owned();
    let model_id = required(&input.model_id, "model id")?;
    let reasoning_effort = normalize_effort(input.reasoning_effort.as_deref(), true)?;
    let anthropic_thinking_effort = match input.model_type {
        ModelType::Anthropic => Some(
            normalize_effort(
                input.anthropic_thinking_effort.as_deref().or(Some("xhigh")),
                false,
            )?
            .expect("Anthropic effort has a default"),
        ),
        ModelType::OpenAi | ModelType::Gemini => None,
    };
    let openai_endpoint = match input.model_type {
        ModelType::OpenAi => normalize_openai_endpoint(&input.openai_endpoint)?,
        ModelType::Anthropic | ModelType::Gemini => String::new(),
    };
    validate_object(&input.openai_extra_params, "OpenAI extra params")?;
    validate_object(&input.anthropic_extra_params, "Anthropic extra params")?;
    validate_headers(&input.custom_headers)?;

    let normalized = ModelConfigInput {
        sort_order: input.sort_order.max(0),
        display_name,
        group_name,
        visible_clients: input
            .visible_clients
            .as_deref()
            .map(HarnessClient::normalize),
        model_type: input.model_type,
        base_url,
        use_full_url: input.use_full_url,
        clear_credential: api_key.is_none() && input.clear_credential,
        api_key: api_key.clone(),
        tooltip_data,
        model_id,
        reasoning_effort: matches!(input.model_type, ModelType::OpenAi | ModelType::Gemini)
            .then_some(reasoning_effort)
            .flatten(),
        supported_reasoning_levels: input
            .supported_reasoning_levels
            .as_ref()
            .map(|levels| normalize_reasoning_levels(levels)),
        openai_endpoint,
        openai_extra_params_enabled: input.model_type == ModelType::OpenAi
            && input.openai_extra_params_enabled,
        openai_extra_params: if input.model_type == ModelType::OpenAi {
            input.openai_extra_params.clone()
        } else {
            empty_object()
        },
        custom_headers_enabled: input.custom_headers_enabled,
        custom_headers: input.custom_headers.clone(),
        anthropic_extra_params_enabled: input.model_type == ModelType::Anthropic
            && input.anthropic_extra_params_enabled,
        anthropic_extra_params: if input.model_type == ModelType::Anthropic {
            input.anthropic_extra_params.clone()
        } else {
            empty_object()
        },
        context_window_tokens: positive(input.context_window_tokens, "context window")?,
        max_completion_tokens: positive(input.max_completion_tokens, "max completion tokens")?,
        anthropic_max_tokens: positive(input.anthropic_max_tokens, "Anthropic max tokens")?,
        anthropic_thinking_effort,
        thinking_budget_tokens: positive(input.thinking_budget_tokens, "thinking budget")?,
        preset_context: normalize_preset_context(input.preset_context.as_deref())?,
        preset_effort: normalize_preset_effort(input.preset_effort.as_deref())?,
        preset_fast: input.preset_fast,
    };
    resolve_request_url(
        normalized.model_type,
        &normalized.base_url,
        &normalized.openai_endpoint,
        normalized.use_full_url,
    )?;
    Ok(normalized)
}

/// A configured upstream provider owning one connection, one credential, and
/// its enabled models.
#[derive(Clone, Debug, Serialize)]
pub struct ProviderConfig {
    pub id: String,
    pub sort_order: i64,
    pub name: String,
    pub icon: String,
    pub enabled: bool,
    pub enabled_clients: Vec<HarnessClient>,
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    pub use_full_url: bool,
    pub has_secret: bool,
    pub openai_endpoint: String,
    pub openai_extra_params_enabled: bool,
    pub openai_extra_params: serde_json::Value,
    pub custom_headers_enabled: bool,
    pub custom_headers: serde_json::Value,
    pub anthropic_extra_params_enabled: bool,
    pub anthropic_extra_params: serde_json::Value,
    pub discovered_models: Vec<String>,
    pub discovered_at_ms: Option<i64>,
    pub models: Vec<ProviderModelConfig>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Write shape for creating or updating a provider.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProviderConfigInput {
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
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_credential: bool,
    #[serde(default)]
    pub openai_endpoint: String,
    #[serde(default)]
    pub openai_extra_params_enabled: bool,
    #[serde(default = "empty_object")]
    pub openai_extra_params: serde_json::Value,
    #[serde(default)]
    pub custom_headers_enabled: bool,
    #[serde(default = "empty_object")]
    pub custom_headers: serde_json::Value,
    #[serde(default)]
    pub anthropic_extra_params_enabled: bool,
    #[serde(default = "empty_object")]
    pub anthropic_extra_params: serde_json::Value,
    #[serde(default)]
    pub discovered_models: Vec<String>,
    #[serde(default)]
    pub models: Vec<ProviderModelInput>,
}

fn default_true() -> bool {
    true
}

impl ProviderConfigInput {
    pub fn credential_mutation(&self) -> Option<&str> {
        match self.api_key.as_deref().map(str::trim) {
            Some(value) if !value.is_empty() => Some(value),
            Some(_) if self.clear_credential => Some(""),
            _ => None,
        }
    }
}

/// One enabled model belonging to a provider.
#[derive(Clone, Debug, Serialize)]
pub struct ProviderModelConfig {
    #[serde(default)]
    pub image_generation: bool,
    pub id: String,
    pub provider_id: String,
    pub sort_order: i64,
    pub model_id: String,
    pub display_name: String,
    pub tooltip_data: String,
    pub visible_clients: Option<Vec<HarnessClient>>,
    pub reasoning_effort: Option<String>,
    pub supported_reasoning_levels: Vec<String>,
    pub context_window_tokens: Option<u64>,
    pub max_completion_tokens: Option<u64>,
    pub anthropic_max_tokens: Option<u64>,
    pub anthropic_thinking_effort: Option<String>,
    pub thinking_budget_tokens: Option<u64>,
    pub preset_context: Option<String>,
    pub preset_effort: Option<String>,
    pub preset_fast: Option<bool>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Write shape for enabling a model under a provider (batch sync or create).
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProviderModelInput {
    #[serde(default)]
    pub image_generation: bool,
    pub model_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub tooltip_data: String,
    #[serde(default)]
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

/// Write shape for editing per-model overrides under a provider.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProviderModelUpdateInput {
    #[serde(default)]
    pub image_generation: bool,
    pub display_name: String,
    #[serde(default)]
    pub tooltip_data: String,
    #[serde(default)]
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

pub fn new_provider_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn normalize_provider_input(input: &ProviderConfigInput) -> Result<ProviderConfigInput> {
    let name = required(&input.name, "provider name")?;
    let icon = normalize_provider_icon(&input.icon)?;
    let base_url = normalize_request_url(&input.base_url)?;
    let api_key = input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(String::from);
    let openai_endpoint = match input.model_type {
        ModelType::OpenAi => normalize_openai_endpoint(&input.openai_endpoint)?,
        ModelType::Anthropic | ModelType::Gemini => String::new(),
    };
    validate_object(&input.openai_extra_params, "OpenAI extra params")?;
    validate_object(&input.anthropic_extra_params, "Anthropic extra params")?;
    validate_headers(&input.custom_headers)?;

    let mut discovered = Vec::new();
    for model_id in &input.discovered_models {
        let trimmed = model_id.trim();
        if !trimmed.is_empty() && !discovered.iter().any(|existing| existing == trimmed) {
            discovered.push(trimmed.to_owned());
        }
    }

    let mut models = Vec::with_capacity(input.models.len());
    for model in &input.models {
        models.push(normalize_provider_model_input(input.model_type, model)?);
    }

    let normalized = ProviderConfigInput {
        sort_order: input.sort_order.max(0),
        name,
        icon,
        enabled: input.enabled,
        enabled_clients: HarnessClient::normalize(&input.enabled_clients),
        model_type: input.model_type,
        base_url,
        use_full_url: input.use_full_url,
        clear_credential: api_key.is_none() && input.clear_credential,
        api_key,
        openai_endpoint,
        openai_extra_params_enabled: input.model_type == ModelType::OpenAi
            && input.openai_extra_params_enabled,
        openai_extra_params: if input.model_type == ModelType::OpenAi {
            input.openai_extra_params.clone()
        } else {
            empty_object()
        },
        custom_headers_enabled: input.custom_headers_enabled,
        custom_headers: input.custom_headers.clone(),
        anthropic_extra_params_enabled: input.model_type == ModelType::Anthropic
            && input.anthropic_extra_params_enabled,
        anthropic_extra_params: if input.model_type == ModelType::Anthropic {
            input.anthropic_extra_params.clone()
        } else {
            empty_object()
        },
        discovered_models: discovered,
        models,
    };
    resolve_request_url(
        normalized.model_type,
        &normalized.base_url,
        &normalized.openai_endpoint,
        normalized.use_full_url,
    )?;
    Ok(normalized)
}

pub fn normalize_provider_model_input(
    model_type: ModelType,
    input: &ProviderModelInput,
) -> Result<ProviderModelInput> {
    if input.image_generation && model_type == ModelType::Anthropic {
        return Err(Error::Config(
            "Image generation requires OpenAI Images or Gemini".into(),
        ));
    }
    let model_id = required(&input.model_id, "model id")?;
    let display_name = input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&model_id)
        .to_owned();
    let reasoning_effort = match model_type {
        ModelType::OpenAi | ModelType::Gemini => {
            normalize_effort(input.reasoning_effort.as_deref(), true)?
        }
        ModelType::Anthropic => None,
    };
    let anthropic_thinking_effort = match model_type {
        ModelType::Anthropic => Some(
            normalize_effort(
                input.anthropic_thinking_effort.as_deref().or(Some("xhigh")),
                false,
            )?
            .expect("Anthropic effort has a default"),
        ),
        ModelType::OpenAi | ModelType::Gemini => None,
    };
    Ok(ProviderModelInput {
        image_generation: input.image_generation,
        model_id,
        display_name: Some(display_name),
        tooltip_data: input.tooltip_data.trim().to_owned(),
        visible_clients: input
            .visible_clients
            .as_deref()
            .map(HarnessClient::normalize),
        reasoning_effort,
        supported_reasoning_levels: normalize_reasoning_levels(&input.supported_reasoning_levels),
        context_window_tokens: positive(input.context_window_tokens, "context window")?,
        max_completion_tokens: positive(input.max_completion_tokens, "max completion tokens")?,
        anthropic_max_tokens: positive(input.anthropic_max_tokens, "Anthropic max tokens")?,
        anthropic_thinking_effort,
        thinking_budget_tokens: positive(input.thinking_budget_tokens, "thinking budget")?,
        preset_context: normalize_preset_context(input.preset_context.as_deref())?,
        preset_effort: normalize_preset_effort(input.preset_effort.as_deref())?,
        preset_fast: input.preset_fast,
    })
}

pub fn normalize_provider_model_update(
    model_type: ModelType,
    input: &ProviderModelUpdateInput,
) -> Result<ProviderModelUpdateInput> {
    if input.image_generation && model_type == ModelType::Anthropic {
        return Err(Error::Config(
            "Image generation requires OpenAI Images or Gemini".into(),
        ));
    }
    let display_name = required(&input.display_name, "model display name")?;
    let reasoning_effort = match model_type {
        ModelType::OpenAi | ModelType::Gemini => {
            normalize_effort(input.reasoning_effort.as_deref(), true)?
        }
        ModelType::Anthropic => None,
    };
    let anthropic_thinking_effort = match model_type {
        ModelType::Anthropic => Some(
            normalize_effort(
                input.anthropic_thinking_effort.as_deref().or(Some("xhigh")),
                false,
            )?
            .expect("Anthropic effort has a default"),
        ),
        ModelType::OpenAi | ModelType::Gemini => None,
    };
    Ok(ProviderModelUpdateInput {
        image_generation: input.image_generation,
        display_name,
        tooltip_data: input.tooltip_data.trim().to_owned(),
        visible_clients: input
            .visible_clients
            .as_deref()
            .map(HarnessClient::normalize),
        reasoning_effort,
        supported_reasoning_levels: normalize_reasoning_levels(&input.supported_reasoning_levels),
        context_window_tokens: positive(input.context_window_tokens, "context window")?,
        max_completion_tokens: positive(input.max_completion_tokens, "max completion tokens")?,
        anthropic_max_tokens: positive(input.anthropic_max_tokens, "Anthropic max tokens")?,
        anthropic_thinking_effort,
        thinking_budget_tokens: positive(input.thinking_budget_tokens, "thinking budget")?,
        preset_context: normalize_preset_context(input.preset_context.as_deref())?,
        preset_effort: normalize_preset_effort(input.preset_effort.as_deref())?,
        preset_fast: input.preset_fast,
    })
}

/// Creates the stable identifier for a new model configuration.
///
/// Deliberately independent of every configuration field: the previous scheme
/// hashed the request URL, model id, display name and API key together, which
/// made the primary key a credential fingerprint and made it change whenever
/// the key changed.
pub fn new_model_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Creates the opaque key under which a model's API key is stored in the OS
/// credential store. It is not derived from the key's value.
pub fn new_secret_ref() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Identifies a configuration by what it points at, for duplicate detection.
///
/// This is not an identity for storage and never becomes a primary key: two
/// models with the same endpoint and upstream id but different keys are still
/// different channels. It contains no secret, so it is safe to derive from
/// content.
pub fn model_identity(input: &ModelConfigInput) -> Result<String> {
    let normalized = normalize_model_input(input)?;
    let request_url = resolve_request_url(
        normalized.model_type,
        &normalized.base_url,
        &normalized.openai_endpoint,
        normalized.use_full_url,
    )?;
    Ok(identity_digest(
        &request_url,
        &normalized.model_id,
        &normalized.display_name,
        normalized.model_type,
    ))
}

/// Same identity as [`model_identity`], for a configuration already saved.
pub fn saved_model_identity(model: &ModelConfig) -> Result<String> {
    Ok(identity_digest(
        &model.request_url()?,
        &model.model_id,
        &model.display_name,
        model.model_type,
    ))
}

fn identity_digest(
    request_url: &str,
    model_id: &str,
    display_name: &str,
    model_type: ModelType,
) -> String {
    let parts = [
        request_url.to_owned(),
        model_id.to_owned(),
        display_name.to_owned(),
        model_type.as_str().to_owned(),
    ];
    hex::encode(&Sha256::digest(parts.join("\n").as_bytes())[..8])
}

pub fn normalize_request_url(value: &str) -> Result<String> {
    let value = value.trim();
    let url = Url::parse(value)
        .map_err(|error| Error::Config(format!("invalid model request URL: {error}")))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(Error::Config(
            "model request URL must be an HTTP(S) URL with a host".into(),
        ));
    }
    if url.fragment().is_some() {
        return Err(Error::Config(
            "model request URL cannot contain a fragment".into(),
        ));
    }
    Ok(value.into())
}

pub fn resolve_request_url(
    model_type: ModelType,
    base_url: &str,
    openai_endpoint: &str,
    use_full_url: bool,
) -> Result<String> {
    let base_url = normalize_request_url(base_url)?;
    if use_full_url {
        if model_type == ModelType::OpenAi {
            normalize_openai_endpoint(openai_endpoint)?;
        }
        return Ok(base_url);
    }
    match model_type {
        ModelType::OpenAi => {
            let endpoint = normalize_openai_endpoint(openai_endpoint)?;
            append_standard_endpoint(&base_url, &endpoint)
        }
        ModelType::Anthropic => append_standard_endpoint(&base_url, "/v1/messages"),
        ModelType::Gemini => append_gemini_base(&base_url),
    }
}

fn append_gemini_base(base_url: &str) -> Result<String> {
    let mut url = Url::parse(base_url)
        .map_err(|error| Error::Config(format!("invalid model server URL: {error}")))?;
    let base_path = url.path().trim_end_matches('/').to_string();
    if base_path.contains(":generateContent") || base_path.contains(":streamGenerateContent") {
        return normalize_request_url(url.as_str());
    }
    if !has_trailing_version(&base_path) {
        url.set_path(&format!("{base_path}/v1beta"));
    } else {
        url.set_path(&base_path);
    }
    normalize_request_url(url.as_str())
}

pub(crate) fn append_standard_endpoint(base_url: &str, endpoint: &str) -> Result<String> {
    let mut url = Url::parse(base_url)
        .map_err(|error| Error::Config(format!("invalid model server URL: {error}")))?;
    let base_path = url.path().trim_end_matches('/').to_string();
    let endpoint = if has_trailing_version(&base_path) {
        endpoint.strip_prefix("/v1").unwrap_or(endpoint)
    } else {
        endpoint
    };
    url.set_path(&format!("{base_path}{endpoint}"));
    normalize_request_url(url.as_str())
}

fn has_trailing_version(path: &str) -> bool {
    let Some(segment) = path.rsplit('/').next() else {
        return false;
    };
    let Some(rest) = segment.strip_prefix('v') else {
        return false;
    };
    let digits_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits_len == 0 {
        return false;
    }
    let suffix = &rest[digits_len..];
    suffix.is_empty() || suffix.eq_ignore_ascii_case("alpha") || suffix.eq_ignore_ascii_case("beta")
}

pub fn is_sensitive_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization"
            | "proxy-authorization"
            | "x-api-key"
            | "x-goog-api-key"
            | "api-key"
            | "cookie"
            | "set-cookie"
    )
}

fn normalize_openai_endpoint(value: &str) -> Result<String> {
    match value.trim() {
        "" | OPENAI_RESPONSES_ENDPOINT => Ok(OPENAI_RESPONSES_ENDPOINT.into()),
        OPENAI_CHAT_ENDPOINT => Ok(OPENAI_CHAT_ENDPOINT.into()),
        value => Err(Error::Config(format!(
            "unsupported OpenAI endpoint: {value}"
        ))),
    }
}

fn normalize_effort(value: Option<&str>, allow_empty: bool) -> Result<Option<String>> {
    let trimmed = value.unwrap_or_default().trim();
    let normalized = trimmed.to_ascii_lowercase();
    if normalized.is_empty() && allow_empty {
        return Ok(None);
    }
    if matches!(
        normalized.as_str(),
        "none" | "low" | "medium" | "high" | "xhigh" | "max"
    ) {
        Ok(Some(normalized))
    } else if !trimmed.is_empty()
        && trimmed.len() <= 64
        && trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        Ok(Some(trimmed.to_owned()))
    } else {
        Err(Error::Config(format!(
            "unsupported reasoning effort: {trimmed}"
        )))
    }
}

fn normalize_preset_context(value: Option<&str>) -> Result<Option<String>> {
    let trimmed = value.unwrap_or_default().trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let normalized = trimmed.to_ascii_lowercase();
    let Some(tokens) = crate::model::parse_token_count(&normalized) else {
        return Err(Error::Config(format!(
            "unsupported preset context: {trimmed}"
        )));
    };
    let canonical = match tokens {
        200_000 => "200k".to_owned(),
        356_000 => "356k".to_owned(),
        500_000 => "500k".to_owned(),
        800_000 => "800k".to_owned(),
        1_000_000 => "1m".to_owned(),
        other => other.to_string(),
    };
    Ok(Some(canonical))
}

fn normalize_preset_effort(value: Option<&str>) -> Result<Option<String>> {
    let trimmed = value.unwrap_or_default().trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let normalized = trimmed.to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "low" | "medium" | "high" | "xhigh" | "max"
    ) {
        Ok(Some(normalized))
    } else {
        Err(Error::Config(format!(
            "unsupported preset effort: {trimmed}"
        )))
    }
}

fn normalize_reasoning_levels(levels: &[String]) -> Vec<String> {
    let mut normalized = Vec::new();
    for level in levels {
        let level = level.trim();
        if !level.is_empty() && !normalized.iter().any(|existing| existing == level) {
            normalized.push(level.to_owned());
        }
    }
    normalized
}

fn positive(value: Option<u64>, label: &str) -> Result<Option<u64>> {
    match value {
        Some(0) => Err(Error::Config(format!("{label} must be greater than zero"))),
        value => Ok(value),
    }
}

fn required(value: &str, label: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        Err(Error::Config(format!("{label} cannot be empty")))
    } else {
        Ok(value.into())
    }
}

fn normalize_provider_icon(value: &str) -> Result<String> {
    const MAX_ICON_BYTES: usize = 131_072;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > MAX_ICON_BYTES {
        return Err(Error::Config(
            "provider icon exceeds the 128 KiB limit".into(),
        ));
    }
    let valid = trimmed.starts_with("brand:")
        || trimmed.starts_with("icon:")
        || trimmed.starts_with("emoji:")
        || trimmed.starts_with("data:image/");
    if !valid {
        return Err(Error::Config(
            "provider icon must be empty, brand:, icon:, emoji:, or data:image/".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

fn validate_object(value: &serde_json::Value, label: &str) -> Result<()> {
    if value.is_object() {
        Ok(())
    } else {
        Err(Error::Config(format!("{label} must be a JSON object")))
    }
}

fn validate_headers(value: &serde_json::Value) -> Result<()> {
    validate_object(value, "custom headers")?;
    for (name, value) in value.as_object().expect("validated object") {
        if name.trim().is_empty() || !value.is_string() {
            return Err(Error::Config(
                "custom headers must have non-empty names and string values".into(),
            ));
        }
    }
    Ok(())
}

fn empty_object() -> serde_json::Value {
    serde_json::json!({})
}

fn empty_object_ref() -> &'static serde_json::Value {
    static EMPTY: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    EMPTY.get_or_init(empty_object)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_input() -> ModelConfigInput {
        ModelConfigInput {
            sort_order: 0,
            display_name: "Test Model".into(),
            group_name: Some("  Custom Provider  ".into()),
            visible_clients: None,
            model_type: ModelType::OpenAi,
            base_url: "https://api.example.com".into(),
            use_full_url: false,
            api_key: Some("sk-test".into()),
            clear_credential: false,
            tooltip_data: "   ".into(),
            model_id: "gpt-5".into(),
            reasoning_effort: None,
            supported_reasoning_levels: None,
            openai_endpoint: OPENAI_RESPONSES_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: empty_object(),
            custom_headers_enabled: false,
            custom_headers: empty_object(),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: empty_object(),
            context_window_tokens: None,
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            preset_context: None,
            preset_effort: None,
            preset_fast: None,
        }
    }

    #[test]
    fn normalize_model_input_allows_empty_tooltip_and_trims_group_name() {
        let normalized = normalize_model_input(&sample_input()).expect("empty tooltip allowed");
        assert_eq!(normalized.tooltip_data, "");
        assert_eq!(normalized.group_name.as_deref(), Some("Custom Provider"));
    }

    #[test]
    fn normalize_model_input_trims_non_empty_tooltip_and_clears_blank_group_name() {
        let mut input = sample_input();
        input.group_name = Some("   ".into());
        input.tooltip_data = "  Main coding model  ".into();
        let normalized = normalize_model_input(&input).expect("valid input");
        assert_eq!(normalized.tooltip_data, "Main coding model");
        assert_eq!(normalized.group_name, None);
    }
}
