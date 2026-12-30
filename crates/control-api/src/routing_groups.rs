//! A routing group is a published virtual text model. It never owns a credential.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteEntry {
    Cursor,
    Codex,
    ClaudeCode,
    ClaudeDesktop,
    GrokCli,
    ExternalApi,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema, Default, Copy)]
#[serde(rename_all = "snake_case")]
pub enum RouteStrategy {
    #[default]
    Ordered,
    Manual,
    Rotate,
    Weighted,
    Quota,
    Usage,
    Drain,
    PaceDrain,
    Pace,
    Free,
    Fast,
    Cheap,
    Expiring,
    FreeCheap,
    Fit,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RouteAffinity {
    #[default]
    Auto,
    Session,
    Turn,
    Off,
    Strict,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(default)]
pub struct RouteRule {
    pub min_input: u64,
    pub max_input: u64,
    pub images: bool,
    pub effort: String,
    pub entry: Option<RouteEntry>,
    pub targets: Vec<String>,
    pub exclusive: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(default)]
pub struct RoutePolicy {
    pub note: String,
    pub pinned: bool,
    pub position: i64,
    pub affinity: RouteAffinity,
    pub rules: Vec<RouteRule>,
    pub pattern: String,
    pub rate_limited_last: bool,
    pub first_token_ms: u64,
    pub largest_context: bool,
    pub compact_at: u64,
    pub always_mask: bool,
    pub review_sensitive: bool,
    pub effort_levels: Vec<String>,
    pub classifier: String,
    pub wait_ms: u64,
    pub concurrency: u32,
    pub context: u64,
    pub output: u64,
    pub hide_members: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(default)]
pub struct RouteMemberOptions {
    pub accounts: Vec<String>,
    pub price_micros: Option<u64>,
    pub effort: String,
    pub effort_map: std::collections::BTreeMap<String, String>,
    pub source_group: String,
    pub source_revision: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(default)]
pub struct RouteFeatures {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub images: bool,
    pub tools: bool,
    pub effort: String,
}

fn unit_weight() -> u32 {
    1
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, JsonSchema)]
pub struct RoutingMember {
    #[serde(default = "unit_weight")]
    pub weight: u32,
    #[serde(default)]
    pub options: RouteMemberOptions,
    pub model_id: String,
    pub enabled: bool,
    /// Digest of the exact destination reviewed by the user.
    pub destination: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub struct RoutingGroup {
    #[serde(default)]
    pub strategy: RouteStrategy,
    #[serde(default)]
    pub policy: RoutePolicy,
    pub manual_target: Option<String>,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub revision: String,
    pub name: String,
    pub slug: String,
    pub enabled: bool,
    pub entries: Vec<RouteEntry>,
    pub members: Vec<RoutingMember>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct RoutingGroups {
    pub reserved_slugs: Vec<String>,
    pub items: Vec<RoutingGroup>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct RoutePreviewInput {
    #[serde(default)]
    pub test_member: Option<String>,
    pub group: RoutingGroup,
    pub entry: RouteEntry,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub tools: bool,
    #[serde(default)]
    pub images: bool,
    pub effort: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct RoutingRow {
    #[serde(default)]
    pub accounts: Vec<String>,
    #[serde(default)]
    pub matched_rule: Option<u32>,
    #[serde(default)]
    pub missing_metric: bool,
    pub accounts_ready: Option<u32>,
    pub accounts_total: Option<u32>,
    pub quota_percent: Option<u32>,
    pub quota_reset_ms: Option<i64>,
    pub rank: Option<u32>,
    pub model_id: String,
    pub label: String,
    pub host: String,
    pub destination: String,
    pub protocol: String,
    pub context: u64,
    pub cooldown_seconds: u64,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct RoutePreview {
    pub rows: Vec<RoutingRow>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub struct RouteStep {
    pub account_attempt: Option<u32>,
    pub model_id: String,
    pub label: String,
    pub reason: String,
    pub call_id: Option<String>,
    pub duration_ms: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub struct RouteTrace {
    #[serde(default)]
    pub features: Option<RouteFeatures>,
    pub request_id: String,
    pub group_id: String,
    pub group_name: String,
    pub slug: String,
    pub revision: String,
    pub entry: RouteEntry,
    pub test: bool,
    pub started_at_ms: i64,
    pub duration_ms: i64,
    pub status: String,
    pub steps: Vec<RouteStep>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct RouteHealth {
    #[serde(default)]
    pub versions: Vec<RoutingGroup>,
    pub rows: Vec<RoutingRow>,
    pub recent: Vec<RouteTrace>,
}

impl RouteMemberOptions {
    pub fn effort_for<'a>(&'a self, requested: &'a str) -> &'a str {
        if !self.effort.is_empty() {
            return &self.effort;
        }
        self.effort_map
            .get(requested)
            .map_or(requested, String::as_str)
    }
}
