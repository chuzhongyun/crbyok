//! The system browser returns to a short-lived, loopback-only PKCE callback.
//! Tokens and the recovery secret never enter the renderer.
use super::{client::Endpoint, denied};
use crate::Result;
use axum::{extract::Query, routing::get, Router};
use parking_lot::Mutex;
use std::{sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::oneshot};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(serde::Deserialize)]
pub struct Challenge {
    pub id: Uuid,
    pub account_id: Uuid,
    pub epoch: u64,
    pub root: Option<[u8; 32]>,
    pub nonce: [u8; 32],
}
pub struct Auth {
    pub endpoint: Endpoint,
    pub token: Zeroizing<String>,
    pub challenge: Challenge,
}
pub enum State {
    Waiting,
    Reset,
    Ready(Box<Auth>),
    Failed,
}
pub struct Login {
    pub state: Arc<Mutex<State>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Login {
    fn drop(&mut self) {
        self.task.abort()
    }
}
#[derive(serde::Deserialize)]
struct Callback {
    code: String,
    state: String,
}
impl Login {
    pub async fn start(
        reset: Option<(crate::storage::Store, crate::storage::WebBinding)>,
    ) -> Result<(Self, String)> {
        let endpoint = Endpoint::configured()?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let host = listener.local_addr()?.to_string();
        let provider = web_identity::Provider::discover(
            endpoint.issuer.clone(),
            "desktop".into(),
            None,
            format!("http://{host}/callback"),
        )
        .await
        .map_err(|_| denied())?;
        let (url, pending) = provider.start();
        let (tx, rx) = oneshot::channel();
        let tx = Arc::new(Mutex::new(Some(tx)));
        let app = Router::new().route(
            "/callback",
            get(
                move |headers: axum::http::HeaderMap, Query(cb): Query<Callback>| async move {
                    if headers.get("host").and_then(|s| s.to_str().ok()) != Some(&host) {
                        return "Invalid callback";
                    }
                    if let Some(tx) = tx.lock().take() {
                        let _ = tx.send(cb);
                    }
                    "Return to CR BYOK to check your account."
                },
            ),
        );
        let state = Arc::new(Mutex::new(State::Waiting));
        let target = state.clone();
        let task = tokio::spawn(async move {
            let wait = async {
                let stop = tokio_util::sync::CancellationToken::new();
                let server = axum::serve(listener, app)
                    .with_graceful_shutdown(stop.clone().cancelled_owned());
                let receive = async {
                    let cb = rx.await;
                    stop.cancel();
                    cb
                };
                let (served, cb) =
                    tokio::join!(std::future::IntoFuture::into_future(server), receive);
                served?;
                let cb = cb.map_err(|_| denied())?;
                let (_, token) = provider
                    .exchange(pending, &cb.state, cb.code)
                    .await
                    .map_err(|_| denied())?;
                if let Some((store, b)) = reset {
                    if b.origin != endpoint.origin
                        || b.issuer != endpoint.issuer
                        || store.web_binding().await?.as_ref() != Some(&b)
                    {
                        return Err(denied());
                    }
                    let identity = super::Identity::load(&store, &b).await?;
                    endpoint.http.post(format!("{}/api/v1/desktop/trust/reset",endpoint.origin))
                        .bearer_auth(token.secret()).json(&serde_json::json!({"binding_id":b.id,"credential":identity.credential})).send().await.map_err(|_|denied())?.error_for_status().map_err(|_|denied())?;
                    super::binding::retire(&store, &b, false).await?;
                    return Ok(State::Reset);
                }
                let challenge = endpoint
                    .http
                    .post(format!("{}/api/v1/desktop/bindings", endpoint.origin))
                    .bearer_auth(token.secret())
                    .send()
                    .await
                    .map_err(|_| denied())?
                    .error_for_status()
                    .map_err(|_| denied())?
                    .json()
                    .await
                    .map_err(|_| denied())?;
                Ok::<_, crate::Error>(State::Ready(Box::new(Auth {
                    endpoint,
                    token: Zeroizing::new(token.secret().clone()),
                    challenge,
                })))
            };
            if let Ok(Ok(auth)) = tokio::time::timeout(Duration::from_secs(300), wait).await {
                let complete = matches!(auth, State::Reset);
                *target.lock() = auth;
                if complete {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(300)).await;
            }
            *target.lock() = State::Failed;
        });
        Ok((Self { state, task }, url))
    }
}
