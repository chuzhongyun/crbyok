//! Top-level desktop remote-control service: owns `RemoteHost`, `CursorRemoteBridge`,
//! `RemoteNotifier`, and synchronizes the local MITM proxy's `remote_enabled` toggle.
pub mod access;
mod bridge;
mod changes;
pub mod dispatch;
mod host;
mod metrics;
mod notify;
mod tasks;
pub mod web;
mod workspace;

use std::sync::Arc;

use control_api::HarnessClient;
use tokio::sync::Mutex;

use crate::{
    cursor::remote_host::RemoteHostRpc,
    local_app::CursorHarness,
    network::NetworkClients,
    plugin::PluginRegistry,
    storage::{
        RemoteControlSettings, RemoteDeviceRecord, RemoteNotifySettings, RemoteNotifySettingsInput,
        RemoteRelayMode, Store,
    },
    Error, Result,
};

pub use bridge::{CursorRemoteBridge, RemoteAuditEntry};
pub use host::{ActivePairingQr, ConnectedPhoneView, PendingPairingView, RemoteHost};
pub use notify::{NotifyKind, RemoteNotifier};

#[derive(Clone, Debug)]
pub struct RemoteDeviceStatusView {
    pub device: RemoteDeviceRecord,
    pub online: bool,
    pub away: bool,
    pub path_kind: Option<remote_link::PathKind>,
    pub rtt_ms: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct RemoteClientStatusView {
    pub id: HarnessClient,
    pub supported: bool,
    pub enabled: bool,
    pub connected: bool,
}

#[derive(Clone, Debug)]
pub struct RemoteStatusSnapshot {
    pub enabled: bool,
    pub running: bool,
    pub clients: Vec<RemoteClientStatusView>,
    pub device_id: String,
    pub fingerprint: String,
    pub relays: Vec<String>,
    pub direct_addrs: Vec<String>,
    pub active_qr: Option<ActivePairingQr>,
    pub pending_pairing: Option<PendingPairingView>,
    pub devices: Vec<RemoteDeviceStatusView>,
    pub audit_log: Vec<RemoteAuditEntry>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AppliedNetworkConfig {
    lan_discovery: bool,
    device_name: String,
    relay_mode: RemoteRelayMode,
    custom_relay_url: String,
    direct_udp_port: u16,
    public_address: String,
}

impl From<&RemoteControlSettings> for AppliedNetworkConfig {
    fn from(s: &RemoteControlSettings) -> Self {
        Self {
            lan_discovery: s.lan_discovery,
            device_name: s.device_name.clone(),
            relay_mode: s.relay_mode,
            custom_relay_url: s.custom_relay_url.clone(),
            direct_udp_port: s.direct_udp_port,
            public_address: s.public_address.clone(),
        }
    }
}

pub fn is_remote_client_supported(client: HarnessClient) -> bool {
    matches!(client, HarnessClient::Cursor)
}

pub fn remote_client_wire_id(client: HarnessClient) -> &'static str {
    match client {
        HarnessClient::Cursor => "cursor",
        HarnessClient::Codex => "codex",
        HarnessClient::ClaudeCode => "claude_code",
        HarnessClient::ClaudeDesktop => "claude_desktop",
    }
}

pub fn remote_client_label(client: HarnessClient) -> &'static str {
    match client {
        HarnessClient::Cursor => "Cursor",
        HarnessClient::Codex => "Codex",
        HarnessClient::ClaudeCode => "Claude Code",
        HarnessClient::ClaudeDesktop => "Claude Desktop",
    }
}

pub fn parse_remote_client_id(raw: &str) -> Option<HarnessClient> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cursor" => Some(HarnessClient::Cursor),
        "codex" => Some(HarnessClient::Codex),
        "claude_code" | "claudecode" | "claude-code" => Some(HarnessClient::ClaudeCode),
        "claude_desktop" | "claude-desktop" => Some(HarnessClient::ClaudeDesktop),
        _ => None,
    }
}

#[derive(Clone)]
pub struct RemoteService {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    plugins: PluginRegistry,
    cursor_harness: CursorHarness,
    remote_host_rpc: RemoteHostRpc,
    notifier: RemoteNotifier,
    state: Mutex<RuntimeState>,
    operations: Mutex<()>,
}

struct Shared {
    dispatch: dispatch::Dispatcher,
    _watcher: tokio_util::sync::DropGuard,
}
#[derive(Default)]
struct RuntimeState {
    shared: Option<Shared>,
    web: Option<web::WebHost>,
    login: Option<web::account::Login>,
    host: Option<RemoteHost>,
    applied_network: Option<AppliedNetworkConfig>,
    last_error: Option<String>,
}

impl RemoteService {
    pub fn new(
        store: Store,
        plugins: PluginRegistry,
        clients: NetworkClients,
        cursor_harness: CursorHarness,
        remote_host_rpc: RemoteHostRpc,
    ) -> Self {
        let notifier = RemoteNotifier::new(store.clone(), clients);
        Self {
            inner: Arc::new(Inner {
                store,
                plugins,
                cursor_harness,
                remote_host_rpc,
                notifier,
                state: Mutex::new(RuntimeState::default()),
                operations: Mutex::new(()),
            }),
        }
    }

    pub async fn reconcile_on_startup(&self) {
        let _op = self.inner.operations.lock().await;
        let _ = crate::secrets::delete_blocking(
            self.inner.store.secrets(),
            crate::secrets::REMOTE_WEB_KEY_ACCOUNT.into(),
        )
        .await;
        web::binding::retry(self.inner.store.clone());
        if let Ok(Some(b)) = self.inner.store.web_binding().await {
            if b.state == "pending" && self.check_web(true).await.is_ok() {
                web::presence::reconcile_pending(self.clone(), b);
            }
        }
        if let Err(error) = self.reconcile().await {
            tracing::warn!(%error,"remote startup incomplete");
        }
    }
    async fn reconcile(&self) -> Result<()> {
        let settings = self.settings().await?;
        self.apply_settings(settings).await
    }
    pub async fn shutdown(&self) {
        let _op = self.inner.operations.lock().await;
        self.inner.cursor_harness.set_remote_enabled(false);
        let mut state = self.inner.state.lock().await;
        state.login.take();
        state.web.take();
        state.shared.take();
        if let Some(host) = state.host.take() {
            host.shutdown().await;
        }
        state.applied_network = None;
    }
    pub async fn settings(&self) -> Result<RemoteControlSettings> {
        self.inner.store.remote_control_settings().await
    }
    pub async fn update_settings(
        &self,
        settings: RemoteControlSettings,
    ) -> Result<RemoteControlSettings> {
        let _op = self.inner.operations.lock().await;
        let old = self.settings().await?;
        if old.relay_mode != settings.relay_mode
            || old.custom_relay_url != settings.custom_relay_url
        {
            self.inner.state.lock().await.web.take();
            self.inner.state.lock().await.login.take();
            self.inner.store.pause_web(true).await?;
        }
        let saved = self
            .inner
            .store
            .set_remote_control_settings(settings)
            .await?;
        self.apply_settings(saved.clone()).await?;
        Ok(saved)
    }

    async fn check_web(&self, consent: bool) -> Result<()> {
        let settings = self.settings().await?;
        web::check_consent(settings.relay_mode, consent)?;
        if !settings.exposed_clients.contains(&HarnessClient::Cursor)
            || web::configured_origin().is_none()
        {
            return Err(web::denied());
        }
        Ok(())
    }
    pub async fn set_web_enabled(&self, enabled: bool, consent: bool) -> Result<()> {
        let _op = self.inner.operations.lock().await;
        if enabled {
            self.check_web(consent).await?
        }
        self.inner.state.lock().await.web.take();
        if !self.inner.store.pause_web(!enabled).await? {
            return Err(web::denied());
        }
        if !enabled {
            web::presence::notify_pause(self.inner.store.clone());
        }
        self.reconcile().await
    }
    pub async fn start_web_login(&self) -> Result<String> {
        self.check_web(true).await?;
        let (login, url) = web::account::Login::start(None).await?;
        let _op = self.inner.operations.lock().await;
        self.check_web(true).await?;
        if self.inner.store.web_binding().await?.is_some() {
            return Err(web::denied());
        }
        self.inner.state.lock().await.login = Some(login);
        self.reconcile().await?;
        Ok(url)
    }
    pub async fn start_web_reset(&self) -> Result<String> {
        self.check_web(true).await?;
        let store = &self.inner.store;
        let binding = store
            .web_binding()
            .await?
            .filter(|b| b.state == "paused")
            .ok_or_else(web::denied)?;
        let (login, url) =
            web::account::Login::start(Some((store.clone(), binding.clone()))).await?;
        let _op = self.inner.operations.lock().await;
        self.check_web(true).await?;
        if store.web_binding().await?.as_ref() != Some(&binding) {
            return Err(web::denied());
        }
        self.inner.state.lock().await.login = Some(login);
        Ok(url)
    }
    pub async fn cancel_web_login(&self) {
        let _op = self.inner.operations.lock().await;
        self.inner.state.lock().await.login.take();
        let _ = self.reconcile().await;
    }
    async fn validate_grant(&self, grant: &access::WebGrant) -> Result<()> {
        let state = self.inner.state.lock().await;
        let roots = state
            .shared
            .as_ref()
            .ok_or_else(web::denied)?
            .dispatch
            .bridge
            .allowed_workspaces();
        if grant.roots.is_empty() || !grant.roots.iter().all(|r| roots.contains(r)) {
            return Err(web::denied());
        }
        Ok(())
    }
    pub async fn bind_web(&self, input: control_api::WebBindInput) -> Result<()> {
        let consent = input.consent;
        self.check_web(consent).await?;
        self.validate_grant(&input.grant).await?;
        let (auth, state) = {
            let guard = self.inner.state.lock().await;
            let login = guard.login.as_ref().ok_or_else(web::denied)?;
            let state = login.state.clone();
            let auth = std::mem::replace(&mut *state.lock(), web::account::State::Failed);
            let web::account::State::Ready(auth) = auth else {
                return Err(web::denied());
            };
            (auth, state)
        };
        let prepared =
            tokio::task::spawn_blocking(move || web::binding::Prepared::new(*auth, input))
                .await
                .map_err(|_| web::denied())??;
        let id = &prepared.binding.id;
        {
            let _op = self.inner.operations.lock().await;
            self.check_web(consent).await?;
            self.validate_grant(&prepared.binding.grant).await?;
            if !self
                .inner
                .state
                .lock()
                .await
                .login
                .as_ref()
                .is_some_and(|l| Arc::ptr_eq(&state, &l.state))
            {
                return Err(web::denied());
            }
            self.inner
                .store
                .begin_web_binding(&prepared.binding)
                .await?;
            self.inner.state.lock().await.login.take();
            if let Err(e) = prepared
                .identity
                .save(&self.inner.store, id, &prepared.revoke)
                .await
            {
                web::binding::retire(&self.inner.store, &prepared.binding, false).await?;
                return Err(e);
            }
        }
        let outcome = prepared.confirm().await;
        let _op = self.inner.operations.lock().await;
        if let Err(err) = outcome {
            web::presence::reconcile_pending(self.clone(), prepared.binding);
            return Err(err);
        }
        self.check_web(consent).await?;
        self.inner.store.confirm_web_binding(id).await?;
        self.reconcile().await
    }
    pub async fn set_web_policy(&self, input: control_api::WebPolicyInput) -> Result<bool> {
        let _op = self.inner.operations.lock().await;
        let b = self
            .inner
            .store
            .web_binding()
            .await?
            .ok_or_else(web::denied)?;
        if b.id != input.binding_id || b.version != input.expected_version {
            return Ok(false);
        }
        self.validate_grant(&input.grant).await?;
        self.inner.state.lock().await.web.take();
        if !self
            .inner
            .store
            .change_web_policy(&input.binding_id, input.expected_version, &input.grant)
            .await?
        {
            return Ok(false);
        }
        self.reconcile().await?;
        Ok(true)
    }
    pub async fn unbind_web(&self) -> Result<()> {
        let _op = self.inner.operations.lock().await;
        self.inner.state.lock().await.login.take();
        self.inner.state.lock().await.web.take();
        if let Some(b) = self.inner.store.web_binding().await? {
            web::binding::retire(&self.inner.store, &b, true).await?;
            web::binding::retry(self.inner.store.clone());
        }
        self.reconcile().await
    }
    async fn apply_settings(&self, settings: RemoteControlSettings) -> Result<()> {
        let mut guard = self.inner.state.lock().await;
        let binding = self.inner.store.web_binding().await.unwrap_or_default();
        let cursor = settings.exposed_clients.contains(&HarnessClient::Cursor);
        let enable_web = cursor
            && settings.relay_mode != RemoteRelayMode::DirectOnly
            && binding.as_ref().is_some_and(|b| {
                b.state == "active" && Some(&b.origin) == web::configured_origin().as_ref()
            });
        if !enable_web {
            guard.web.take();
        }
        let network = AppliedNetworkConfig::from(&settings);
        if !settings.enabled || guard.applied_network.as_ref() != Some(&network) {
            if let Some(host) = guard.host.take() {
                host.shutdown().await;
                if let Some(shared) = &guard.shared {
                    shared.dispatch.bridge.set_active_phones(Default::default());
                }
            }
            guard.applied_network = None;
        }
        guard.last_error = None;
        if !settings.enabled && !enable_web && guard.login.is_none() {
            guard.shared.take();
            self.inner.cursor_harness.set_remote_enabled(false);
            return Ok(());
        }
        let shared = guard.shared.get_or_insert_with(|| {
            let bridge = CursorRemoteBridge::new(
                self.inner.store.clone(),
                self.inner.plugins.clone(),
                self.inner.remote_host_rpc.clone(),
                self.inner.notifier.clone(),
                settings.exposed_clients.clone(),
            );
            let stop = tokio_util::sync::CancellationToken::new();
            bridge.spawn_watcher(stop.clone());
            Shared {
                dispatch: dispatch::Dispatcher::new(self.inner.store.clone(), bridge),
                _watcher: stop.drop_guard(),
            }
        });
        let dispatch = shared.dispatch.clone();
        dispatch
            .bridge
            .set_exposed_clients(settings.exposed_clients.clone());
        self.inner.cursor_harness.set_remote_enabled(cursor);
        let web_result = if enable_web && guard.web.is_none() {
            match web::WebHost::start(
                self.inner.store.clone(),
                dispatch.clone(),
                binding.ok_or_else(web::denied)?,
            )
            .await
            {
                Ok(host) => {
                    guard.web = Some(host);
                    Ok(())
                }
                Err(error) => Err(error),
            }
        } else {
            Ok(())
        };
        if settings.enabled {
            if let Some(host) = &guard.host {
                host.set_exposed_clients(settings.exposed_clients);
            } else {
                let identity = self.inner.store.ensure_remote_identity().await?;
                match RemoteHost::start(self.inner.store.clone(), dispatch, identity, settings)
                    .await
                {
                    Ok(host) => {
                        guard.host = Some(host);
                        guard.applied_network = Some(network);
                    }
                    Err(error) => {
                        guard.last_error = Some(error.to_string());
                        return Err(error);
                    }
                }
            }
        }
        if guard.host.is_none() && guard.web.is_none() && guard.login.is_none() {
            guard.shared.take();
            self.inner.cursor_harness.set_remote_enabled(false);
        }
        web_result
    }

    pub async fn web_status(&self) -> Result<web::Status> {
        use web::account::State;
        let b = self.inner.store.web_binding().await?;
        let revocation_pending = !self.inner.store.pending_web_revocations().await?.is_empty();
        let mut status = web::Status {
            origin: web::configured_origin(),
            cursor_connected: self.inner.remote_host_rpc.is_connected(),
            revocation_pending,
            ..Default::default()
        };
        let state = self.inner.state.lock().await;
        if let Some(shared) = &state.shared {
            status.workspaces = shared.dispatch.bridge.allowed_workspaces();
            status.ready = shared.dispatch.bridge.ready();
        }
        if let Some(login) = &state.login {
            status.login = match &*login.state.lock() {
                State::Waiting => "waiting",
                State::Reset => "reset",
                State::Failed => "failed",
                State::Ready(a) => {
                    status.account = Some(a.challenge.account_id.to_string());
                    status.first_computer = a.challenge.root.is_none();
                    "confirmed"
                }
            }
            .into()
        }
        if let Some(b) = b {
            status.account = Some(b.account);
            status.enabled = b.state == "active";
            status.binding = Some(control_api::WebBindingView {
                id: b.id,
                label: b.label,
                grant: b.grant,
                state: b.state,
                policy_version: b.version,
            });
            if let Some(host) = &state.web {
                host.status(&mut status)
            }
        }
        Ok(status)
    }
    pub async fn decide_browser(&self, input: control_api::WebBrowserDecision) -> Result<()> {
        self.inner
            .state
            .lock()
            .await
            .web
            .as_ref()
            .ok_or_else(web::denied)?
            .decide(input)
    }
    pub async fn revoke_browser_grant(&self, id: String) -> Result<()> {
        self.inner
            .state
            .lock()
            .await
            .web
            .as_ref()
            .ok_or_else(web::denied)?
            .revoke(id)
    }
    pub async fn disconnect_browser(&self, id: Option<&str>) {
        if let Some(host) = &self.inner.state.lock().await.web {
            host.disconnect(id)
        }
    }
    pub async fn notify_settings(&self) -> Result<RemoteNotifySettings> {
        self.inner.store.remote_notify_settings().await
    }

    pub async fn update_notify_settings(
        &self,
        input: RemoteNotifySettingsInput,
    ) -> Result<RemoteNotifySettings> {
        self.inner.store.set_remote_notify_settings(input).await
    }

    pub async fn test_notify(&self) -> Result<()> {
        let settings = self.inner.store.remote_control_settings().await?;
        self.inner.notifier.send_test(&settings.device_name).await
    }

    pub async fn start_pairing(&self) -> Result<ActivePairingQr> {
        let _op = self.inner.operations.lock().await;
        let mut settings = self.inner.store.remote_control_settings().await?;
        if !settings.enabled {
            settings.enabled = true;
            let saved = self
                .inner
                .store
                .set_remote_control_settings(settings)
                .await?;
            self.apply_settings(saved).await?;
        }
        let guard = self.inner.state.lock().await;
        let host = guard
            .host
            .as_ref()
            .ok_or_else(|| Error::Config("remote control host is not running".into()))?;
        host.start_pairing()
    }

    pub async fn cancel_pairing(&self) -> Result<()> {
        let guard = self.inner.state.lock().await;
        if let Some(host) = guard.host.as_ref() {
            host.cancel_pairing();
        }
        Ok(())
    }

    pub async fn approve_pairing(&self) -> Result<()> {
        let guard = self.inner.state.lock().await;
        let host = guard
            .host
            .as_ref()
            .ok_or_else(|| Error::Config("remote control host is not running".into()))?;
        host.decide_pending_pairing(true)
    }

    pub async fn reject_pairing(&self) -> Result<()> {
        let guard = self.inner.state.lock().await;
        let host = guard
            .host
            .as_ref()
            .ok_or_else(|| Error::Config("remote control host is not running".into()))?;
        host.decide_pending_pairing(false)
    }

    pub async fn remove_device(&self, device_id: &str) -> Result<bool> {
        let removed = self.inner.store.remove_remote_device(device_id).await?;
        let guard = self.inner.state.lock().await;
        if let Some(host) = guard.host.as_ref() {
            host.disconnect_device(device_id);
        }
        Ok(removed)
    }

    pub async fn status(&self) -> Result<RemoteStatusSnapshot> {
        let settings = self.inner.store.remote_control_settings().await?;
        let identity = self.inner.store.ensure_remote_identity().await?;
        let stored_devices = self.inner.store.list_remote_devices().await?;
        let guard = self.inner.state.lock().await;

        let (running, relays, direct_addrs, active_qr, pending_pairing, connected, audit_log) =
            if let Some(host) = guard.host.as_ref() {
                (
                    true,
                    host.relay_urls(),
                    host.direct_addrs(),
                    host.active_qr(),
                    host.pending_pairing(),
                    host.connected_phones(),
                    host.recent_audit(),
                )
            } else {
                (
                    false,
                    Vec::new(),
                    Vec::new(),
                    None,
                    None,
                    Vec::new(),
                    Vec::new(),
                )
            };

        let devices = stored_devices
            .into_iter()
            .map(|device| {
                let live = connected.iter().find(|c| c.device_id == device.device_id);
                RemoteDeviceStatusView {
                    device,
                    online: live.is_some(),
                    away: live.map(|c| c.away).unwrap_or(true),
                    path_kind: live.map(|c| c.metrics.path_kind),
                    rtt_ms: live.and_then(|c| c.metrics.rtt_ms),
                }
            })
            .collect();

        let cursor_connected = self.inner.remote_host_rpc.is_connected();
        let clients = HarnessClient::ALL
            .into_iter()
            .map(|id| {
                let supported = is_remote_client_supported(id);
                let enabled = supported && settings.exposed_clients.contains(&id);
                let connected = match id {
                    HarnessClient::Cursor => enabled && cursor_connected,
                    HarnessClient::Codex
                    | HarnessClient::ClaudeCode
                    | HarnessClient::ClaudeDesktop => false,
                };
                RemoteClientStatusView {
                    id,
                    supported,
                    enabled,
                    connected,
                }
            })
            .collect();

        Ok(RemoteStatusSnapshot {
            enabled: settings.enabled,
            running,
            clients,
            device_id: identity.device_id(),
            fingerprint: identity.fingerprint(),
            relays,
            direct_addrs,
            active_qr,
            pending_pairing,
            devices,
            audit_log,
            error: guard.last_error.clone(),
        })
    }
}
