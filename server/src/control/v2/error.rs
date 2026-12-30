//! Stable error envelope and request correlation for the v2 API.
use axum::{
    extract::{rejection::JsonRejection, FromRequest, Query, Request},
    http::{header::CONTENT_TYPE, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use control_api::{ControlErrorCode, ControlErrorEnvelope};
use serde::de::DeserializeOwned;

// Correlates an error body with the response header and the server log.
//
// The middleware runs the whole nested v2 router inside this scope, so both
// hand-written errors and extractor rejections pick up the same id.
tokio::task_local! {
    static REQUEST_ID: String;
}

pub(super) async fn with_request_id(request: Request, next: Next) -> Response {
    let request_id = uuid::Uuid::new_v4().to_string();
    let header = HeaderValue::from_str(&request_id).expect("a UUID is a valid header value");
    let mut response = REQUEST_ID.scope(request_id, next.run(request)).await;
    response.headers_mut().insert("x-request-id", header);
    response
}

pub(super) type ApiResult<T> = Result<T, ApiError>;

/// One non-2xx response in the shape every v2 client understands.
pub(super) struct ApiError {
    status: StatusCode,
    code: ControlErrorCode,
    message: String,
    details: Option<serde_json::Value>,
}

impl ApiError {
    pub(super) fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
    pub(super) fn new(
        status: StatusCode,
        code: ControlErrorCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            details: None,
        }
    }

    pub(super) fn invalid(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            ControlErrorCode::InvalidRequest,
            message,
        )
    }

    pub(super) fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, ControlErrorCode::NotFound, message)
    }

    pub(super) fn revision_conflict(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            ControlErrorCode::RevisionConflict,
            message,
        )
    }
}

impl From<crate::Error> for ApiError {
    fn from(error: crate::Error) -> Self {
        use crate::Error;
        match error {
            Error::Config(message) | Error::Protocol(message) => Self::invalid(message),
            Error::Decode(error) => Self::invalid(error.to_string()),
            Error::Json(error) => Self::invalid(error.to_string()),
            Error::PayloadTooLarge(limit) => Self::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                ControlErrorCode::InvalidRequest,
                format!("request body exceeds the {limit}-byte limit"),
            ),
            Error::RunNotFound(message) => Self::not_found(message),
            Error::Cancelled => Self::new(
                StatusCode::CONFLICT,
                ControlErrorCode::Rejected,
                "run was cancelled",
            ),
            Error::Provider(message) => Self::new(
                StatusCode::BAD_GATEWAY,
                ControlErrorCode::Unavailable,
                message,
            ),
            Error::Http(error) => Self::new(
                StatusCode::BAD_GATEWAY,
                ControlErrorCode::Unavailable,
                error.to_string(),
            ),
            other => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                ControlErrorCode::Internal,
                other.to_string(),
            ),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let request_id = REQUEST_ID
            .try_with(Clone::clone)
            .unwrap_or_else(|_| uuid::Uuid::new_v4().to_string());
        tracing::warn!(
            status = %self.status,
            code = self.code.as_str(),
            request_id = %request_id,
            "control v2 request failed: {}",
            self.message
        );
        let mut envelope = ControlErrorEnvelope::new(self.code, self.message, request_id);
        envelope.error.details = self.details;
        let body = serde_json::to_vec(&envelope).expect("control error serializes");
        (
            self.status,
            [(CONTENT_TYPE, HeaderValue::from_static("application/json"))],
            body,
        )
            .into_response()
    }
}

/// `Json` extractor that reports malformed bodies through [`ApiError`].
pub(super) struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(json_rejection(rejection)),
        }
    }
}

fn json_rejection(rejection: JsonRejection) -> ApiError {
    ApiError::new(
        rejection.status(),
        ControlErrorCode::InvalidRequest,
        rejection.body_text(),
    )
}

/// `Query` extractor that reports malformed query strings through [`ApiError`].
pub(super) struct ApiQuery<T>(pub T);

impl<S, T> FromRequest<S> for ApiQuery<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Query::<T>::from_request(request, state).await {
            Ok(Query(value)) => Ok(Self(value)),
            Err(rejection) => Err(ApiError::new(
                rejection.status(),
                ControlErrorCode::InvalidRequest,
                rejection.body_text(),
            )),
        }
    }
}
