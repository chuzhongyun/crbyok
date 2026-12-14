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
    control_auth: control::ControlAuth,
    registry: TransportRegistry,
    harness: CursorHarness,
    client_harnesses: ClientHarnessManager,
    store: Store,
    tasks: TaskGroup,
    _process_lock: ServerProcessLock,
}

impl App {
    /// Startup milestone span. `cold_ready_ms` ends once the router is built
    /// and the control token is published, which is when the frontend can make
    /// its first request; binding happens later in `bind`.
    #[tracing::instrument(
        name = "app.startup",
        skip_all,
        fields(
            app_version = %config.app_version,
            run_mode = ?config.run_mode,
            cold_ready_ms = tracing::field::Empty,
        )
    )]
    pub async fn new(mut config: Config) -> Result<Self> {
        let started = std::time::Instant::now();
        let tasks = TaskGroup::new("app");
        let process_lock = ServerProcessLock::acquire(&crate::config::managed_data_dir()?)?;
        let store = Store::connect_databases_for_run_mode(
            &config.config_database_url,
            &config.runtime_database_url,
            config.run_mode,
        )
        .await?;
        if config.use_persisted_ports {
            config
                .listen_addr
                .set_port(store.port_settings().await?.service_port);
        }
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
            Err(error) => tracing::warn!(%error, "failed to converge stale Run state"),
        }
        // Staging leftovers from a crash and interruptions between moving an
        // object to trash and deleting it are finished here, before GC trusts
        // the object tree.
        match store.recover_objects().await {
            Ok(report) if !report.is_empty() => tracing::info!(
                removed_objects = report.removed_objects,
                cleaned_entries = report.cleaned_entries,
                missing_objects = report.missing_objects,
                failed_deletes = report.failed_deletes,
                "recovered object storage"
            ),
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "object storage recovery failed"),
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
        let control = control::ControlService::new(
            store.clone(),
            provider,
            plugin_runtime,
            plugins,
            clients.clone(),
            config.app_version.clone(),
        )?
        .with_redaction(redaction);
        let harness = control.cursor_harness().clone();
        let client_harnesses = control.client_harnesses().clone();
        let mut auth = control::ControlAuth::new(config.control_token.clone(), config.listen_addr)?;
        if config.accept_desktop_webview_origins {
            auth = auth.with_desktop_webview_origins();
        }
        if let Some(ConsoleSource::Proxy(target)) = &config.console {
            auth = auth.with_development_origin(target)?;
        }
        let mut router = api::router(registry.clone(), clients)?.merge(byok);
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
        tracing::Span::current().record("cold_ready_ms", started.elapsed().as_millis() as u64);
        Ok(Self {
            router,
            control_auth: auth,
            registry,
            harness,
            client_harnesses,
            store,
            tasks,
            config,
            _process_lock: process_lock,
        })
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
        if self.config.use_persisted_ports {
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
        let address = listener.local_addr()?;
        self.control_auth.set_address(address);
        self.registry.web_cache().set_service_addr(address);
        self.harness.cleanup_stale_settings().await?;
        self.harness.set_backend_addr(address);
        self.client_harnesses.reconcile_on_startup(address).await;
        if let Err(error) = self.harness.resume_enabled().await {
            tracing::warn!(%error, "Cursor takeover could not resume; management remains available");
        }
        tracing::info!(%address, "cursor server listening");
        let _process_lock = self._process_lock;
        let registry = self.registry;
        let tasks = self.tasks;
        let harness = self.harness;
        spawn_retention_task(&tasks, self.store.clone(), shutdown.clone());
        let graceful = shutdown.clone();
        let server = axum::serve(listener, self.router)
            .with_graceful_shutdown(async move {
                graceful.cancelled().await;
            })
            .into_future();
        tokio::pin!(server);

        tokio::select! {
            result = &mut server => {
                let _ = tasks.shutdown(Duration::from_secs(2)).await;
                harness.shutdown().await;
                result?
            },
            () = shutdown.cancelled() => {
                harness.shutdown().await;
                registry.shutdown().await;
                let _ = tasks.shutdown(Duration::from_secs(2)).await;
                match tokio::time::timeout(Duration::from_secs(10), &mut server).await {
                    Ok(result) => result?,
                    Err(_) => tracing::warn!("graceful shutdown timed out; forcing server close"),
                }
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
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = ticker.tick() => prune_expired_history(&store).await,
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
    }
}
