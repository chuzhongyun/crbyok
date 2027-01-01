//! Maps request IDs to active transport handles.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use tokio::sync::{mpsc, Mutex, Notify};

use crate::{
    cursor::{
        conversation::ConversationRegistry, prompting::PromptCompiler,
        services::observability::CursorTraceService,
    },
    plugin::PluginRegistry,
    provider::Provider,
    search::WebCache,
    storage::Store,
    tasks::TaskGroup,
    Result,
};

use super::{OutputHub, TransportHandle};

#[derive(Clone)]
pub struct TransportRegistry {
    pub(crate) diagnostics: crate::cursor::diagnostics::Recorder,
    inner: Arc<RegistryInner>,
}

const RUN_SLOTS: usize = 128;
const WAIT_ROUTE_TIMEOUT: Duration = Duration::from_secs(30);
const FAILED_ROUTE_TTL: Duration = Duration::from_secs(30);

struct RegistryInner {
    http1_fallback: AtomicBool,
    fallback_requested: Notify,
    last_agent_http: parking_lot::RwLock<Option<&'static str>>,
    run_slots: Arc<tokio::sync::Semaphore>,
    local: Mutex<HashMap<String, LocalTransport>>,
    official_models: parking_lot::RwLock<[std::collections::HashSet<String>; 2]>,
    next_local_generation: AtomicU64,
    upstream: Mutex<HashMap<String, u64>>,
    finished: parking_lot::Mutex<HashMap<String, Instant>>,
    admissions: parking_lot::Mutex<HashMap<String, std::sync::Weak<Mutex<()>>>>,
    failed: Mutex<HashMap<String, FailedRoute>>,
    route_changed: Notify,
    store: Store,
    traces: CursorTraceService,
    web_cache: WebCache,
    plugins: Option<PluginRegistry>,
    conversations: ConversationRegistry,
    /// Owns every task spawned for a transport (actor, reaper, upstream).
    tasks: TaskGroup,
}

#[derive(Clone)]
struct LocalTransport {
    generation: u64,
    handle: TransportHandle,
}

#[derive(Clone)]
struct FailedRoute {
    reason: String,
    recorded_at: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportRoute {
    Local,
    Upstream(u64),
    Failed(String),
}

impl TransportRegistry {
    pub fn new(store: Store, provider: Arc<dyn Provider>, compiler: PromptCompiler) -> Self {
        Self::with_web_cache(store, provider, compiler, WebCache::default())
    }

    pub fn with_web_cache(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        web_cache: WebCache,
    ) -> Self {
        Self::build(store, provider, compiler, web_cache, None, None)
    }

    /// 附带本地 rules 目录的构造;编译请求上下文时会合并该目录下的 md 规则。
    pub fn with_local_rules(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        local_rules_dir: std::path::PathBuf,
    ) -> Self {
        Self::build(
            store,
            provider,
            compiler,
            WebCache::default(),
            None,
            Some(local_rules_dir),
        )
    }

    pub fn with_plugins(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        web_cache: WebCache,
        plugins: PluginRegistry,
        local_rules_dir: std::path::PathBuf,
    ) -> Self {
        Self::build(
            store,
            provider,
            compiler,
            web_cache,
            Some(plugins),
            Some(local_rules_dir),
        )
    }

    fn build(
        store: Store,
        provider: Arc<dyn Provider>,
        compiler: PromptCompiler,
        web_cache: WebCache,
        plugins: Option<PluginRegistry>,
        local_rules_dir: Option<std::path::PathBuf>,
    ) -> Self {
        let tasks = TaskGroup::new("transport");
        Self {
            diagnostics: Default::default(),
            inner: Arc::new(RegistryInner {
                http1_fallback: AtomicBool::new(false),
                fallback_requested: Default::default(),
                last_agent_http: Default::default(),
                run_slots: Arc::new(tokio::sync::Semaphore::new(RUN_SLOTS)),
                local: Mutex::new(HashMap::new()),
                official_models: Default::default(),
                next_local_generation: AtomicU64::new(1),
                upstream: Mutex::new(HashMap::new()),
                finished: Default::default(),
                admissions: Default::default(),
                failed: Mutex::new(HashMap::new()),
                route_changed: Notify::new(),
                traces: CursorTraceService::new(store.clone(), &tasks),
                conversations: ConversationRegistry::new(
                    store.clone(),
                    provider,
                    compiler,
                    web_cache.clone(),
                    plugins.clone(),
                    local_rules_dir,
                    tasks.clone(),
                ),
                store,
                web_cache,
                plugins,
                tasks,
            }),
        }
    }

    pub(crate) fn tasks(&self) -> &TaskGroup {
        &self.inner.tasks
    }

    pub(crate) fn try_run_slot(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        self.inner.run_slots.clone().try_acquire_owned().ok()
    }

    pub(crate) async fn agent_busy(&self) -> bool {
        if self.inner.run_slots.available_permits() < RUN_SLOTS {
            return true;
        }
        if !self.inner.local.lock().await.is_empty() {
            return true;
        }
        !self.inner.upstream.lock().await.is_empty()
    }

    /// A transport failure affects the next client negotiation only. Don't
    /// replay input, change the saved preference or disturb active streams.
    pub(crate) fn request_http1(&self, reason: &'static str) {
        if !self.inner.http1_fallback.swap(true, Ordering::Relaxed) {
            self.diagnostics.record(
                None,
                crate::cursor::diagnostics::Observation::Fallback { reason },
            );
            self.inner.fallback_requested.notify_one();
            tracing::warn!(%reason, "Cursor will use HTTP/1.1 on next negotiation");
        }
    }

    pub(crate) async fn wait_http1_request(&self) {
        self.inner.fallback_requested.notified().await;
    }

    pub(crate) fn http1_fallback(&self) -> bool {
        self.inner.http1_fallback.load(Ordering::Relaxed)
    }

    pub(crate) fn reset_agent_http(&self) {
        self.inner.http1_fallback.store(false, Ordering::Relaxed);
        self.observe_agent_http(None);
    }

    pub(crate) fn observe_agent_http(&self, version: Option<&'static str>) {
        *self.inner.last_agent_http.write() = version;
    }

    pub(crate) fn last_agent_http(&self) -> Option<String> {
        self.inner.last_agent_http.read().map(str::to_owned)
    }

    pub(crate) fn record_catalog(&self, usable: bool, ids: impl Iterator<Item = String>) {
        let ids = ids
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .take(8192)
            .collect();
        self.inner.official_models.write()[usize::from(usable)] = ids;
    }

    pub(crate) fn official_model(&self, id: &str) -> bool {
        id == "default"
            || self
                .inner
                .official_models
                .read()
                .iter()
                .any(|list| list.contains(id))
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    pub fn trace(
        &self,
        request_id: &str,
    ) -> crate::cursor::services::observability::CursorTraceRecorder {
        self.inner.traces.recorder(request_id)
    }

    pub fn web_cache(&self) -> &WebCache {
        &self.inner.web_cache
    }

    pub fn plugins(&self) -> Option<&PluginRegistry> {
        self.inner.plugins.as_ref()
    }

    pub fn conversations(&self) -> &ConversationRegistry {
        &self.inner.conversations
    }

    pub async fn get_or_create(&self, request_id: &str) -> Result<TransportHandle> {
        Ok(self.get_or_create_for_append(request_id, false).await?.0)
    }

    pub(crate) async fn get_or_create_for_append(
        &self,
        request_id: &str,
        replace_closing: bool,
    ) -> Result<(TransportHandle, bool)> {
        let mut local = self.inner.local.lock().await;
        if let Some(transport) = local.get(request_id) {
            if transport.handle.accepting_appends() || !replace_closing {
                return Ok((transport.handle.clone(), false));
            }
        }
        local.remove(request_id);
        let (commands, receiver) = mpsc::channel(128);
        let output = Arc::new(OutputHub::default());
        let trace = self.inner.traces.recorder(request_id);
        trace.resume();
        let handle = TransportHandle::new(
            request_id.into(),
            commands,
            output,
            trace,
            self.diagnostics.clone(),
        );
        let generation = self
            .inner
            .next_local_generation
            .fetch_add(1, Ordering::Relaxed);
        local.insert(
            request_id.into(),
            LocalTransport {
                generation,
                handle: handle.clone(),
            },
        );
        self.inner.failed.lock().await.remove(request_id);
        drop(local);
        self.inner.route_changed.notify_waiters();
        self.inner
            .conversations
            .bind_transport(handle.clone(), receiver);

        let registry = Arc::downgrade(&self.inner);
        let request_id = request_id.to_string();
        let lifecycle = handle.clone();
        self.inner.tasks.spawn("transport.reaper", async move {
            lifecycle.wait_transport_closed().await;
            if let Some(registry) = registry.upgrade() {
                let mut local = registry.local.lock().await;
                if local
                    .get(&request_id)
                    .is_some_and(|transport| transport.generation == generation)
                {
                    local.remove(&request_id);
                }
            }
        });
        Ok((handle, true))
    }

    pub async fn local(&self, request_id: &str) -> Option<TransportHandle> {
        self.inner
            .local
            .lock()
            .await
            .get(request_id)
            .map(|transport| transport.handle.clone())
    }

    // Serialize only admissions for this request. A slow model lookup must
    // never hold a registry-wide lock while awaiting SQLite or the network.
    pub(crate) async fn admit_append(&self, id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let gate = {
            let mut map = self.inner.admissions.lock();
            if map.len() > 256 {
                map.retain(|_, v| v.strong_count() > 0);
            }
            match map.get(id).and_then(std::sync::Weak::upgrade) {
                Some(gate) => gate,
                None => {
                    let gate = Arc::new(Mutex::new(()));
                    map.insert(id.to_owned(), Arc::downgrade(&gate));
                    gate
                }
            }
        };
        gate.lock_owned().await
    }

    pub(crate) fn recently_finished(&self, id: &str) -> bool {
        self.inner
            .finished
            .lock()
            .get(id)
            .is_some_and(|t| t.elapsed() <= FAILED_ROUTE_TTL)
    }

    pub async fn mark_upstream(&self, request_id: &str) {
        let mut upstream = self.inner.upstream.lock().await;
        let generation = self
            .inner
            .next_local_generation
            .fetch_add(1, Ordering::Relaxed);
        self.inner.finished.lock().remove(request_id);
        upstream.insert(request_id.into(), generation);
        self.inner.failed.lock().await.remove(request_id);
        drop(upstream);
        self.inner.route_changed.notify_waiters();
    }

    pub async fn upstream(&self, request_id: &str) -> bool {
        self.inner.upstream.lock().await.contains_key(request_id)
    }

    pub async fn fail_route(&self, request_id: &str, reason: impl Into<String>) {
        let local = self.inner.local.lock().await;
        if local.contains_key(request_id) {
            return;
        }
        let upstream = self.inner.upstream.lock().await;
        if upstream.contains_key(request_id) {
            return;
        }
        let now = Instant::now();
        let mut failed = self.inner.failed.lock().await;
        failed.retain(|_, entry| {
            now.saturating_duration_since(entry.recorded_at) <= FAILED_ROUTE_TTL
        });
        failed.insert(
            request_id.into(),
            FailedRoute {
                reason: reason.into(),
                recorded_at: now,
            },
        );
        drop(failed);
        drop(upstream);
        drop(local);
        self.inner.route_changed.notify_waiters();
    }

    pub async fn wait_route(&self, request_id: &str) -> TransportRoute {
        self.wait_route_with_timeout(request_id, WAIT_ROUTE_TIMEOUT)
            .await
    }

    pub async fn wait_route_with_timeout(
        &self,
        request_id: &str,
        timeout: Duration,
    ) -> TransportRoute {
        match tokio::time::timeout(timeout, async {
            loop {
                let changed = self.inner.route_changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if self.inner.local.lock().await.contains_key(request_id) {
                    return TransportRoute::Local;
                }
                if let Some(generation) = self.inner.upstream.lock().await.get(request_id).copied()
                {
                    return TransportRoute::Upstream(generation);
                }
                if let Some(entry) = self.inner.failed.lock().await.get(request_id).cloned() {
                    if Instant::now().saturating_duration_since(entry.recorded_at)
                        <= FAILED_ROUTE_TTL
                    {
                        return TransportRoute::Failed(entry.reason);
                    }
                }
                changed.await;
            }
        })
        .await
        {
            Ok(route) => route,
            Err(_) => {
                tracing::warn!(request_id, "RunSSE route wait timed out");
                TransportRoute::Failed("timed out waiting for Cursor BidiAppend route".into())
            }
        }
    }

    pub fn finish_upstream(&self, request_id: String, generation: u64) {
        let registry = self.clone();
        self.inner
            .tasks
            .spawn("transport.upstream.finish", async move {
                let mut upstream = registry.inner.upstream.lock().await;
                if upstream.get(&request_id) == Some(&generation) {
                    upstream.remove(&request_id);
                    let mut finished = registry.inner.finished.lock();
                    finished.retain(|_, t| t.elapsed() <= FAILED_ROUTE_TTL);
                    if finished.len() < 4096 {
                        finished.insert(request_id, Instant::now());
                    }
                }
            });
    }

    pub async fn shutdown(&self) -> bool {
        let mut closed = true;
        self.inner.conversations.shutdown().await;
        let handles = std::mem::take(&mut *self.inner.local.lock().await);
        self.inner.upstream.lock().await.clear();
        self.inner.failed.lock().await.clear();
        for transport in handles.into_values() {
            transport.handle.disconnect().await;
            closed &= tokio::time::timeout(
                std::time::Duration::from_secs(2),
                transport.handle.wait_transport_closed(),
            )
            .await
            .is_ok();
        }
        let report = self
            .inner
            .tasks
            .shutdown(std::time::Duration::from_secs(5))
            .await;
        tracing::info!(
            joined = report.joined,
            aborted = report.aborted,
            failed = report.failed,
            "transport task group stopped"
        );
        closed && report.failed == 0 && report.aborted == 0
    }
}
