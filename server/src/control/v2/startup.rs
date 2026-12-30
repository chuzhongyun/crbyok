//! Per-process recovery barriers. A token is signalled once, after its owner
//! finishes reconciliation (including a recoverable failure).
use std::time::Duration;

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::Response,
};
use control_api::ControlErrorCode;
use tokio_util::sync::CancellationToken;

use super::error::{ApiError, ApiResult};

#[derive(Clone, Default)]
pub(crate) struct Startup {
    pub history: Option<CancellationToken>,
    pub history_failed: CancellationToken,
    pub cursor: CancellationToken,
    pub clients: CancellationToken,
    pub remote: CancellationToken,
    pub stopping: CancellationToken,
}

impl Startup {
    pub(crate) fn recovering(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|ready| !ready.is_cancelled())
    }

    fn config_read(path: &str) -> bool {
        matches!(
            path,
            "/meta"
                | "/providers"
                | "/plugins"
                | "/models"
                | "/routing-groups"
                | "/settings/sidebar-clients"
                | "/settings/model-display"
                | "/settings/desktop"
                | "/settings/run-mode"
                | "/settings/ports"
                | "/settings/observability"
                | "/settings/default-headers"
                | "/settings/cursor-errors"
                | "/settings/redaction"
                | "/settings/external-api"
        )
    }

    async fn wait_for(&self, path: &str, read: bool) {
        if path.starts_with("/harness/cursor/")
            || matches!(path, "/settings/tab" | "/settings/proxy")
        {
            self.cursor.cancelled().await;
        } else if path.starts_with("/harness/")
            || (!read
                && matches!(
                    path.split('/').nth(1),
                    Some("providers" | "models" | "plugins")
                ))
        {
            self.clients.cancelled().await;
        } else if path.starts_with("/remote/") {
            self.remote.cancelled().await;
        } else if path.starts_with("/diagnostics")
            || (!read && (path.starts_with("/storage/") || path == "/settings/ports"))
        {
            self.cursor.cancelled().await;
            self.clients.cancelled().await;
            self.remote.cancelled().await;
        }
    }
}

pub(super) async fn guard(
    State(startup): State<Startup>,
    request: Request,
    next: Next,
) -> ApiResult<Response> {
    let read = matches!(*request.method(), Method::GET | Method::HEAD);
    // Only explicitly configuration-backed reads may run against the
    // partially opened store. This also covers a failed history preflight.
    if startup.recovering() && (!read || !Startup::config_read(request.uri().path())) {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ControlErrorCode::Unavailable,
            "History is unavailable",
        )
        .with_details(serde_json::json!({"reason":"startup"})));
    }
    // Never hold a mutation to replay it after recovery. A read may briefly
    // wait, but cannot manufacture an "off" snapshot or block shutdown.
    let ready = {
        let wait = startup.wait_for(request.uri().path(), read);
        tokio::select! {
            biased;
            _ = startup.stopping.cancelled() => false,
            _ = wait => true,
            _ = std::future::ready(()), if !read => false,
            _ = tokio::time::sleep(Duration::from_secs(5)) => false,
        }
    };
    if !ready {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ControlErrorCode::Unavailable,
            "Service is starting or stopping",
        )
        .with_details(serde_json::json!({"reason":"startup"})));
    }
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, middleware, routing::any, Router};
    use tower::ServiceExt;

    fn router(startup: Startup) -> Router {
        let inner = Router::new()
            .route("/{*path}", any(|| async { "ready" }))
            .layer(middleware::from_fn_with_state(startup, guard))
            .layer(middleware::from_fn(super::super::error::with_request_id));
        Router::new().nest("/v2", inner)
    }

    async fn call(router: &Router, method: Method, path: &str) -> StatusCode {
        let request = Request::builder()
            .method(method)
            .uri(format!("/v2{path}"))
            .body(Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert!(response.headers().contains_key("x-request-id"));
        response.status()
    }

    #[tokio::test]
    async fn config_reads_do_not_wait_for_history_and_mutations_are_never_replayed() {
        let ready = CancellationToken::new();
        let startup = Startup {
            history: Some(ready.clone()),
            ..Default::default()
        };
        let app = router(startup.clone());
        for path in [
            "/meta",
            "/settings/sidebar-clients",
            "/settings/model-display",
            "/plugins",
            "/routing-groups",
            "/providers",
            "/models",
        ] {
            assert_eq!(call(&app, Method::GET, path).await, StatusCode::OK);
        }
        for path in ["/calls", "/overview", "/routing-groups/id/health"] {
            assert_eq!(
                call(&app, Method::GET, path).await,
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        assert_eq!(
            call(&app, Method::PUT, "/settings/desktop").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        ready.cancel();
        assert_eq!(call(&app, Method::GET, "/overview").await, StatusCode::OK);
        assert_eq!(
            call(&app, Method::PUT, "/settings/desktop").await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn reads_are_independent_and_writes_are_never_queued() {
        let startup = Startup::default();
        let app = router(startup.clone());
        for path in [
            "/meta",
            "/overview",
            "/providers",
            "/settings/sidebar-clients",
        ] {
            assert_eq!(call(&app, Method::GET, path).await, StatusCode::OK);
        }
        let status = call(&app, Method::GET, "/harness/cursor/status");
        tokio::pin!(status);
        assert!(futures_util::poll!(&mut status).is_pending());
        for path in [
            "/harness/cursor/enabled",
            "/models/a",
            "/remote/settings",
            "/storage/import/archive",
        ] {
            let write = call(&app, Method::PUT, path);
            tokio::pin!(write);
            assert_eq!(
                futures_util::poll!(&mut write),
                std::task::Poll::Ready(StatusCode::SERVICE_UNAVAILABLE)
            );
        }
        startup.cursor.cancel();
        assert_eq!(status.await, StatusCode::OK);
        assert_eq!(
            call(&app, Method::PUT, "/harness/cursor/enabled").await,
            StatusCode::OK
        );
        startup.clients.cancel();
        assert_eq!(call(&app, Method::POST, "/models").await, StatusCode::OK);
        assert_eq!(
            call(&app, Method::POST, "/storage/import/archive").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        startup.remote.cancel();
        assert_eq!(
            call(&app, Method::POST, "/storage/import/archive").await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn shutdown_wakes_pending_reads() {
        let startup = Startup::default();
        let app = router(startup.clone());
        let status = call(&app, Method::GET, "/remote/status");
        tokio::pin!(status);
        assert!(futures_util::poll!(&mut status).is_pending());
        startup.stopping.cancel();
        assert_eq!(status.await, StatusCode::SERVICE_UNAVAILABLE);
    }
}
