//! Wire-level JSON-RPC protocol types shared by desktop host and mobile clients.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Requests carrying large payloads run on dedicated per-request QUIC streams
/// so file transfers, image uploads, and diffs never block live chat streaming or approvals.
pub fn is_bulk_method(method: &str) -> bool {
    matches!(
        method,
        "files"
            | "read"
            | "diff"
            | "image"
            | "searchFiles"
            | "sendWithImages"
            | "history"
            | "skills"
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RpcMessage {
    Request {
        id: u64,
        m: String,
        #[serde(default)]
        p: Value,
    },
    Response {
        id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        r: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        e: Option<RpcError>,
    },
    Event {
        ev: String,
        d: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkDeviceInfo {
    pub device_id: String,
    pub name: String,
    pub protocol_version: u32,
    pub direct_only: bool,
    #[serde(default)]
    pub relays: Vec<String>,
    #[serde(default)]
    pub addrs: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkSessionState {
    Idle,
    Running,
    AwaitingInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkClientStatus {
    pub process_running: bool,
    pub last_disconnect_ms: Option<u64>,
    pub ready: bool,
    pub epoch: u64,
    pub id: String,
    pub label: String,
    pub supported: bool,
    pub enabled: bool,
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkChoiceOption {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkModelParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewTarget {
    pub path: String,
    pub revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkFileChange {
    pub path: String,
    pub revision: String,
    pub restorable: bool,
    pub kept_base: bool,
    pub matches_cursor: bool,
    pub kind: String,
    pub added_lines: usize,
    pub removed_lines: usize,
    #[serde(default)]
    pub diff: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkModelOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub reasoning_levels: Vec<String>,
    #[serde(default)]
    pub clients: Vec<String>,
    #[serde(default)]
    pub context_options: Vec<LinkChoiceOption>,
    #[serde(default)]
    pub effort_options: Vec<LinkChoiceOption>,
    #[serde(default)]
    pub supports_fast: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkWorkspace {
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub clients: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkContextUsage {
    pub used_tokens: u32,
    pub max_tokens: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkTurnMetrics {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    /// Throughput multiplied by 100 (e.g. 12521 => 125.21 tok/s) so `LinkTurnMetrics` stays `Eq`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tok_per_sec_x100: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSkill {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub folder_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkTask {
    pub id: String,
    pub shell: bool,
    pub queued: bool,
    pub can_stop: bool,
    pub label: String,
    pub since_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSessionSummary {
    pub workspace_paths: Vec<String>,
    pub pinned: bool,
    pub archived: bool,
    pub tasks: Vec<LinkTask>,
    pub hydrated: bool,
    pub session_id: String,
    pub client: String,
    pub workspace_path: Option<String>,
    pub title: String,
    pub state: LinkSessionState,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub pending_approvals: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_params: Option<LinkModelParams>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkStateSnapshot {
    #[serde(default)]
    pub clients: Vec<LinkClientStatus>,
    pub workspaces: Vec<LinkWorkspace>,
    pub sessions: Vec<LinkSessionSummary>,
    pub models: Vec<LinkModelOption>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkInteractionOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkInteractionQuestion {
    pub id: String,
    pub prompt: String,
    pub options: Vec<LinkInteractionOption>,
    pub allow_multiple: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPendingInteraction {
    pub interaction_id: String,
    pub turn_id: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub questions: Vec<LinkInteractionQuestion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkQuestionAnswer {
    pub question_id: String,
    #[serde(default)]
    pub selected_option_ids: Vec<String>,
    #[serde(default)]
    pub freeform_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LinkVerdict {
    Approve,
    Reject {
        #[serde(default)]
        reason: String,
    },
    Answers {
        answers: Vec<LinkQuestionAnswer>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkImageAttachment {
    pub mime_type: String,
    pub data_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkImagePreview {
    pub mime_type: String,
    pub data_b64: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkQueuedTurn {
    pub turn_id: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LinkSessionItem {
    User {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<LinkImagePreview>,
    },
    Thinking {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
    },
    Assistant {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        metrics: Option<LinkTurnMetrics>,
    },
    Tool {
        id: String,
        call_id: String,
        name: String,
        status: String,
        output: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        added_lines: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        removed_lines: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
    },
    Notice {
        id: String,
        text: String,
    },
}

impl LinkSessionItem {
    pub fn id(&self) -> &str {
        match self {
            Self::User { id, .. }
            | Self::Thinking { id, .. }
            | Self::Assistant { id, .. }
            | Self::Tool { id, .. }
            | Self::Notice { id, .. } => id,
        }
    }

    pub fn text_field(&self) -> Option<(&'static str, &str)> {
        match self {
            Self::User { text, .. }
            | Self::Thinking { text, .. }
            | Self::Assistant { text, .. }
            | Self::Notice { text, .. } => Some(("text", text.as_str())),
            Self::Tool { output, .. } => Some(("output", output.as_str())),
        }
    }

    pub fn append_text_field(&mut self, path: &str, suffix: &str) -> bool {
        match (self, path) {
            (Self::User { text, .. }, "text")
            | (Self::Thinking { text, .. }, "text")
            | (Self::Assistant { text, .. }, "text")
            | (Self::Notice { text, .. }, "text") => {
                text.push_str(suffix);
                true
            }
            (Self::Tool { output, .. }, "output") => {
                output.push_str(suffix);
                true
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkFileEntry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkGitDiff {
    pub workspace_path: String,
    pub branch: String,
    pub status_lines: Vec<String>,
    pub diff: String,
    pub truncated: bool,
}
