pub mod authority;
pub mod config;
mod limits;
mod metrics;
mod relay;
mod routes;

use axum::{
    extract::{ws::WebSocketUpgrade, ConnectInfo, State},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use config::Config;
use std::{
    net::SocketAddr,
    sync::{atomic::Ordering::Relaxed, Arc},
};
use tokio_util::sync::CancellationToken;

struct Gateway {
    cfg: Config,
    shutdown: CancellationToken,
    routes: routes::Routes,
    limits: limits::Admissions,
    metrics: metrics::Metrics,
}
pub fn router(cfg: Config, shutdown: CancellationToken) -> Router {
    let state = Arc::new(Gateway {
        cfg,
        shutdown,
        routes: Default::default(),
        limits: Default::default(),
        metrics: Default::default(),
    });
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route(
            "/metrics",
            get(|State(g): State<Arc<Gateway>>| async move {
                g.metrics.render(g.routes.len(), g.limits.active())
            }),
        )
        .route("/v1/desktop", get(upgrade))
        .route("/v1/browser", get(upgrade))
        .with_state(state)
}
async fn upgrade(
    State(g): State<Arc<Gateway>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let browser = uri.path() == "/v1/browser";
    let mut origins = headers.get_all("origin").iter();
    let valid_origin = if browser {
        origins
            .next()
            .is_some_and(|o| o.as_bytes() == g.cfg.origin.as_bytes())
            && origins.next().is_none()
    } else {
        origins.next().is_none()
    };
    if !valid_origin || uri.query().is_some() || g.shutdown.is_cancelled() {
        g.metrics.rejected.fetch_add(1, Relaxed);
        return StatusCode::FORBIDDEN.into_response();
    }
    // A trusted loopback reverse proxy must overwrite this header. Never
    // trust a client-supplied X-Forwarded-For chain.
    let source = if g.cfg.behind_local_proxy {
        let mut values = headers.get_all("x-real-ip").iter();
        let Some(ip) = values.next().and_then(|h| h.to_str().ok()?.parse().ok()) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if !peer.ip().is_loopback() || values.next().is_some() {
            return StatusCode::FORBIDDEN.into_response();
        }
        ip
    } else {
        peer.ip()
    };
    let Some(permit) = g.limits.enter(source, &g.cfg) else {
        g.metrics.rejected.fetch_add(1, Relaxed);
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    ws.max_message_size(limits::MAX_FRAME).max_frame_size(limits::MAX_FRAME)
        .read_buffer_size(8192).write_buffer_size(0).max_write_buffer_size(2*limits::MAX_FRAME)
        .on_upgrade(move |socket|async move{
            tokio::select!{
                biased;
                _=g.shutdown.cancelled()=>{},
                ok=relay::serve(&g,socket,permit,browser)=>if ok.is_none(){g.metrics.rejected.fetch_add(1,Relaxed);},
            }
        })
}
