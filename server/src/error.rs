//! Defines the server-wide error type and error conversions.
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("provider error: {0}")]
    Provider(String),
    #[error("plugin account unavailable")]
    PluginResource,
    #[error("provider error: {message}")]
    Upstream {
        message: String,
        status: u16,
        delay: Option<std::time::Duration>,
    },
    #[error("store error: {0}")]
    Store(String),
    #[error("run was cancelled")]
    Cancelled,
    #[error("run not found: {0}")]
    RunNotFound(String),
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("database migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error(
        "database migration stage '{stage}' timed out after {timeout_seconds} seconds; close other CR BYOK processes and try again"
    )]
    MigrationTimeout { stage: String, timeout_seconds: u64 },
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("protobuf decode error: {0}")]
    Decode(#[from] prost::DecodeError),
    #[error("protobuf encode error: {0}")]
    Encode(#[from] prost::EncodeError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("request body exceeds the {0}-byte limit")]
    PayloadTooLarge(usize),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Config(_) => "config",
            Self::Protocol(_) => "protocol",
            Self::PluginResource | Self::Provider(_) | Self::Upstream { .. } => "provider",
            Self::Store(_) => "store",
            Self::Cancelled => "cancelled",
            Self::RunNotFound(_) => "run_not_found",
            Self::Database(_) => "database",
            Self::Migration(_) => "migration",
            Self::MigrationTimeout { .. } => "migration_timeout",
            Self::Http(_) => "http",
            Self::Decode(_) => "decode",
            Self::Encode(_) => "encode",
            Self::Json(_) => "json",
            Self::PayloadTooLarge(_) => "payload_too_large",
            Self::Io(_) => "io",
        }
    }
}

impl From<cursor_wire::Error> for Error {
    fn from(error: cursor_wire::Error) -> Self {
        match error {
            cursor_wire::Error::Protocol(message) => Self::Protocol(message),
            cursor_wire::Error::Decode(error) => Self::Decode(error),
            cursor_wire::Error::Encode(error) => Self::Encode(error),
            cursor_wire::Error::Json(error) => Self::Json(error),
        }
    }
}

impl From<run_core::Error> for Error {
    fn from(error: run_core::Error) -> Self {
        match error {
            run_core::Error::Protocol(message) => Self::Protocol(message),
            run_core::Error::Json(error) => Self::Json(error),
        }
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Config(_) | Self::Protocol(_) | Self::Decode(_) | Self::Json(_) => {
                StatusCode::BAD_REQUEST
            }
            Self::PayloadTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
            Self::RunNotFound(_) => StatusCode::NOT_FOUND,
            Self::PluginResource | Self::Provider(_) | Self::Upstream { .. } | Self::Http(_) => {
                StatusCode::BAD_GATEWAY
            }
            Self::Cancelled => StatusCode::CONFLICT,
            Self::Store(_)
            | Self::Database(_)
            | Self::Migration(_)
            | Self::MigrationTimeout { .. }
            | Self::Encode(_)
            | Self::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        // 所有回给 UI 的错误统一落日志,否则失败原因只出现在前端提示里。
        tracing::warn!(
            status = status.as_u16(),
            kind = %self.kind(),
            error = %self,
            "request failed"
        );
        let code = match status {
            StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE => "invalid_argument",
            StatusCode::NOT_FOUND => "not_found",
            StatusCode::CONFLICT => "aborted",
            StatusCode::BAD_GATEWAY => "unavailable",
            _ => "internal",
        };
        (
            status,
            Json(serde_json::json!({ "code": code, "message": self.to_string() })),
        )
            .into_response()
    }
}
