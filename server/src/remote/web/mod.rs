//! One authenticated presence connection per computer. Each browser receives
//! an independent, short-lived route after proving its registered identity.
pub(super) mod account;
mod approvals;
pub(super) mod binding;
mod client;
mod connection;
mod frames;
mod identity;
mod negotiate;
pub(super) mod presence;
mod rtc;
mod session;
use super::dispatch::Dispatcher;
use crate::{
    storage::{RemoteRelayMode, Store, WebBinding},
    Error, Result,
};
use client::Endpoint;
use identity::Identity;
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(super) fn denied() -> Error {
    Error::Config("Web remote authorization unavailable".into())
}
pub fn check_consent(mode: RemoteRelayMode, consent: bool) -> Result<()> {
    if mode == RemoteRelayMode::DirectOnly {
        return Err(Error::Config(
            "change direct-only policy before enabling Web remote".into(),
        ));
    }
    if !consent {
        return Err(Error::Config("explicit Web relay consent required".into()));
    }
    Ok(())
}
pub fn configured_origin() -> Option<String> {
    Endpoint::configured_origin().ok()
}
pub use control_api::WebAccountStatus as Status;
struct Context {
    store: Store,
    dispatch: Dispatcher,
    endpoint: Endpoint,
    binding: WebBinding,
    identity: Identity,
    online: AtomicBool,
    approvals: Mutex<approvals::Approvals>,
    active: Mutex<HashMap<Uuid, (String, CancellationToken)>>,
    stop: CancellationToken,
}
impl Context {
    fn disconnect(&self, id: Option<&str>) {
        for (key, (_, token)) in self.active.lock().iter() {
            if id.is_none_or(|id| key.to_string() == id) {
                token.cancel()
            }
        }
    }
}
pub(super) struct WebHost(Arc<Context>);
impl Drop for WebHost {
    fn drop(&mut self) {
        self.0.stop.cancel();
        self.0.disconnect(None);
    }
}
impl WebHost {
    pub async fn start(store: Store, dispatch: Dispatcher, binding: WebBinding) -> Result<Self> {
        let endpoint = Endpoint::configured()?;
        if endpoint.origin != binding.origin
            || endpoint.issuer != binding.issuer
            || binding.state != "active"
        {
            return Err(denied());
        }
        let identity = Identity::load(&store, &binding).await?;
        let ctx = Arc::new(Context {
            store,
            dispatch,
            identity,
            endpoint,
            binding,
            online: AtomicBool::new(false),
            approvals: Default::default(),
            active: Default::default(),
            stop: Default::default(),
        });
        tokio::spawn(presence::run(ctx.clone()));
        Ok(Self(ctx))
    }
    pub fn status(&self, status: &mut Status) {
        status.gateway_online = self.0.online.load(Ordering::Acquire);
        self.0.approvals.lock().status(status);
        status.connections = self
            .0
            .active
            .lock()
            .iter()
            .filter(|(_, (_, stop))| !stop.is_cancelled())
            .map(|(key, (name, _))| control_api::WebConnectionView {
                id: key.to_string(),
                name: name.clone(),
            })
            .collect();
    }
    pub fn decide(&self, input: control_api::WebBrowserDecision) -> Result<()> {
        self.0
            .approvals
            .lock()
            .decide(input, &self.0.identity.signing)
    }
    pub fn revoke(&self, id: String) -> Result<()> {
        self.0.approvals.lock().revoke(id)
    }
    pub fn disconnect(&self, id: Option<&str>) {
        self.0.disconnect(id)
    }
}
