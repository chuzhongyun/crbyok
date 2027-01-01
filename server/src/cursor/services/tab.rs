//! Implements Cursor tab metadata services.
use axum::{
    body::Body,
    extract::{Extension, State},
    http::{Request, Response},
    routing::on,
    Router,
};

use crate::{
    api::cursor::proxy,
    cursor::{protocol::routes::TAB_ROUTES, transport::TransportRegistry},
    Result,
};

pub fn router() -> Router<TransportRegistry> {
    TAB_ROUTES.into_iter().fold(Router::new(), |router, route| {
        router.route(route.path, on(route.method.method_filter(), forward))
    })
}

async fn forward(
    State(registry): State<TransportRegistry>,
    Extension(upstream): Extension<proxy::CursorProxy>,
    request: Request<Body>,
) -> Result<Response<Body>> {
    let settings = registry.store().tab_settings().await?;
    proxy::forward_tab(&upstream, request, &settings).await
}
