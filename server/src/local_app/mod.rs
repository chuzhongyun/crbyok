//! Exposes the local desktop application integration.
mod account;
mod actor;
mod ca;
mod compatibility;
mod molten_relay;
mod process;
mod process_lock;
mod proxy;
mod settings;

pub use ca::{CaManager, LinuxCaTrustStatus};
pub use compatibility::CursorCompatibility;
pub(crate) use process_lock::ServerProcessLock;

use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::{
    network::NetworkClients,
    plugin::PluginRegistry,
    storage::{Store, TabSettings},
    Result,
};

use self::actor::IntegrationHandle;

pub(crate) fn proxy_host_allowed(host: &str) -> bool {
    proxy::is_cursor_host(host)
}

pub(crate) fn detected_cursor_version() -> Option<String> {
    compatibility::detect_version()
}

pub(crate) fn request_uses_local_cursor_token(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(account::is_local_cursor_authorization)
}

#[cfg(test)]
pub(crate) fn local_cursor_authorization() -> String {
    format!("Bearer {}", account::local_token().unwrap())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaState {
    Missing,
    Untrusted,
    Ready,
    Invalid,
}

/// What the control API reports. `enabling` / `disabling` are the internal
/// transition states; a polling client can use them to keep controls disabled
/// while an operation is still running.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationState {
    Disabled,
    Enabling,
    Enabled,
    Disabling,
    Degraded,
}

#[derive(Clone, Debug, Serialize)]
pub struct CursorHarnessStatus {
    pub platform: &'static str,
    pub ca: CaState,
    pub cursor_version: Option<String>,
    pub compatibility: CursorCompatibility,
    pub compatibility_min_version: String,
    pub compatibility_max_version: String,
    pub configured_models: usize,
    pub enabled_models: usize,
    pub integration: IntegrationState,
    pub settings_applied: bool,
    pub auto_update_enabled: bool,
    pub proxy_url: Option<String>,
    pub ca_install_command: Option<String>,
    pub cursor_running: Option<bool>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct SetEnabled {
    pub enabled: bool,
}

/// Handle to the integration actor. Every mutating call is one ordered
/// command; status reads the actor's published facts instead of queueing.
#[derive(Clone)]
pub struct CursorHarness {
    inner: IntegrationHandle,
}

impl CursorHarness {
    pub fn new(
        store: Store,
        plugins: Option<PluginRegistry>,
        clients: NetworkClients,
    ) -> Result<Self> {
        Ok(Self {
            inner: IntegrationHandle::spawn(store, plugins, clients)?,
        })
    }

    pub fn set_backend_addr(&self, addr: SocketAddr) {
        self.inner.set_backend_addr(addr);
    }

    pub async fn proxy_port(&self) -> Option<u16> {
        actor::proxy_port(self.inner.context())
    }

    pub async fn cleanup_stale_settings(&self) -> Result<()> {
        self.inner.cleanup_stale_settings().await
    }

    pub fn selftest_backend_addr(&self) -> Option<SocketAddr> {
        self.inner.selftest_backend_addr()
    }

    pub async fn selftest_ca_certificate(&self) -> Result<Vec<u8>> {
        actor::ca_certificate(self.inner.context()).await
    }

    pub async fn resume_enabled(&self) -> Result<()> {
        self.inner.resume_enabled().await
    }

    pub async fn status(&self, force_refresh: bool) -> Result<CursorHarnessStatus> {
        actor::status(self.inner.context(), force_refresh).await
    }

    pub fn invalidate_compatibility_cache(&self) {
        actor::invalidate_compatibility_cache(self.inner.context());
    }

    pub async fn snapshot(&self) -> Result<CursorHarnessStatus> {
        actor::snapshot(self.inner.context()).await
    }

    pub async fn initialize_ca(&self) -> Result<CursorHarnessStatus> {
        self.inner.initialize_ca().await
    }

    pub async fn reinstall_ca(&self, regenerate: bool) -> Result<CursorHarnessStatus> {
        self.inner.reinstall_ca(regenerate).await
    }

    pub async fn set_enabled(&self, enabled: bool) -> Result<CursorHarnessStatus> {
        self.inner.set_enabled(enabled).await
    }

    pub async fn set_auto_update_enabled(&self, enabled: bool) -> Result<CursorHarnessStatus> {
        tokio::task::spawn_blocking(move || settings::write_auto_update_enabled(enabled))
            .await
            .map_err(|error| {
                crate::Error::Store(format!("Cursor auto-update settings task failed: {error}"))
            })??;
        let mut status = self.snapshot().await?;
        status.cursor_running = Some(process::is_cursor_running().await);
        Ok(status)
    }

    pub async fn restart_cursor(&self) -> Result<CursorHarnessStatus> {
        process::restart_cursor().await?;
        let mut status = self.snapshot().await?;
        status.cursor_running = Some(process::is_cursor_running().await);
        Ok(status)
    }

    pub async fn set_tab_settings(&self, settings: TabSettings) -> Result<TabSettings> {
        self.inner.set_tab_settings(settings).await
    }

    pub async fn linux_ca_status(&self) -> Result<LinuxCaTrustStatus> {
        self.inner.linux_ca_status().await
    }

    pub async fn install_linux_ca(&self) -> Result<CursorHarnessStatus> {
        self.inner.install_linux_ca().await
    }

    pub async fn remove_linux_ca(&self) -> Result<LinuxCaTrustStatus> {
        self.inner.remove_linux_ca().await
    }

    /// Stops takeover without clearing the persisted "resume on launch" flag.
    pub async fn disable(&self) -> Result<()> {
        self.inner.disable().await
    }

    /// Stops takeover and joins the actor. Called once from server shutdown.
    pub async fn shutdown(&self) {
        self.inner.shutdown().await;
    }
}
