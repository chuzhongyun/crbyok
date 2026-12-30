//! Storage quota, retention, pinning, persisted background jobs, and export/import DTOs.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatisticsStorage {
    pub call_count: i64,
    pub trace_count: i64,
    #[serde(default)]
    pub detailed_call_count: i64,
    #[serde(default)]
    pub detail_bytes: i64,
    #[serde(default)]
    pub trace_artifact_bytes: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatisticsStorageScope {
    #[default]
    Details,
    All,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClearStatisticsStorageInput {
    #[serde(default)]
    pub scope: StatisticsStorageScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageReport {
    pub file_bytes: i64,
    pub database_bytes: i64,
    pub wal_bytes: i64,
    pub shm_bytes: i64,
    pub page_size: i64,
    pub page_count: i64,
    pub freelist_count: i64,
    pub auto_vacuum: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageTableItem {
    pub name: String,
    pub bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StorageTableUsage {
    Ready { tables: Vec<StorageTableItem> },
    TooLarge { page_count: i64, page_bytes: i64 },
    Unsupported,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StorageConversationSort {
    #[default]
    UpdatedDesc,
    SizeDesc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StorageConversationFilter {
    #[default]
    All,
    Unpinned,
    Pinned,
    Stale30d,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<StorageConversationSort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<StorageConversationFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversation {
    pub conversation_id: String,
    pub active_run_id: Option<String>,
    pub pinned: bool,
    pub message_count: i64,
    pub payload_bytes: i64,
    #[serde(default)]
    pub attachment_bytes: i64,
    pub run_count: i64,
    pub last_active_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationList {
    pub items: Vec<StorageConversation>,
    #[serde(default)]
    pub total_count: i64,
    #[serde(default)]
    pub filtered_count: i64,
    #[serde(default)]
    pub total_bytes: i64,
    #[serde(default)]
    pub total_attachment_bytes: i64,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationPreviewMessage {
    pub role: String,
    pub text: String,
    pub tool_call_count: usize,
    pub image_count: usize,
    pub image_bytes: usize,
    pub truncated_text: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationPreview {
    pub conversation_id: String,
    pub active_run_id: Option<String>,
    pub pinned: bool,
    pub message_count: i64,
    pub payload_bytes: i64,
    pub attachment_bytes: i64,
    pub run_count: i64,
    pub last_active_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    pub total_checkpoint_messages: usize,
    pub messages: Vec<StorageConversationPreviewMessage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PinConversationInput {
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationIdsInput {
    pub conversation_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationSize {
    pub conversation_id: String,
    pub bytes: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationSizeList {
    pub items: Vec<StorageConversationSize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageConversationBytes {
    pub bytes: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoragePruneMode {
    Delete,
    Truncate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoragePruneInput {
    pub conversation_ids: Vec<String>,
    pub mode: StoragePruneMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoragePruneDisposition {
    Deleted,
    Truncated,
    SkippedActiveRun,
    SkippedNotExpired,
    SkippedPendingToolRound,
    SkippedMissingBlob,
    SkippedUnreadable,
    SkippedMissing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoragePruneOutcome {
    pub conversation_id: String,
    pub disposition: StoragePruneDisposition,
    pub removed_messages: i64,
    pub removed_checkpoints: i64,
    pub removed_runs: i64,
    pub removed_objects: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoragePruneResult {
    pub outcomes: Vec<StoragePruneOutcome>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageMaintainInput {
    #[serde(default)]
    pub convert_auto_vacuum: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum StorageVacuumSkip {
    DiskSpace {
        required_bytes: i64,
        available_bytes: i64,
    },
    NotRequested,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageMaintenanceStatus {
    pub auto_vacuum: i64,
    pub removed_objects: i64,
    pub removed_object_bytes: i64,
    pub page_count_before: i64,
    pub page_count_after: i64,
    pub freelist_before: i64,
    pub freelist_after: i64,
    pub vacuum_skipped: Option<StorageVacuumSkip>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageRetention {
    pub enabled: bool,
    pub retention_days: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuotaLevel {
    Normal,
    Elevated,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QuotaStatus {
    pub enabled: bool,
    pub configured_limit_bytes: Option<i64>,
    pub limit_bytes: i64,
    pub used_bytes: i64,
    pub object_bytes: i64,
    pub cache_bytes: i64,
    pub database_bytes: i64,
    #[serde(default)]
    pub local_models_bytes: i64,
    #[serde(default)]
    pub plugins_bytes: i64,
    #[serde(default)]
    pub logs_bytes: i64,
    #[serde(default)]
    pub config_bytes: i64,
    #[serde(default)]
    pub reclaimable_bytes: i64,
    pub free_bytes: Option<i64>,
    pub suggested_limit_bytes: i64,
    pub level: QuotaLevel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClearLogsResult {
    pub removed_files: i64,
    pub removed_bytes: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StorageQuotaInput {
    pub limit_bytes: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StorageJobKind {
    Cleanup,
    Maintain,
    Verify,
    ResetRuntime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StorageJobStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StorageJob {
    pub job_id: String,
    pub kind: StorageJobKind,
    pub status: StorageJobStatus,
    pub progress_percent: i64,
    pub summary: String,
    pub result_json: Option<Value>,
    pub error_message: Option<String>,
    pub created_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub finished_at_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StorageJobList {
    pub items: Vec<StorageJob>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartStorageJobInput {
    pub kind: StorageJobKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StorageAuditEvent {
    pub event_id: i64,
    pub at_ms: i64,
    pub trigger: String,
    pub action: String,
    pub category: String,
    pub bytes: i64,
    pub detail: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StorageAuditEventList {
    pub items: Vec<StorageAuditEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuntimeResetResult {
    pub scheduled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArchiveImportResult {
    pub models_imported: usize,
    pub models_skipped: usize,
    pub settings_imported: bool,
    pub conversations_imported: usize,
    pub attachments_imported: usize,
    pub credential_required_count: usize,
    pub warnings: Vec<String>,
}
