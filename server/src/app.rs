//! Assembles server dependencies and starts the application services.
use std::{future::IntoFuture, net::SocketAddr, time::Duration};

use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::{
    api,
    config::{Config, ConsoleSource},
    control,
    cursor::{
        prompting::{PromptAssets, PromptCompiler},
        transport::TransportRegistry,
    },
    harness::ClientHarnessManager,
    local_app::{CursorHarness, ServerProcessLock},
    plugin::{PluginRegistry, PluginRuntime},
    provider::ProviderRouter,
    search::WebCache,
    storage::Store,
    tasks::TaskGroup,
    Result,
};

pub struct App {
    config: Config,
    router: axum::Router,
    startup: control::Startup,
    control_auth: control::ControlAuth,
    registry: TransportRegistry,
    harness: CursorHarness,
    client_harnesses: ClientHarnessManager,
    remote: crate::remote::RemoteService,
    store: Store,
    tasks: TaskGroup,
    _process_lock: ServerProcessLock,
}

impl App {
    pub async fn new(config: Config) -> Result<Self> {
        Self::build(config, false).await
    }

    /// Desktop windows can read configuration while the history store recovers.
    pub async fn prepare_desktop(config: Config) -> Result<Self> {
        Self::build(config, true).await
    }

    /// Startup milestone span. `cold_ready_ms` ends once the router is built
    /// and the control token is published. Binding and HTTP readiness follow.
    #[tracing::instrument(
        name = "app.startup",
        skip_all,
        fields(
            app_version = %config.app_version,
            run_mode = ?config.run_mode,
            cold_ready_ms = tracing::field::Empty,
        )
    )]
    async fn build(mut config: Config, progressive: bool) -> Result<Self> {
        let started = std::time::Instant::now();
        let tasks = TaskGroup::new("app");
        let process_lock = ServerProcessLock::acquire(&crate::config::managed_data_dir()?)?;
        let store = Store::open_locked(&config, &process_lock).await?;
        tracing::debug!(
            phase = "database",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "startup"
        );
        if config.use_persisted_ports {
            config
                .listen_addr
                .set_port(store.port_settings().await?.service_port);
        }
        let startup = control::Startup {
            history: progressive.then(CancellationToken::new),
            ..Default::default()
        };
        if !progressive {
            Self::recover_history(&store).await?;
        }
        let assets = PromptAssets::embedded()?;
        let compiler = PromptCompiler::new(assets);
        let plugin_runtime = PluginRuntime::managed()?;
        let plugins = PluginRegistry::managed(
            store.clone(),
            plugin_runtime.clone(),
            config.app_version.clone(),
        )?;
        let clients = crate::network::NetworkClients::new(store.clone());
        let redaction = crate::redaction::RedactionEngine::new();
        let provider = std::sync::Arc::new(
            ProviderRouter::new(
                store.clone(),
                plugins.clone(),
                clients.clone(),
                config.provider_request_timeout,
                config.provider_stream_idle_timeout,
            )
            .with_redaction(redaction.clone()),
        );
        let byok = api::byok::router(
            store.clone(),
            plugins.clone(),
            provider.clone(),
            Some(api::byok::NativeForwarder::new(
                store.clone(),
                clients.clone(),
                config.provider_request_timeout,
                config.provider_stream_idle_timeout,
            )),
        );
        let registry = TransportRegistry::with_plugins(
            store.clone(),
            provider.clone(),
            compiler,
            WebCache::managed()?,
            plugins.clone(),
            crate::config::managed_data_dir()?.join("rules"),
        );
        let remote_host_rpc = crate::cursor::remote_host::RemoteHostRpc::default();
        let mut control = control::ControlService::new(
            store.clone(),
            provider,
            plugin_runtime,
            plugins,
            clients.clone(),
            config.app_version.clone(),
        )?
        .with_redaction(redaction)
        .with_remote_host_rpc(remote_host_rpc.clone());
        control.capture = registry.diagnostics.clone();
        control.startup = Some(startup.clone());
        let harness = control.cursor_harness().clone();
        let client_harnesses = control.client_harnesses().clone();
        let remote = control.remote().clone();
        let mut auth = control::ControlAuth::new(config.control_token.clone(), config.listen_addr)?;
        if config.accept_desktop_webview_origins {
            auth = auth.with_desktop_webview_origins();
        }
        if let Some(ConsoleSource::Proxy(target)) = &config.console {
            auth = auth.with_development_origin(target)?;
        }
        let mut router = api::router(registry.clone(), clients, remote_host_rpc)?.merge(byok);
        // The model and external API routes must not reach history before
        // recovery. Control routes below have a narrower read-only allowlist.
        if let Some(ready) = startup.history.clone() {
            router = router.layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    let ready = ready.clone();
                    async move {
                        if !ready.is_cancelled() {
                            return Err(axum::http::StatusCode::SERVICE_UNAVAILABLE);
                        }
                        Ok(next.run(request).await)
                    }
                },
            ));
        }
        router = match &config.console {
            Some(ConsoleSource::Directory(directory)) => router.merge(control::web_router(
                control.clone(),
                directory,
                auth.clone(),
            )),
            Some(ConsoleSource::Proxy(target)) => router.merge(control::proxy_web_router(
                control.clone(),
                target.clone(),
                auth.clone(),
            )),
            None => router.merge(control::api_router(control.clone(), auth.clone())),
        };
        crate::config::publish_launch_control_token(&config.control_token)?;
        tracing::debug!(
            phase = "constructed",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "startup"
        );
        tracing::Span::current().record("cold_ready_ms", started.elapsed().as_millis() as u64);
        Ok(Self {
            router,
            startup,
            control_auth: auth,
            registry,
            harness,
            client_harnesses,
            remote,
            store,
            tasks,
            config,
            _process_lock: process_lock,
        })
    }

    async fn recover_history(store: &Store) -> Result<()> {
        let started = std::time::Instant::now();
        store.open_history().await?;
        // No Run survives a restart, so converge anything the previous process
        // left `running` before serving its first request.
        match store.recover_interrupted_runs().await {
            Ok(report) if !report.is_empty() => tracing::info!(
                interrupted_runs = report.interrupted_runs,
                interrupted_llm_calls = report.interrupted_llm_calls,
                interrupted_tool_rounds = report.interrupted_tool_rounds,
                cleared_leases = report.cleared_leases,
                "recovered stale Run state"
            ),
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        tracing::debug!(
            phase = "runs",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "startup"
        );
        // Staging leftovers from a crash and interruptions between moving an
        // object to trash and deleting it are finished here, before GC trusts
        // the object tree.
        match store.recover_object_writes().await {
            Ok(report) if report.failed_deletes > 0 => {
                return Err(crate::Error::Store(format!(
                    "object recovery failed for {} pending deletions",
                    report.failed_deletes
                )))
            }
            Ok(report) if !report.is_empty() => tracing::info!(
                removed_objects = report.removed_objects,
                cleaned_entries = report.cleaned_entries,
                failed_deletes = report.failed_deletes,
                "recovered object storage"
            ),
            Ok(_) => {}
            Err(error) => return Err(error),
        }
        tracing::debug!(
            phase = "objects",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "startup"
        );
        Ok(())
    }

    pub fn merge_router(mut self, router: axum::Router) -> Self {
        self.router = self.router.merge(control::with_control_auth(
            router,
            self.control_auth.clone(),
        ));
        self
    }

    pub async fn bind(&self) -> Result<TcpListener> {
        let requested = self.config.listen_addr;
        let listener = bind_service_listener(requested, self.config.use_persisted_ports).await?;
        self.control_auth.set_address(listener.local_addr()?);
        if self.config.use_persisted_ports && requested.port() != listener.local_addr()?.port() {
            self.store
                .set_service_port(listener.local_addr()?.port())
                .await?;
        }
        Ok(listener)
    }

    pub fn harness(&self) -> CursorHarness {
        self.harness.clone()
    }

    /// Token the frontend must send with every control API request.
    pub fn control_token(&self) -> std::sync::Arc<str> {
        self.config.control_token.clone()
    }

    /// Mints a short-lived session token for one WebView.
    ///
    /// The desktop shell calls this in-process and hands the result to the
    /// window, so the long-lived control token never reaches JavaScript.
    pub fn mint_control_session(&self) -> String {
        self.control_auth.mint_session()
    }

    /// Handle the desktop shell keeps to re-mint a session after it expires.
    pub fn control_auth_handle(&self) -> control::ControlAuth {
        self.control_auth.clone()
    }

    pub fn desktop_plugins(&self) -> Option<PluginRegistry> {
        self.registry.plugins().cloned()
    }

    pub fn store(&self) -> Store {
        self.store.clone()
    }

    pub async fn serve(self) -> Result<()> {
        let listener = self.bind().await?;
        let shutdown = CancellationToken::new();
        let signal_shutdown = shutdown.clone();
        let running = self.serve_on(listener, shutdown);
        tokio::pin!(running);
        tokio::select! {
            result = &mut running => result,
            () = shutdown_signal() => {
                tracing::info!("shutdown signal received; cancelling active runs");
                signal_shutdown.cancel();
                running.await
            }
        }
    }

    pub async fn serve_on(self, listener: TcpListener, shutdown: CancellationToken) -> Result<()> {
        let started = std::time::Instant::now();
        let address = listener.local_addr()?;
        self.control_auth.set_address(address);
        self.registry.web_cache().set_service_addr(address);
        self.harness.cleanup_stale_settings().await?;
        tracing::debug!(
            phase = "cleanup",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "startup"
        );
        let graceful = shutdown.child_token();
        let stop_http = graceful.clone();
        let server = axum::serve(listener, self.router)
            .with_graceful_shutdown(async move {
                graceful.cancelled().await;
            })
            .into_future();
        tokio::pin!(server);

        if let Some(ready) = &self.startup.history {
            let recovery = tokio::select! {
                result = &mut server => return result.map_err(Into::into),
                () = shutdown.cancelled() => return Ok(()),
                result = Self::recover_history(&self.store) => result,
            };
            if let Err(error) = recovery {
                tracing::error!(%error, "history unavailable; configuration remains read-only");
                self.startup.history_failed.cancel();
                self.store.pool().close().await;
                tokio::select! {
                    result = &mut server => return result.map_err(Into::into),
                    () = shutdown.cancelled() => return Ok(()),
                }
            }
            ready.cancel();
        }
        self.harness.set_backend(address, self.registry.clone());
        let clients = self.client_harnesses;
        let remote_recovery = self.remote.clone();
        let cursor = self.harness.clone();
        let startup = self.startup;
        let stopping = startup.stopping.clone();
        // Each owner serializes its own writes. Independent reads can now
        // run while e.g. the OS credential store is still responding.
        self.tasks.spawn("app.clients", async move {
            clients.reconcile_on_startup(address).await;
            startup.clients.cancel();
            tracing::debug!(
                phase = "clients",
                elapsed_ms = started.elapsed().as_millis() as u64,
                "startup"
            );
        });
        let cancel = self.tasks.cancellation();
        self.tasks.spawn("app.remote-and-cursor", async move {
            remote_recovery.reconcile_on_startup().await;
            startup.remote.cancel();
            tracing::debug!(
                phase = "remote",
                elapsed_ms = started.elapsed().as_millis() as u64,
                "startup"
            );
            // The proxy must see the restored remote routing policy from
            // its first request. Never start it on the way out.
            if cancel.is_cancelled() {
                return;
            }
            if let Err(error) = cursor.resume_enabled().await {
                tracing::warn!(%error, "Cursor takeover could not resume; management remains available");
            }
            startup.cursor.cancel();
            tracing::debug!(phase="cursor", elapsed_ms=started.elapsed().as_millis() as u64, "startup");
        });
        tracing::debug!(
            phase = "http",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "startup"
        );
        tracing::info!(%address, "cursor server listening");
        let _process_lock = self._process_lock;
        let registry = self.registry;
        let tasks = self.tasks;
        let harness = self.harness;
        let remote = self.remote;
        spawn_retention_task(&tasks, self.store.clone(), tasks.cancellation());
        let fatal = self.store.integrity_failure();
        if !self.store.is_memory() {
            let backfill = self.store.clone();
            let stop = tasks.cancellation();
            tasks.spawn("app.overview", async move {
                backfill.backfill_overview(stop).await;
            });
            let store = self.store.clone();
            let cancel = tasks.cancellation();
            tasks.spawn("app.integrity", async move {
                store.supervise_integrity(cancel).await;
            });
            let cancel = tasks.cancellation();
            let store = self.store.clone();
            tasks.spawn("app.object-audit", async move {
                tokio::select! {
                    _ = cancel.cancelled() => (),
                    _ = async {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        match store.audit_live_objects().await {
                            Ok(0) => (),
                            Ok(missing_objects) => tracing::warn!(missing_objects, "missing live objects"),
                            Err(error) => tracing::warn!(%error, "object storage audit failed"),
                        }
                    } => (),
                }
            });
        }
        let result = tokio::select! {
            result = &mut server => Some(result),
            () = shutdown.cancelled() => None,
            () = fatal.cancelled() => None,
        };
        stop_http.cancel();
        stopping.cancel();
        // Finish the startup owners before stopping what they may have started.
        let report = tasks.shutdown(Duration::from_secs(2)).await;
        remote.shutdown().await;
        harness.shutdown().await;
        let transports_closed = registry.shutdown().await;
        if let Some(result) = result {
            result?;
        } else {
            match tokio::time::timeout(Duration::from_secs(10), &mut server).await {
                Ok(result) => result?,
                Err(_) => return Err(crate::Error::Store("graceful shutdown timed out".into())),
            }
        }
        if fatal.is_cancelled() {
            return Err(crate::Error::Store("runtime integrity failure".into()));
        }
        if transports_closed && report.aborted == 0 && report.failed == 0 && shutdown.is_cancelled()
        {
            if let Err(error) = self.store.finish_generation().await {
                tracing::warn!(%error,"full check required on next launch");
            }
        }
        Ok(())
    }
}

/// Startup delay before the first retention pass, so pruning never competes with
/// the first Run of the session.
const RETENTION_STARTUP_DELAY: Duration = Duration::from_secs(60);
const RETENTION_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// Deletes Conversation history older than the configured retention window.
///
/// Runs off the serving path: each pass takes the store write lock, so an active
/// Run delays it rather than the other way round.
fn spawn_retention_task(tasks: &TaskGroup, store: Store, shutdown: CancellationToken) {
    tasks.spawn("app.retention", async move {
        let mut ticker = tokio::time::interval_at(
            tokio::time::Instant::now() + RETENTION_STARTUP_DELAY,
            RETENTION_INTERVAL,
        );
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut pressure = tokio::time::interval_at(
            tokio::time::Instant::now() + RETENTION_STARTUP_DELAY + Duration::from_secs(60),
            Duration::from_secs(60),
        );
        pressure.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = ticker.tick() => {
                    prune_expired_history(&store).await;
                    pressure.reset();
                    continue;
                },
                _ = pressure.tick() => (),
                _ = store.quota_signals.changed.notified() => (),
            }
            if let Err(error) = store.check_storage_pressure(crate::storage::now_ms()).await {
                tracing::warn!(%error, "storage quota check failed");
            }
        }
    });
}

async fn prune_expired_history(store: &Store) {
    let now_ms = crate::storage::now_ms();
    // Object and diagnostic TTLs run on every pass, even when conversation
    // retention is off: cache, staging, trace, and call payloads are disposable
    // and would otherwise accumulate until the disk fills. The same pass evicts
    // every unreferenced object once the quota reaches its high watermark.
    match store.retention_pass(now_ms).await {
        Ok(report) if !report.is_empty() => tracing::info!(
            removed_objects = report.objects.removed_objects,
            pressure_objects = report.pressure_objects.removed_objects,
            removed_bytes = report.removed_bytes(),
            removed_trace_summaries = report.removed_trace_summaries,
            removed_call_summaries = report.removed_call_summaries,
            "expired data sweep finished"
        ),
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "expired data sweep failed"),
    }

    let retention = match store.storage_retention().await {
        Ok(retention) => retention,
        Err(error) => {
            tracing::warn!(%error, "cannot read the storage retention setting");
            return;
        }
    };
    let Some(cutoff_ms) = retention.cutoff_ms(now_ms) else {
        return;
    };
    let conversation_ids = match store.expired_conversation_ids(cutoff_ms).await {
        Ok(ids) => ids,
        Err(error) => {
            tracing::warn!(%error, "cannot list expired Conversations");
            return;
        }
    };
    if conversation_ids.is_empty() {
        return;
    }
    match store
        .prune_conversations(
            &conversation_ids,
            Some(cutoff_ms),
            crate::storage::PruneMode::Delete,
        )
        .await
    {
        Ok(outcomes) => {
            let removed = outcomes
                .iter()
                .filter(|outcome| !outcome.disposition.is_skipped())
                .count();
            let skipped = outcomes.len() - removed;
            tracing::info!(
                candidates = conversation_ids.len(),
                removed,
                skipped,
                retention_days = retention.retention_days,
                "storage retention pass finished"
            );
        }
        Err(error) => tracing::warn!(%error, "storage retention pass failed"),
    }
}

async fn bind_service_listener(
    requested: SocketAddr,
    allow_random_fallback: bool,
) -> Result<TcpListener> {
    match TcpListener::bind(requested).await {
        Ok(listener) => Ok(listener),
        Err(error) if allow_random_fallback && requested.port() != 0 => {
            tracing::warn!(%requested, %error, "configured service port unavailable; selecting a random port");
            Ok(TcpListener::bind(SocketAddr::new(requested.ip(), 0)).await?)
        }
        Err(error) => Err(error.into()),
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = terminate => {} }
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    use axum::{
        body::Body,
        http::{header, Request, StatusCode},
        routing::post,
        Router,
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    #[tokio::test]
    async fn routes_added_after_app_construction_share_control_auth_and_bound_port() {
        let directory = tempfile::tempdir().unwrap();
        let (config_database_url, runtime_database_url) = crate::config::split_database_url(
            &format!("sqlite://{}", directory.path().join("auth.db").display()),
        );
        let config = Config {
            listen_addr: "127.0.0.1:0".parse().unwrap(),
            database_url: config_database_url.clone(),
            config_database_url,
            runtime_database_url,
            run_mode: None,
            provider_request_timeout: Duration::from_secs(1),
            provider_stream_idle_timeout: Duration::from_secs(1),
            console: None,
            use_persisted_ports: false,
            control_token: Arc::from("merged-route-test-token"),
            accept_desktop_webview_origins: false,
            app_version: env!("CARGO_PKG_VERSION").into(),
        };
        let duplicate_config = Config {
            control_token: Arc::from("rejected-instance-token"),
            ..config.clone()
        };
        let app = App::new(config)
            .await
            .unwrap()
            .merge_router(Router::new().route(
                "/__byok-api__/api/v2/desktop/open-external-url",
                post(|| async { StatusCode::NO_CONTENT }),
            ));
        let listener = app.bind().await.unwrap();
        let token_path = crate::config::control_token_path().unwrap();
        let published = std::fs::read_to_string(&token_path).unwrap();
        assert!(App::new(duplicate_config).await.is_err());
        assert_eq!(std::fs::read_to_string(token_path).unwrap(), published);
        let host = listener.local_addr().unwrap().to_string();
        // Reconciliation has not run yet. Auth must precede the guard, and
        // the real nested router must still serve independent resources.
        for (method, path, authorized, expected) in [
            (
                "PUT",
                "harness/cursor/enabled",
                false,
                StatusCode::UNAUTHORIZED,
            ),
            (
                "PUT",
                "harness/cursor/enabled",
                true,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            ("GET", "meta", true, StatusCode::OK),
        ] {
            let mut builder = Request::builder()
                .method(method)
                .uri(format!("/__byok-api__/api/v2/{path}"))
                .header(header::HOST, &host);
            if authorized {
                builder = builder.header("x-byok-token", "merged-route-test-token");
            }
            let response = app
                .router
                .clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
        let request = || {
            Request::builder()
                .method("POST")
                .uri("/__byok-api__/api/v2/desktop/open-external-url")
                .header(header::HOST, &host)
        };
        let response = app
            .router
            .clone()
            .oneshot(request().body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let response = app
            .router
            .clone()
            .oneshot(
                request()
                    .header("x-byok-token", "merged-route-test-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let response = app
            .router
            .clone()
            .oneshot(
                request()
                    .header("x-byok-token", "merged-route-test-token")
                    .header(header::ORIGIN, "http://attacker.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        // The live Cursor router and authenticated diagnostics must see the
        // same capture, even when a packet fails before model selection.
        app.startup.cursor.cancel();
        app.startup.clients.cancel();
        app.startup.remote.cancel();
        let capture = |action: &str| {
            app.router.clone().oneshot(
                Request::post("/__byok-api__/api/v2/diagnostics/capture")
                    .header(header::HOST, &host)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("x-byok-token", "merged-route-test-token")
                    .body(Body::from(serde_json::json!({"action":action}).to_string()))
                    .unwrap(),
            )
        };
        assert_eq!(capture("start").await.unwrap().status(), StatusCode::OK);
        let packet = Request::post("/aiserver.v1.BidiService/BidiAppend")
            .header(header::HOST, &host)
            .header(header::CONTENT_TYPE, "application/proto")
            .body(Body::from(vec![0xff]))
            .unwrap();
        let _ = app.router.clone().oneshot(packet).await.unwrap();
        let result = capture("stop").await.unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(result.into_body(), 4096)
            .await
            .unwrap();
        let summary: control_api::DiagnosticsCapture = serde_json::from_slice(&bytes).unwrap();
        assert!(summary
            .findings
            .contains(&control_api::CursorFinding::ProtocolError));
    }
}
