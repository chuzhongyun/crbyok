//! Provider call inspection records.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Query accepted by `GET /calls`.
///
/// Ordering is `(created_at_ms DESC, call_id DESC)`; `cursor` is the opaque
/// `next_cursor` from the previous page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallListQuery {
    pub limit: Option<u32>,
    pub cursor: Option<String>,
    /// Filter by the unique model hash recorded on the call (built-in hash or `plugin:...`).
    pub model_hash: Option<String>,
    /// Filter by run status, e.g. `completed`, `error`, `running`, or `cancelled`.
    pub status: Option<String>,
    /// Inclusive lower bound on `created_at_ms`.
    pub from_ms: Option<i64>,
    /// Exclusive upper bound on `created_at_ms`.
    pub to_ms: Option<i64>,
}

/// One provider call as shown in a list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CallSummary {
    pub call_kind: String,
    pub route: String,
    pub call_id: String,
    pub run_id: String,
    pub conversation_id: String,
    pub provider_call_index: i64,
    pub model_hash: Option<String>,
    pub provider_type: String,
    pub provider_url: String,
    pub request_type: String,
    pub request_url: String,
    pub model_id: String,
    pub display_name: String,
    pub reasoning_effort: Option<String>,
    pub fast: Option<bool>,
    pub status: String,
    pub finish_reason: Option<String>,
    pub created_at_ms: i64,
    pub request_started_at_ms: Option<i64>,
    pub response_headers_at_ms: Option<i64>,
    pub first_event_at_ms: Option<i64>,
    pub first_text_at_ms: Option<i64>,
    pub first_valid_response_at_ms: Option<i64>,
    pub finished_at_ms: Option<i64>,
    pub queue_ms: Option<i64>,
    pub ttfb_ms: Option<i64>,
    pub ttft_ms: Option<i64>,
    pub ttfr_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    pub message_count: i64,
    pub tool_count: i64,
    pub request_bytes: Option<i64>,
    pub response_bytes: i64,
    pub stream_event_count: i64,
    pub http_status: Option<i64>,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    pub detailed: bool,
}

/// One page of calls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CallPage {
    pub items: Vec<CallSummary>,
    pub next_cursor: Option<String>,
}

/// Exact request bytes the provider received.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CallRequest {
    pub headers: Value,
    pub body: Value,
    pub byte_count: i64,
}

/// One recorded response chunk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallResponseChunk {
    pub seq: i64,
    pub received_offset_ms: i64,
    pub data: String,
    pub byte_count: i64,
}

/// Query accepted by `GET /calls/{call_id}/response` for bounded chunk loading.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallResponseQuery {
    pub offset: Option<u32>,
    pub limit: Option<u32>,
}

/// Body of `GET /calls/{call_id}/response`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallResponse {
    pub chunks: Vec<CallResponseChunk>,
    pub total_chunks: i64,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CursorTraceSummary {
    pub request_id: String,
    pub conversation_id: Option<String>,
    pub route: String,
    pub model_id: Option<String>,
    pub status: String,
    pub request_bytes: i64,
    pub response_bytes: i64,
    pub response_event_count: i64,
    pub http_status: Option<i64>,
    pub received_at_ms: i64,
    pub first_response_at_ms: Option<i64>,
    pub finished_at_ms: Option<i64>,
    pub error_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CursorTraceArtifact {
    pub seq: i64,
    pub artifact_type: String,
    pub source: String,
    pub metadata: Value,
    pub created_at_ms: i64,
    pub byte_count: i64,
    pub encoding: String,
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CursorTraceDetail {
    pub trace: CursorTraceSummary,
    pub artifacts: Vec<CursorTraceArtifact>,
}
