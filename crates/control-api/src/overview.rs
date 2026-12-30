//! Overview dashboard aggregate DTOs.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Query parameters for `GET /overview`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewQuery {
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    /// JSON-encoded array of model IDs to filter by.
    pub model_hashes: Option<String>,
    pub bucket_ms: Option<i64>,
    /// Daily totals for the last year, without model details.
    pub calendar_only: Option<bool>,
    /// Home only. Include distinct Cursor runs and the latest real call per client.
    pub client_activity: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewMetrics {
    pub llm_calls: i64,
    pub successful_calls: i64,
    pub failed_calls: i64,
    pub token_usage: i64,
    pub prompt_tokens: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TokenUsageGranularity {
    Minute,
    Hour,
    Day,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewTokenUsageBucket {
    pub bucket_start_ms: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewObservedModel {
    pub model_hash: String,
    pub model_id: String,
    pub display_name: String,
    pub provider_type: String,
    pub provider_url: String,
    /// True when every recorded call for this model was a connectivity test (`model-test-*`).
    #[serde(default)]
    pub test_only: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Overview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_messages: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_calls: Option<Vec<crate::CallSummary>>,
    pub metrics: OverviewMetrics,
    pub token_usage_granularity: TokenUsageGranularity,
    pub token_usage_series: Vec<OverviewTokenUsageBucket>,
    #[serde(default)]
    pub observed_models: Vec<OverviewObservedModel>,
}
