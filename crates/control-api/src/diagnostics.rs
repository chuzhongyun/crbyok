//! Local diagnostic snapshots. No endpoint accepts an upload URL or file path.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsPreviewInput {
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub include_crash_summaries: bool,
    pub locale: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
pub struct DiagnosticFile {
    pub name: String,
    pub bytes: usize,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
pub struct DiagnosticsPreview {
    pub preview_id: String,
    pub expires_in_seconds: u64,
    pub destination_host: String,
    pub files: Vec<DiagnosticFile>,
    pub zip_bytes: usize,
    pub source_log_count: usize,
    pub event_count: usize,
    pub included_count: usize,
    pub omitted_count: usize,
    pub warnings: Vec<String>,
    pub sanitized_note: String,
    pub capture: DiagnosticsCapture,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsUploadInput {
    pub preview_id: String,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone)]
pub struct DiagnosticsUploadResult {
    pub report_id: String,
    pub zip_bytes: usize,
    pub file_count: usize,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticsCancelAction {
    Stop,
    Discard,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsCancelInput {
    pub preview_id: String,
    pub action: DiagnosticsCancelAction,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticsCancelState {
    Discarded,
    Stopping,
    Unknown,
    Accepted,
}

#[derive(Serialize, Deserialize, JsonSchema)]
pub struct DiagnosticsCancelResult {
    pub state: DiagnosticsCancelState,
    pub report_id: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticsCaptureInput {
    pub action: CaptureAction,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptureAction {
    Start,
    Stop,
    Discard,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureState {
    #[default]
    Recent,
    Recording,
    Finished,
}

#[derive(Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum CursorFinding {
    NoTraffic,
    CatalogOnly,
    EmptyCatalog,
    CatalogFailed,
    Passthrough,
    UnknownModel,
    ProtocolError,
    UpstreamError,
    LocalFailure,
    LocalCompleted,
    Incomplete,
    HttpFallback,
    Truncated,
}

#[derive(Serialize, Deserialize, JsonSchema, Default, Clone, Debug)]
pub struct DiagnosticsCapture {
    pub state: CaptureState,
    pub duration_ms: u64,
    pub event_count: usize,
    pub catalog_responses: usize,
    pub inference_requests: usize,
    pub local_routes: usize,
    pub model_attempts: usize,
    pub official_routes: usize,
    pub findings: Vec<CursorFinding>,
}
