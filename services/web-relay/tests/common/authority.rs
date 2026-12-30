use axum::{routing::post, Json, Router};
use serde_json::Value;
use std::net::SocketAddr;
pub async fn start() -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/internal/v1/relay",
        post(|Json(v): Json<Value>| async move {
            if v["action"] == "consume" && v["ticket"] != hex::encode([42u8; 32]) {
                return "";
            }
            "11111111-1111-1111-1111-111111111111"
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}
