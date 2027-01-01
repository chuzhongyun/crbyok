//! One actor owns every mutable piece of the local Cursor integration.
//!
//! The previous shape guarded CA initialization, proxy lifetime, and settings
//! writes with three independent locks held by whichever request happened to
//! run. Lock order was implicit and status could observe a half-applied
//! transition. Here every mutation is one command in one task:
//!
//! ```text
//! control request ──► mpsc ──► actor ──► proxy / CA / settings / store
//!                                 │
//!                                 └──► published facts (phase, proxy address)
//! ```
//!
//! Status does not queue behind the actor: it reads the published facts and
//! then does its own read-only filesystem checks. An enable that terminates
//! Cursor therefore never blocks the status endpoint.
//!
//! Blocking work (CA files and trust stores, Cursor settings JSONC, version
//! detection) runs on `spawn_blocking`; the actor task itself never performs
//! blocking filesystem or process work on a Tokio worker.
//!
//! ## State machine
//!
//! ```text
//!              enable                      start ok + settings match
//! Disabled ─────────────► Enabling ─────────────────────────────► Enabled
//!    ▲                       │  │                                   │  │
//!    │        failure        │  └────► Degraded ◄──────────────────┘  │
//!    └───────────────────────┘           ▲   proxy alive, settings      │
//!                                        │   missing or edited         │
//!              stop                      │                             │
//! Enabled/Degraded ──────► Disabling ─────┴─────────────────► Disabled ◄┘
//! ```
//!
//! `Enabling` and `Disabling` are observable through `CursorHarnessStatus`
//! while the corresponding command is in flight.

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use parking_lot::RwLock;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

use crate::{
    network::NetworkClients,
    plugin::PluginRegistry,
    storage::{Store, TabMode, TabSettings},
    Error, Result,
};

use super::{
    account,
    ca::CaManager,
    compatibility::{self, CompatibilityCache},
    molten_relay, process,
    proxy::ProxyRuntime,
    settings, CaState, CursorCompatibility, CursorHarnessStatus, IntegrationState,
    LinuxCaTrustStatus, MoltenRelayState,
};

/// Commands the actor processes in order. The bound is far above the number of
/// concurrent control requests; a full queue means the caller waits rather
/// than the queue growing.
const COMMAND_CAPACITY: usize = 32;
/// How long shutdown waits for the actor to restore settings and join the
/// proxy. The proxy's own stop path already caps itself at five seconds.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

type Reply<T> = oneshot::Sender<Result<T>>;

pub(super) enum Command {
    CleanupStaleSettings {
        reply: Reply<()>,
    },
    ResumeEnabled {
        reply: Reply<()>,
    },
    SetEnabled {
        enabled: bool,
        reply: Reply<CursorHarnessStatus>,
    },
    SetHttp2Preferred {
        enabled: bool,
        reply: Reply<CursorHarnessStatus>,
    },
    SetMoltenRelayEnabled {
        enabled: bool,
        reply: Reply<CursorHarnessStatus>,
    },
    RestartCursor {
        use_local_proxy: bool,
        reply: Reply<()>,
    },
    SwitchAccount {
        target: super::SwitchCursorAccountTarget,
        reply: Reply<CursorHarnessStatus>,
    },
    Disable {
        reply: Reply<()>,
    },
    InitializeCa {
        reply: Reply<CursorHarnessStatus>,
    },
    ReinstallCa {
        regenerate: bool,
        reply: Reply<CursorHarnessStatus>,
    },
    SetTabSettings {
        settings: TabSettings,
        reply: Reply<TabSettings>,
    },
    LinuxCaStatus {
        reply: Reply<LinuxCaTrustStatus>,
    },
    InstallLinuxCa {
        reply: Reply<CursorHarnessStatus>,
    },
    RemoveLinuxCa {
        reply: Reply<LinuxCaTrustStatus>,
    },
    Shutdown {
        reply: Reply<()>,
    },
}

/// State shared with status readers and with the proxy handler.
pub(super) struct Context {
    store: Store,
    plugins: Option<PluginRegistry>,
    clients: NetworkClients,
    compatibility: CompatibilityCache,
    ca: CaManager,
    remote_enabled: Arc<AtomicBool>,
    facts: RwLock<Facts>,
}

#[derive(Clone, Default, PartialEq, Eq)]
enum ProxyLaunch {
    #[default]
    None,
    Current {
        pids: Option<Vec<u32>>,
    },
    Stale {
        pids: Option<Vec<u32>>,
    },
}

impl ProxyLaunch {
    fn needs_restart(&self, proxy_running: bool) -> bool {
        matches!(self, Self::Stale { .. })
            || (matches!(self, Self::Current { .. }) && !proxy_running)
    }

    fn recorded_pids(&self) -> Option<&[u32]> {
        match self {
            Self::Current { pids } | Self::Stale { pids } => pids.as_deref(),
            Self::None => None,
        }
    }
}

fn proxy_launch_still_active(recorded_pids: Option<&[u32]>, current_pids: &[u32]) -> bool {
    if current_pids.is_empty() {
        return false;
    }
    match recorded_pids {
        Some(recorded) if !recorded.is_empty() => {
            recorded.iter().any(|pid| current_pids.contains(pid))
        }
        _ => true,
    }
}

#[derive(Clone)]
struct Facts {
    proxy_launch: ProxyLaunch,
    phase: Phase,
    backend_addr: Option<SocketAddr>,
    registry: Option<crate::cursor::TransportRegistry>,
    proxy_alive: Arc<AtomicBool>,
    proxy_url: Option<String>,
    proxy_port: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Disabled,
    Enabling,
    Enabled,
    Disabling,
    Degraded,
}

impl Phase {
    /// Project the internal five-state machine onto the public three-state
    /// status. The in-flight states are reported as such so a polling client
    /// can disable its controls while an operation runs.
    fn integration(self, proxy_running: bool, settings_applied: bool) -> IntegrationState {
        match self {
            Phase::Enabling => IntegrationState::Enabling,
            Phase::Disabling => IntegrationState::Disabling,
            _ => match (proxy_running, settings_applied) {
                (false, false) => IntegrationState::Disabled,
                (true, true) => IntegrationState::Enabled,
                _ => IntegrationState::Degraded,
            },
        }
    }
}

/// Handle used by the control service. Cloning it does not duplicate any
/// integration state; every clone sends to the same actor, and the first
/// `shutdown` from any clone joins the single actor task.
pub(super) struct IntegrationHandle {
    context: Arc<Context>,
    commands: mpsc::Sender<Command>,
    task: Arc<std::sync::Mutex<Option<JoinHandle<()>>>>,
}

impl Clone for IntegrationHandle {
    fn clone(&self) -> Self {
        Self {
            context: self.context.clone(),
            commands: self.commands.clone(),
            task: self.task.clone(),
        }
    }
}

impl IntegrationHandle {
    pub(super) fn spawn(
        store: Store,
        plugins: Option<PluginRegistry>,
        clients: NetworkClients,
    ) -> Result<Self> {
        Self::spawn_with(store, CaManager::managed()?, plugins, clients)
    }

    /// Shared by production and tests; tests inject a temporary CA directory.
    fn spawn_with(
        store: Store,
        ca: CaManager,
        plugins: Option<PluginRegistry>,
        clients: NetworkClients,
    ) -> Result<Self> {
        let proxy = ProxyRuntime::default();
        let context = Arc::new(Context {
            store,
            plugins,
            clients,
            compatibility: CompatibilityCache::managed(),
            ca,
            remote_enabled: Arc::new(AtomicBool::new(false)),
            facts: RwLock::new(Facts {
                proxy_launch: ProxyLaunch::None,
                phase: Phase::Disabled,
                backend_addr: None,
                registry: None,
                proxy_alive: proxy.alive_flag(),
                proxy_url: None,
                proxy_port: None,
            }),
        });
        let (commands, receiver) = mpsc::channel(COMMAND_CAPACITY);
        let actor = Actor {
            context: context.clone(),
            proxy,
            tab_mode: Arc::new(RwLock::new(TabMode::default())),
        };
        let task = tokio::spawn(actor.run(receiver));
        Ok(Self {
            context,
            commands,
            task: Arc::new(std::sync::Mutex::new(Some(task))),
        })
    }

    pub(super) fn context(&self) -> &Context {
        &self.context
    }

    /// Published immediately, before any command that starts the proxy.
    pub(super) fn set_backend(
        &self,
        address: SocketAddr,
        registry: crate::cursor::TransportRegistry,
    ) {
        let mut facts = self.context.facts.write();
        facts.backend_addr = Some(address);
        facts.registry = Some(registry);
    }

    pub(super) fn set_remote_enabled(&self, enabled: bool) {
        self.context
            .remote_enabled
            .store(enabled, Ordering::Release);
    }

    pub(super) fn selftest_backend_addr(&self) -> Option<SocketAddr> {
        self.context.facts.read().backend_addr
    }

    async fn send<T>(&self, make: impl FnOnce(Reply<T>) -> Command) -> Result<T> {
        let (reply, receiver) = oneshot::channel();
        self.commands
            .send(make(reply))
            .await
            .map_err(|_| Error::Config("Cursor integration actor is not running".into()))?;
        receiver
            .await
            .map_err(|_| Error::Config("Cursor integration actor dropped the response".into()))?
    }

    pub(super) async fn cleanup_stale_settings(&self) -> Result<()> {
        self.send(|reply| Command::CleanupStaleSettings { reply })
            .await
    }

    pub(super) async fn resume_enabled(&self) -> Result<()> {
        self.send(|reply| Command::ResumeEnabled { reply }).await
    }

    pub(super) async fn set_enabled(&self, enabled: bool) -> Result<CursorHarnessStatus> {
        self.send(move |reply| Command::SetEnabled { enabled, reply })
            .await
    }

    pub(super) async fn set_http2_preferred(&self, enabled: bool) -> Result<CursorHarnessStatus> {
        self.send(move |reply| Command::SetHttp2Preferred { enabled, reply })
            .await
    }

    pub(super) async fn set_molten_relay_enabled(
        &self,
        enabled: bool,
    ) -> Result<CursorHarnessStatus> {
        self.send(move |reply| Command::SetMoltenRelayEnabled { enabled, reply })
            .await
    }

    pub(super) async fn restart_cursor(&self, use_local_proxy: bool) -> Result<()> {
        self.send(|reply| Command::RestartCursor {
            use_local_proxy,
            reply,
        })
        .await
    }

    pub(super) async fn switch_account(
        &self,
        target: super::SwitchCursorAccountTarget,
    ) -> Result<CursorHarnessStatus> {
        self.send(move |reply| Command::SwitchAccount { target, reply })
            .await
    }

    pub(super) async fn disable(&self) -> Result<()> {
        self.send(|reply| Command::Disable { reply }).await
    }

    pub(super) async fn initialize_ca(&self) -> Result<CursorHarnessStatus> {
        self.send(|reply| Command::InitializeCa { reply }).await
    }

    pub(super) async fn reinstall_ca(&self, regenerate: bool) -> Result<CursorHarnessStatus> {
        self.send(move |reply| Command::ReinstallCa { regenerate, reply })
            .await
    }

    pub(super) async fn set_tab_settings(&self, settings: TabSettings) -> Result<TabSettings> {
        self.send(move |reply| Command::SetTabSettings { settings, reply })
            .await
    }

    pub(super) async fn linux_ca_status(&self) -> Result<LinuxCaTrustStatus> {
        self.send(|reply| Command::LinuxCaStatus { reply }).await
    }

    pub(super) async fn install_linux_ca(&self) -> Result<CursorHarnessStatus> {
        self.send(|reply| Command::InstallLinuxCa { reply }).await
    }

    pub(super) async fn remove_linux_ca(&self) -> Result<LinuxCaTrustStatus> {
        self.send(|reply| Command::RemoveLinuxCa { reply }).await
    }

    /// Stops takeover and joins the actor. Idempotent: a second call only
    /// waits for the already-finished task.
    pub(super) async fn shutdown(&self) {
        let (reply, receiver) = oneshot::channel();
        if self
            .commands
            .send(Command::Shutdown { reply })
            .await
            .is_ok()
        {
            match receiver.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!(%error, "Cursor takeover could not be restored during shutdown")
                }
                Err(_) => {}
            }
        }
        let task = {
            let mut slot = self
                .task
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            slot.take()
        };
        if let Some(task) = task {
            if tokio::time::timeout(SHUTDOWN_TIMEOUT, task).await.is_err() {
                tracing::warn!("Cursor integration actor did not stop within its grace period");
            }
        }
    }
}

struct Actor {
    context: Arc<Context>,
    proxy: ProxyRuntime,
    tab_mode: Arc<RwLock<TabMode>>,
}

impl Actor {
    async fn run(mut self, mut commands: mpsc::Receiver<Command>) {
        loop {
            let registry = self.context.facts.read().registry.clone();
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else { break };
                    if self.handle(command).await { return; }
                }
                _ = async {
                    if let Some(r) = &registry {
                        r.wait_http1_request().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    if let Err(error) = self.apply_http1_fallback().await {
                        tracing::warn!(%error, "Could not apply Cursor HTTP/1.1 fallback");
                    }
                }
            }
        }
        // Every handle dropped without an explicit shutdown. Restore Cursor
        // settings rather than leaving a journal pointing at a dead proxy.
        if self.proxy.running() {
            if let Err(error) = self.stop_proxy().await {
                tracing::warn!(%error, "Cursor takeover could not be restored on actor drop");
            }
        }
    }

    /// Returns true when the actor must stop.
    async fn handle(&mut self, command: Command) -> bool {
        match command {
            Command::CleanupStaleSettings { reply } => {
                respond(reply, self.cleanup_stale_settings().await);
                false
            }
            Command::ResumeEnabled { reply } => {
                respond(reply, self.resume_enabled().await);
                false
            }
            Command::SetEnabled { enabled, reply } => {
                respond(reply, self.set_enabled(enabled).await);
                false
            }
            Command::SetHttp2Preferred { enabled, reply } => {
                respond(reply, self.set_http2_preferred(enabled).await);
                false
            }
            Command::SetMoltenRelayEnabled { enabled, reply } => {
                respond(reply, self.set_molten_relay_enabled(enabled).await);
                false
            }
            Command::RestartCursor {
                use_local_proxy,
                reply,
            } => {
                if !reply.is_closed() {
                    respond(reply, self.restart_cursor(use_local_proxy).await);
                }
                false
            }
            Command::SwitchAccount { target, reply } => {
                respond(reply, self.switch_account(target).await);
                false
            }
            Command::Disable { reply } => {
                respond(reply, self.stop_proxy().await);
                false
            }
            Command::InitializeCa { reply } => {
                respond(reply, self.initialize_ca().await);
                false
            }
            Command::ReinstallCa { regenerate, reply } => {
                respond(reply, self.reinstall_ca(regenerate).await);
                false
            }
            Command::SetTabSettings { settings, reply } => {
                respond(reply, self.set_tab_settings(settings).await);
                false
            }
            Command::LinuxCaStatus { reply } => {
                respond(reply, self.linux_ca_status().await);
                false
            }
            Command::InstallLinuxCa { reply } => {
                respond(reply, self.install_linux_ca().await);
                false
            }
            Command::RemoveLinuxCa { reply } => {
                respond(reply, self.remove_linux_ca().await);
                false
            }
            Command::Shutdown { reply } => {
                respond(reply, self.stop_proxy().await);
                true
            }
        }
    }

    async fn set_enabled(&mut self, enabled: bool) -> Result<CursorHarnessStatus> {
        if enabled {
            self.enable().await?;
            self.context.store.set_cursor_takeover_enabled(true).await?;
        } else {
            self.context
                .store
                .set_cursor_takeover_enabled(false)
                .await?;
            self.stop_proxy().await?;
        }
        let mut status = snapshot(&self.context).await?;
        status.cursor_running = Some(process::is_cursor_running().await);
        Ok(status)
    }

    async fn set_http2_preferred(&mut self, enabled: bool) -> Result<CursorHarnessStatus> {
        let store = &self.context.store;
        let previous = store.cursor_http2_preferred().await?;
        if previous == enabled {
            return snapshot(&self.context).await;
        }
        let url = self.proxy.url();
        let registry = self.context.facts.read().registry.clone();
        if url.is_some() {
            let registry = registry
                .as_ref()
                .ok_or_else(|| Error::Config("Agent service unavailable".into()))?;
            if registry.agent_busy().await {
                return Err(Error::Config(
                    "Cursor Agent is busy. Wait for the current tasks to finish.".into(),
                ));
            }
        }
        store.set_cursor_http2_preferred(enabled).await?;
        if let Some(url) = url {
            // Only update the settings transaction. Keep the live proxy and
            // all existing connections intact until Cursor renegotiates.
            let legacy = match blocking("Cursor protocol settings", move || {
                let legacy = enabled && compatibility::installed_needs_http1();
                settings::write_proxy_settings(&url, enabled && !legacy)?;
                Ok(legacy)
            })
            .await
            {
                Ok(legacy) => legacy,
                Err(err) => {
                    store.set_cursor_http2_preferred(previous).await?;
                    return Err(err);
                }
            };
            if let Some(registry) = registry {
                registry.reset_agent_http();
                if legacy {
                    registry.request_http1("legacy_client");
                }
            }
        }
        snapshot(&self.context).await
    }

    async fn set_molten_relay_enabled(&mut self, enabled: bool) -> Result<CursorHarnessStatus> {
        self.context
            .store
            .set_cursor_molten_relay_enabled(enabled)
            .await?;
        if enabled {
            if self.proxy.running() {
                let backend_addr = self.context.facts.read().backend_addr;
                if let Some(backend_addr) = backend_addr {
                    blocking("Cursor Molten relay install", move || {
                        let _ = molten_relay::install(backend_addr);
                        Ok(())
                    })
                    .await?;
                }
            }
        } else {
            blocking("Cursor Molten relay remove", || {
                molten_relay::remove();
                Ok(())
            })
            .await?;
        }
        let mut status = snapshot(&self.context).await?;
        status.cursor_running = Some(process::is_cursor_running().await);
        Ok(status)
    }

    async fn resume_enabled(&mut self) -> Result<()> {
        if self.context.store.cursor_takeover_enabled().await?
            && matches!(self.ca_state().await?, CaState::Ready)
        {
            self.enable().await?;
        }
        Ok(())
    }

    async fn enable(&mut self) -> Result<()> {
        self.set_phase(Phase::Enabling);
        let result = self.enable_inner().await;
        self.refresh_phase().await;
        result
    }

    async fn enable_inner(&mut self) -> Result<()> {
        if !matches!(self.ca_state().await?, CaState::Ready) {
            return Err(Error::Config(
                "initialize and trust the CA before enabling Cursor".into(),
            ));
        }
        let backend_addr = self
            .context
            .facts
            .read()
            .backend_addr
            .ok_or_else(|| Error::Config("desktop management server is not ready".into()))?;
        if self.proxy.running() {
            if let Some(url) = self.proxy.url() {
                self.apply_cursor_configuration(&url, backend_addr).await?;
            }
            return Ok(());
        }
        let ca = self.load_ca().await?;
        let port_settings = self.context.store.port_settings().await?;
        let tab_mode = self.context.store.tab_settings().await?.mode;
        *self.tab_mode.write() = tab_mode;
        let registry = self
            .context
            .facts
            .read()
            .registry
            .clone()
            .ok_or_else(|| Error::Config("Agent service unavailable".into()))?;
        let (url, actual_port) = self
            .proxy
            .start(
                backend_addr,
                ca,
                port_settings.proxy_port,
                self.tab_mode.clone(),
                self.context.remote_enabled.clone(),
                registry,
            )
            .await?;
        self.context
            .publish_proxy(self.proxy.port(), Some(url.clone()));
        let apply = async {
            self.context.store.set_proxy_port(actual_port).await?;
            self.apply_cursor_configuration(&url, backend_addr).await
        }
        .await;
        if let Err(error) = apply {
            let restore = self.clear_proxy_settings().await;
            self.proxy.stop().await;
            self.context.publish_proxy(None, None);
            restore?;
            return Err(error);
        }
        Ok(())
    }

    async fn stop_proxy(&mut self) -> Result<()> {
        self.set_phase(Phase::Disabling);
        let restore = self.clear_proxy_settings().await;
        self.proxy.stop().await;
        self.context.publish_proxy(None, None);
        self.set_phase(Phase::Disabled);
        restore
    }

    async fn initialize_ca(&mut self) -> Result<CursorHarnessStatus> {
        let ca = self.context.ca.clone();
        blocking("CA initialization", move || ca.initialize_local()).await?;
        snapshot(&self.context).await
    }

    async fn reinstall_ca(&mut self, regenerate: bool) -> Result<CursorHarnessStatus> {
        let ca = self.context.ca.clone();
        let regenerated = blocking("CA reinstall", move || ca.reinstall_local(regenerate)).await?;
        let state = self.ca_state().await?;
        if regenerated && self.proxy.running() {
            // Reload the running MITM proxy so it serves certificates signed by the new CA.
            self.stop_proxy().await?;
            if matches!(state, CaState::Ready) {
                self.enable().await?;
            }
        } else if matches!(state, CaState::Ready) {
            self.resume_enabled().await?;
        }
        let mut status = snapshot(&self.context).await?;
        status.cursor_running = Some(process::is_cursor_running().await);
        Ok(status)
    }

    async fn install_linux_ca(&mut self) -> Result<CursorHarnessStatus> {
        let ca = self.context.ca.clone();
        blocking("Linux CA trust", move || ca.install_linux_user_trust(true)).await?;
        self.resume_enabled().await?;
        snapshot(&self.context).await
    }

    async fn remove_linux_ca(&mut self) -> Result<LinuxCaTrustStatus> {
        self.set_enabled(false).await?;
        let ca = self.context.ca.clone();
        blocking("Linux CA trust removal", move || {
            ca.remove_linux_user_trust()
        })
        .await
    }

    async fn linux_ca_status(&mut self) -> Result<LinuxCaTrustStatus> {
        let ca = self.context.ca.clone();
        blocking("Linux CA status", move || ca.linux_user_trust_status()).await
    }

    async fn set_tab_settings(&mut self, settings: TabSettings) -> Result<TabSettings> {
        let saved = self.context.store.set_tab_settings(settings).await?;
        *self.tab_mode.write() = saved.mode;
        Ok(saved)
    }

    fn launch_marker(&self) -> std::path::PathBuf {
        self.context
            .ca
            .certificate_path()
            .with_file_name("cursor-proxy-launch")
    }

    async fn cleanup_stale_settings(&mut self) -> Result<()> {
        let marker = self.launch_marker();
        if tokio::fs::try_exists(&marker).await.unwrap_or(false) {
            #[cfg(windows)]
            let stopped = process::windows::running_in_session().await == Some(false);
            #[cfg(not(windows))]
            let stopped = !process::is_cursor_running().await;
            if stopped {
                process::env::clear_proxy_launch(&marker).await;
            } else {
                let pids = process::running_cursor_pids()
                    .await
                    .filter(|list| !list.is_empty());
                self.context.facts.write().proxy_launch = ProxyLaunch::Stale { pids };
            }
        }
        blocking("Cursor settings recovery", || {
            molten_relay::remove();
            settings::clear_stale_managed_settings()
        })
        .await
    }

    fn http1_fallback(&self) -> bool {
        self.context
            .facts
            .read()
            .registry
            .as_ref()
            .is_some_and(|r| r.http1_fallback())
    }

    // The actor is the only writer of the settings journal. A delayed
    // notification after a toggle or shutdown must not restore stale settings.
    async fn apply_http1_fallback(&self) -> Result<()> {
        let Some(url) = self.proxy.url() else {
            return Ok(());
        };
        if self.http1_fallback() && self.context.store.cursor_http2_preferred().await? {
            blocking("Cursor SSE fallback", move || {
                if !settings::settings_match(&url, false)? {
                    settings::write_proxy_settings(&url, false)?;
                }
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    async fn apply_cursor_configuration(
        &mut self,
        proxy_url: &str,
        backend_addr: SocketAddr,
    ) -> Result<()> {
        account::inject_if_missing().await?;
        let http2_preferred =
            self.context.store.cursor_http2_preferred().await? && !self.http1_fallback();
        let molten_relay_enabled = self
            .context
            .store
            .cursor_molten_relay_preference()
            .await?
            .unwrap_or(false);
        let url = proxy_url.to_owned();
        let ca_path = self.context.ca.certificate_path();
        blocking("Cursor settings write", move || {
            settings::write_proxy_settings(&url, http2_preferred)?;
            crate::harness::cursor_cli::sync_proxy_env_if_managed(Some(&url), &ca_path);
            if molten_relay_enabled {
                let _ = molten_relay::install(backend_addr);
            } else {
                molten_relay::remove();
            }
            Ok(())
        })
        .await
    }

    async fn clear_proxy_settings(&mut self) -> Result<()> {
        let ca_path = self.context.ca.certificate_path();
        blocking("Cursor settings restore", move || {
            crate::harness::cursor_cli::sync_proxy_env_if_managed(None, &ca_path);
            molten_relay::remove();
            settings::clear_proxy_settings()
        })
        .await
    }

    async fn launch_proxy(&mut self) -> Result<String> {
        let url = self
            .proxy
            .url()
            .ok_or_else(|| Error::Config("请先开启 Cursor 接管".into()))?;
        if !matches!(self.ca_state().await?, CaState::Ready)
            || !self.settings_match(&url).await?
            || self.proxy.url().as_ref() != Some(&url)
        {
            return Err(Error::Config(
                "本地代理、CA 或 Cursor 设置已变化，请重新检查接管状态".into(),
            ));
        }
        Ok(url)
    }

    async fn restart_cursor(&mut self, use_local_proxy: bool) -> Result<()> {
        self.apply_http1_fallback().await?;
        // Validate before asking Cursor to close. No other actor command can rotate
        // the CA or rebind the listener between this check and launch.
        let env = if use_local_proxy {
            let url = self.launch_proxy().await?;
            Some(process::env::environment(&url, &self.context.ca.certificate_path()).await?)
        } else {
            None
        };
        let marker = self.launch_marker();
        #[cfg(windows)]
        {
            let path = process::windows::close_cursor().await?;
            if let Some(url) = self.proxy.url() {
                let legacy = blocking("Cursor launch version", || {
                    Ok(compatibility::installed_needs_http1())
                })
                .await?;
                if legacy {
                    if let Some(registry) = self.context.facts.read().registry.as_ref() {
                        registry.request_http1("legacy_client");
                    }
                    blocking("Cursor launch protocol", move || {
                        settings::write_proxy_settings(&url, false)
                    })
                    .await?;
                }
            }
            if use_local_proxy {
                self.launch_proxy().await?;
                process::env::mark_proxy_launch(&marker).await?;
            }
            blocking("Cursor local loop", move || {
                settings::local_loop::configure(use_local_proxy);
                Ok(())
            })
            .await?;
            if let Err(error) = process::windows::launch(&path, env.unwrap_or_default()).await {
                let _ = blocking("Cursor local loop rollback", || {
                    settings::local_loop::configure(false);
                    Ok(())
                })
                .await;
                process::env::clear_proxy_launch(&marker).await;
                self.context.facts.write().proxy_launch = ProxyLaunch::None;
                return Err(error);
            }
        }
        #[cfg(not(windows))]
        {
            if use_local_proxy {
                self.launch_proxy().await?;
                process::env::mark_proxy_launch(&marker).await?;
            }
            if let Err(error) = process::restart_cursor_with_env(env).await {
                process::env::clear_proxy_launch(&marker).await;
                self.context.facts.write().proxy_launch = ProxyLaunch::None;
                return Err(error);
            }
        }
        if !use_local_proxy {
            process::env::clear_proxy_launch(&marker).await;
        }
        let launched_pids = if use_local_proxy {
            process::running_cursor_pids()
                .await
                .filter(|list| !list.is_empty())
        } else {
            None
        };
        self.context.facts.write().proxy_launch = if use_local_proxy {
            ProxyLaunch::Current {
                pids: launched_pids,
            }
        } else {
            ProxyLaunch::None
        };
        let mode = if use_local_proxy { "proxy" } else { "normal" };
        if let Some(registry) = &self.context.facts.read().registry {
            registry.diagnostics.record(
                None,
                crate::cursor::diagnostics::Observation::Launch { mode },
            );
        }
        tracing::info!(%mode, "Cursor process started");
        Ok(())
    }

    async fn switch_account(
        &mut self,
        target: super::SwitchCursorAccountTarget,
    ) -> Result<CursorHarnessStatus> {
        let backup_path = account_backup_path(&self.context);
        let was_running = process::is_cursor_running().await;
        let use_local_proxy = matches!(
            self.context.facts.read().proxy_launch,
            ProxyLaunch::Current { .. } | ProxyLaunch::Stale { .. }
        ) && self.proxy.running();

        #[cfg(windows)]
        let relaunch_target = if was_running {
            Some(process::windows::close_cursor().await?)
        } else {
            None
        };
        #[cfg(not(windows))]
        let relaunch_target = if was_running {
            Some(process::close_cursor().await?)
        } else {
            None
        };

        let switch_result = match target {
            super::SwitchCursorAccountTarget::Virtual => {
                account::switch_to_virtual(&backup_path).await
            }
            super::SwitchCursorAccountTarget::Real => account::switch_to_real(&backup_path).await,
        };

        if let Some(target_app) = relaunch_target {
            let env = if use_local_proxy {
                if let Ok(url) = self.launch_proxy().await {
                    process::env::environment(&url, &self.context.ca.certificate_path())
                        .await
                        .ok()
                } else {
                    None
                }
            } else {
                None
            };
            #[cfg(windows)]
            let relaunch_res = process::windows::launch(&target_app, env.unwrap_or_default()).await;
            #[cfg(not(windows))]
            let relaunch_res = process::launch_cursor(&target_app, env).await;
            if let Err(error) = relaunch_res {
                tracing::warn!(%error, "failed to relaunch Cursor after account switch");
                if switch_result.is_ok() {
                    return Err(error);
                }
            }
        }

        switch_result?;
        let mut status = snapshot(&self.context).await?;
        status.cursor_running = Some(process::is_cursor_running().await);
        Ok(status)
    }

    async fn ca_state(&mut self) -> Result<CaState> {
        let ca = self.context.ca.clone();
        blocking("CA state", move || ca.state()).await
    }

    async fn load_ca(&mut self) -> Result<super::ca::LoadedCa> {
        let ca = self.context.ca.clone();
        blocking("CA load", move || ca.load()).await
    }

    async fn settings_match(&mut self, proxy_url: &str) -> Result<bool> {
        let url = proxy_url.to_owned();
        let http2_preferred =
            self.context.store.cursor_http2_preferred().await? && !self.http1_fallback();
        blocking("Cursor settings match", move || {
            settings::settings_match(&url, http2_preferred)
        })
        .await
    }

    fn set_phase(&self, phase: Phase) {
        self.context.facts.write().phase = phase;
    }

    /// Recomputes the phase from what is actually true, so a failed or
    /// externally edited takeover never leaves a stale `Enabled`.
    async fn refresh_phase(&mut self) {
        let running = self.proxy.running();
        let applied = match self.proxy.url() {
            Some(url) => self.settings_match(&url).await.unwrap_or(false),
            None => false,
        };
        let phase = match (running, applied) {
            (false, _) => Phase::Disabled,
            (true, true) => Phase::Enabled,
            (true, false) => Phase::Degraded,
        };
        self.set_phase(phase);
    }
}

impl Context {
    fn publish_proxy(&self, port: Option<u16>, url: Option<String>) {
        let mut facts = self.facts.write();
        if let ProxyLaunch::Current { pids } = &facts.proxy_launch {
            if url.is_none() || facts.proxy_url != url {
                facts.proxy_launch = ProxyLaunch::Stale { pids: pids.clone() };
            }
        }
        facts.proxy_port = port;
        facts.proxy_url = url;
    }
}

async fn blocking<T, F>(label: &'static str, task: F) -> Result<T>
where
    F: FnOnce() -> Result<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|error| Error::Store(format!("{label} task failed: {error}")))?
}

fn respond<T>(reply: Reply<T>, result: Result<T>) {
    if reply.send(result).is_err() {
        tracing::debug!("Cursor integration caller went away before the response");
    }
}

/// Reads the current status and refreshes remote Cursor compatibility bounds
/// from GitHub when stale (or immediately when `force_refresh` is set).
pub(super) async fn status(context: &Context, force_refresh: bool) -> Result<CursorHarnessStatus> {
    context
        .compatibility
        .refresh_if_stale(&context.clients, force_refresh)
        .await;
    snapshot(context).await
}

pub(super) fn invalidate_compatibility_cache(context: &Context) {
    context.compatibility.invalidate();
}

/// Reads the current status without taking the command queue.
///
/// Only the published facts are shared with the actor; everything else here is
/// read-only and safe to run while enable/disable is in flight.
pub(super) async fn snapshot(context: &Context) -> Result<CursorHarnessStatus> {
    let models = context.store.models().await?;
    let http2_preferred = context.store.cursor_http2_preferred().await?;
    let molten_relay_pref = context.store.cursor_molten_relay_preference().await?;
    let molten_relay_enabled = molten_relay_pref.unwrap_or(false);
    let molten_relay_configured = molten_relay_pref.is_some();
    let facts = context.facts.read().clone();
    let proxy_running = facts.proxy_alive.load(Ordering::Acquire);
    let http1_fallback = proxy_running
        && http2_preferred
        && facts.registry.as_ref().is_some_and(|r| r.http1_fallback());
    let (last_agent_http_version, agent_busy) = match &facts.registry {
        Some(registry) if proxy_running => {
            (registry.last_agent_http(), registry.agent_busy().await)
        }
        _ => (None, false),
    };
    let ca = context.ca.clone();
    let proxy_url = facts.proxy_url.clone();
    let compatibility_bounds = context.compatibility.current_bounds();
    struct SnapshotProbe {
        ca_state: CaState,
        cursor_version: Option<String>,
        compatibility: CursorCompatibility,
        settings_applied: bool,
        auto_update_enabled: bool,
        molten_relay_state: MoltenRelayState,
    }

    let SnapshotProbe {
        ca_state,
        cursor_version,
        compatibility,
        settings_applied,
        auto_update_enabled,
        molten_relay_state,
    } = tokio::task::spawn_blocking(move || -> Result<SnapshotProbe> {
        let ca_state = ca.state()?;
        let (cursor_version, compatibility) =
            compatibility::detect_with_bounds(compatibility_bounds);
        let settings_applied = match proxy_url.as_deref() {
            Some(url) => match settings::settings_match(url, http2_preferred && !http1_fallback) {
                Ok(applied) => applied,
                Err(error) if settings::is_conflict(&error) => false,
                Err(error) => return Err(error),
            },
            None => false,
        };
        let auto_update_enabled = match settings::read_auto_update_enabled() {
            Ok(enabled) => enabled,
            Err(error) => {
                tracing::warn!(%error, "failed to read Cursor auto-update setting");
                true
            }
        };
        let molten_relay_state = molten_relay::inspect(molten_relay_enabled, proxy_running);
        Ok(SnapshotProbe {
            ca_state,
            cursor_version,
            compatibility,
            settings_applied,
            auto_update_enabled,
            molten_relay_state,
        })
    })
    .await
    .map_err(|error| Error::Store(format!("integration status task failed: {error}")))??;

    let integration = facts.phase.integration(proxy_running, settings_applied);
    let (plugin_configured, plugin_enabled) = match &context.plugins {
        Some(registry) => {
            let mut configured = 0usize;
            let mut enabled = 0usize;
            for plugin in registry.plugins().await {
                for provider in plugin.providers {
                    if !provider.configured {
                        continue;
                    }
                    configured += provider.models.len();
                    if plugin.enabled
                        && plugin
                            .enabled_clients
                            .contains(&control_api::HarnessClient::Cursor)
                    {
                        enabled += provider
                            .models
                            .iter()
                            .filter(|model| {
                                model.enabled
                                    && model.visible_for(control_api::HarnessClient::Cursor)
                            })
                            .count();
                    }
                }
            }
            (configured, enabled)
        }
        None => (0, 0),
    };
    let configured_models = models.len() + plugin_configured;
    let enabled_models = models
        .iter()
        .filter(|model| model.visible_for(control_api::HarnessClient::Cursor))
        .count()
        + plugin_enabled;
    let proxy_restart_required = if facts.proxy_launch.needs_restart(proxy_running) {
        if let Some(current_pids) = process::running_cursor_pids().await {
            if proxy_launch_still_active(facts.proxy_launch.recorded_pids(), &current_pids) {
                true
            } else {
                context.facts.write().proxy_launch = ProxyLaunch::None;
                let marker = context
                    .ca
                    .certificate_path()
                    .with_file_name("cursor-proxy-launch");
                process::env::clear_proxy_launch(&marker).await;
                false
            }
        } else {
            true
        }
    } else {
        false
    };
    let account = account::inspect_account(&account_backup_path(context)).await;
    Ok(CursorHarnessStatus {
        platform: std::env::consts::OS,
        ca: ca_state,
        http1_fallback,
        cursor_version,
        compatibility,
        compatibility_min_version: compatibility_bounds.min_string(),
        compatibility_max_version: compatibility_bounds.max_string(),
        configured_models,
        enabled_models,
        integration,
        settings_applied,
        auto_update_enabled,
        official_models: context.store.cursor_official_models().await?,
        http2_preferred,
        last_agent_http_version,
        agent_busy,
        molten_relay_enabled,
        molten_relay_configured,
        molten_relay_state,
        proxy_url: proxy_running.then_some(facts.proxy_url).flatten(),
        ca_install_command: context.ca.install_command(),
        cursor_running: None,
        proxy_restart_required,
        account_mode: account.mode,
        account_email: account.email,
        has_real_account_backup: account.has_real_backup,
    })
}

fn account_backup_path(context: &Context) -> std::path::PathBuf {
    let cert = context.ca.certificate_path();
    cert.parent()
        .and_then(|ca_dir| ca_dir.parent())
        .map(|data_dir| data_dir.join("cursor-account-backup.json"))
        .unwrap_or_else(|| cert.with_file_name("cursor-account-backup.json"))
}

/// Certificate bytes for the self-test. Read on the blocking pool because it
/// touches the filesystem.
pub(super) async fn ca_certificate(context: &Context) -> Result<Vec<u8>> {
    let path = context.ca.certificate_path();
    tokio::task::spawn_blocking(move || std::fs::read(path))
        .await
        .map_err(|error| Error::Store(format!("CA certificate task failed: {error}")))?
        .map_err(Error::from)
}

pub(super) fn proxy_port(context: &Context) -> Option<u16> {
    let facts = context.facts.read();
    facts
        .proxy_alive
        .load(Ordering::Acquire)
        .then_some(facts.proxy_port)
        .flatten()
}

pub(super) fn proxy_url(context: &Context) -> Option<String> {
    let facts = context.facts.read();
    facts
        .proxy_alive
        .load(Ordering::Acquire)
        .then(|| facts.proxy_url.clone())
        .flatten()
}

pub(super) fn ca_certificate_path(context: &Context) -> std::path::PathBuf {
    context.ca.certificate_path()
}

#[cfg(test)]
mod tests {
    use super::{Facts, Phase};
    use crate::local_app::IntegrationState;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    #[test]
    fn the_public_state_is_derived_from_what_is_actually_true() {
        assert_eq!(
            Phase::Enabled.integration(true, true),
            IntegrationState::Enabled
        );
        assert_eq!(
            Phase::Enabled.integration(false, true),
            IntegrationState::Degraded
        );
        assert_eq!(
            Phase::Enabled.integration(true, false),
            IntegrationState::Degraded
        );
        assert_eq!(
            Phase::Disabled.integration(false, false),
            IntegrationState::Disabled
        );
    }

    #[test]
    fn in_flight_phases_survive_a_polling_status_read() {
        assert_eq!(
            Phase::Enabling.integration(false, false),
            IntegrationState::Enabling
        );
        assert_eq!(
            Phase::Disabling.integration(true, true),
            IntegrationState::Disabling
        );
    }

    #[test]
    fn published_proxy_facts_track_the_proxy_task() {
        let alive = Arc::new(AtomicBool::new(false));
        let mut facts = Facts {
            proxy_launch: super::ProxyLaunch::None,
            phase: Phase::Disabled,
            backend_addr: None,
            registry: None,
            proxy_alive: alive.clone(),
            proxy_url: None,
            proxy_port: None,
        };
        assert_eq!(facts.phase, Phase::Disabled);

        alive.store(true, Ordering::Release);
        facts.phase = Phase::Enabled;
        facts.proxy_url = Some("http://127.0.0.1:1234".into());
        facts.proxy_port = Some(1234);

        assert!(facts.proxy_alive.load(Ordering::Acquire));
        assert_eq!(facts.proxy_port, Some(1234));
        assert_eq!(facts.phase, Phase::Enabled);
    }

    #[tokio::test]
    async fn commands_reply_after_their_effect_is_visible_and_shutdown_is_idempotent() {
        use crate::local_app::ca::CaManager;
        use crate::storage::{Store, TabMode, TabSettings};

        let store = Store::connect("sqlite::memory:").await.unwrap();
        let clients = crate::network::NetworkClients::new(store.clone());
        let directory = tempfile::tempdir().unwrap();
        let handle = super::IntegrationHandle::spawn_with(
            store.clone(),
            CaManager::at(directory.path().join("ca")),
            None,
            clients,
        )
        .unwrap();

        let saved = handle
            .set_tab_settings(TabSettings {
                mode: TabMode::Direct,
                address: "https://tab.example.com".into(),
            })
            .await
            .unwrap();
        assert_eq!(saved.mode, TabMode::Direct);
        // The reply is sent after the store write, so a status read cannot
        // observe the new tab mode while the old one is still persisted.
        assert_eq!(store.tab_settings().await.unwrap().mode, TabMode::Direct);

        let status = super::snapshot(handle.context()).await.unwrap();
        assert_eq!(status.integration, IntegrationState::Disabled);
        assert!(status.proxy_url.is_none());
        assert!(!status.proxy_restart_required);
        handle.context().facts.write().proxy_launch = super::ProxyLaunch::Current { pids: None };
        handle.context().publish_proxy(None, None);
        assert!(
            super::snapshot(handle.context())
                .await
                .unwrap()
                .proxy_restart_required
        );
        assert!(!super::proxy_launch_still_active(Some(&[100]), &[]));
        assert!(!super::proxy_launch_still_active(Some(&[100]), &[200]));
        assert!(super::proxy_launch_still_active(Some(&[100]), &[100, 200]));
        assert!(!super::proxy_launch_still_active(None, &[]));
        assert!(super::proxy_launch_still_active(None, &[200]));
        let (restart, disable) = tokio::join!(handle.restart_cursor(true), handle.disable());
        assert!(restart
            .unwrap_err()
            .to_string()
            .contains("请先开启 Cursor 接管"));
        disable.unwrap();
        assert!(status.http2_preferred);
        assert!(status.last_agent_http_version.is_none());
        assert!(
            !handle
                .set_http2_preferred(false)
                .await
                .unwrap()
                .http2_preferred
        );
        assert!(!store.cursor_http2_preferred().await.unwrap());
        assert!(
            handle
                .set_http2_preferred(true)
                .await
                .unwrap()
                .http2_preferred
        );
        assert!(!status.molten_relay_enabled);
        assert!(!status.molten_relay_configured);

        let updated = handle.set_molten_relay_enabled(true).await.unwrap();
        assert!(updated.molten_relay_enabled);
        assert!(updated.molten_relay_configured);
        assert_eq!(
            store.cursor_molten_relay_preference().await.unwrap(),
            Some(true)
        );

        let disabled = handle.set_molten_relay_enabled(false).await.unwrap();
        assert!(!disabled.molten_relay_enabled);
        assert!(disabled.molten_relay_configured);
        assert_eq!(
            store.cursor_molten_relay_preference().await.unwrap(),
            Some(false)
        );

        handle.shutdown().await;
        handle.shutdown().await;
    }
}
