//! Stable error envelope shared by every v2 endpoint.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Machine-readable error codes. Callers branch on these values; the message
/// is for humans and may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ControlErrorCode {
    /// The request body or query did not satisfy the contract.
    InvalidRequest,
    /// The control session token is missing, expired, or wrong.
    Unauthorized,
    /// The caller expected a different revision than the one stored.
    RevisionConflict,
    /// The addressed record does not exist.
    NotFound,
    /// The operation is not available in the current run mode.
    Unavailable,
    /// The backend refused to store or act on the request.
    Rejected,
    /// The backend failed unexpectedly.
    Internal,
}

impl ControlErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::Unauthorized => "unauthorized",
            Self::RevisionConflict => "revision_conflict",
            Self::NotFound => "not_found",
            Self::Unavailable => "unavailable",
            Self::Rejected => "rejected",
            Self::Internal => "internal",
        }
    }
}

/// Body of every non-2xx v2 response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ControlError {
    pub code: ControlErrorCode,
    pub message: String,
    /// Correlates the error with the request log. Also returned as
    /// `x-request-id` on successes.
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// Error envelope wrapper so a stable `error` key can grow new siblings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ControlErrorEnvelope {
    pub error: ControlError,
}

impl ControlErrorEnvelope {
    pub fn new(
        code: ControlErrorCode,
        message: impl Into<String>,
        request_id: impl Into<String>,
    ) -> Self {
        Self {
            error: ControlError {
                code,
                message: message.into(),
                request_id: request_id.into(),
                details: None,
            },
        }
    }

    pub fn request_id(&self) -> &str {
        &self.error.request_id
    }
}
