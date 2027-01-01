use super::error::{ApiError, ApiResult};
use crate::control::{
    diagnostics::{self, Failure},
    ControlService,
};
use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, State},
    http::StatusCode,
    response::Response,
    routing::{get, post},
    Json, Router,
};
use control_api::*;

pub(super) fn router() -> Router<ControlService> {
    Router::new()
        .route("/diagnostics", get(download))
        .route("/diagnostics/capture", get(capture).post(update_capture))
        .route("/diagnostics/preview", post(preview))
        .route("/diagnostics/upload", post(upload))
        .route("/diagnostics/cancel", post(cancel))
        .layer(DefaultBodyLimit::max(32768))
        .layer(axum::middleware::map_response(
            |mut res: Response| async move {
                res.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
                res
            },
        ))
}
impl From<Failure> for ApiError {
    fn from(Failure(status, reason, delay): Failure) -> Self {
        let code = match status {
            400 | 413 => ControlErrorCode::InvalidRequest,
            409 | 410 => ControlErrorCode::Rejected,
            _ => ControlErrorCode::Unavailable,
        };
        Self::new(
            StatusCode::from_u16(status).expect("static status"),
            code,
            "Diagnostic request failed",
        )
        .with_details(serde_json::json!({"reason":reason,"retry_after_seconds":delay}))
    }
}

// JSON extractor messages may echo user-supplied content in the request log.
fn invalid(_: JsonRejection) -> Failure {
    Failure(400, "invalid_input", None)
}
async fn capture(State(service): State<ControlService>) -> Json<DiagnosticsCapture> {
    Json(service.capture.report().capture)
}
async fn update_capture(
    State(service): State<ControlService>,
    body: Result<Json<DiagnosticsCaptureInput>, JsonRejection>,
) -> ApiResult<Json<DiagnosticsCapture>> {
    let action = body.map_err(invalid)?.0.action;
    #[cfg(windows)]
    let start = matches!(action, CaptureAction::Start);
    if !service.capture.change(action) {
        return Err(Failure(409, "capture_state", None).into());
    }
    #[cfg(windows)]
    if start {
        service.capture.monitor(service.cursor_harness().clone());
    }
    Ok(capture(State(service)).await)
}
async fn download(service: State<ControlService>) -> ApiResult<Response> {
    Ok(diagnostics::download(service).await?)
}
async fn preview(
    State(service): State<ControlService>,
    body: Result<Json<DiagnosticsPreviewInput>, JsonRejection>,
) -> ApiResult<Json<DiagnosticsPreview>> {
    Ok(Json(
        service
            .diagnostics
            .prepare(&service, body.map_err(invalid)?.0)
            .await?,
    ))
}
async fn upload(
    State(service): State<ControlService>,
    body: Result<Json<DiagnosticsUploadInput>, JsonRejection>,
) -> ApiResult<Json<DiagnosticsUploadResult>> {
    Ok(Json(
        service
            .diagnostics
            .submit(service.store(), &body.map_err(invalid)?.preview_id)
            .await?,
    ))
}
async fn cancel(
    State(service): State<ControlService>,
    body: Result<Json<DiagnosticsCancelInput>, JsonRejection>,
) -> ApiResult<Json<DiagnosticsCancelResult>> {
    Ok(Json(service.diagnostics.cancel(body.map_err(invalid)?.0)))
}
