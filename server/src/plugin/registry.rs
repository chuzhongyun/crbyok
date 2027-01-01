//! Thin facade orchestrating plugin catalog, state, worker pool, OAuth sessions, and invocation.
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, Mutex as StdMutex, Weak},
    time::{Duration, Instant},
};

use serde::Serialize;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, OwnedSemaphorePermit, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;

use super::{
    agent::{self, Backend, Kind},
    browsers::{self, DetectedBrowser},
    catalog::{PluginCatalog, PluginEntry, StaticPluginInfo},
    data::PluginDataStore,
    descriptor::{
        parse_model_id, PluginDescriptor, PluginModelDescriptor, PluginProviderDescriptor,
        PluginResourceDescriptor, PluginResourceView, ProviderDefinition, ResourceActionResponse,
        ResourceActionResult, ResourceDefinition, ResourcePresentation, FORM_ADD_METHOD,
    },
    invoke::{self, PluginInvocationPlan},
    marketplace::{PluginInstallPhase, PluginInstallProgress},
    oauth_callback::CallbackRequest,
    oauth_session::{
        self, OAuth2Poll, OAuthBeginResponse, OAuthPollResponse, OAuthPollWork, OAuthSessionStore,
    },
    runtime::PluginRuntime,
    scheduler::{self, ResourceSlotTracker},
    state::{
        PluginSettings, PluginSettingsPatch, PluginStateStore, ResourceConcurrencySetting,
        ResourceDraft, ResourcePatch, ResourceRecord, StoredModel,
    },
    worker::PluginWorker,
    worker_pool::WorkerPool,
};
use crate::{
    model::ModelInvocation,
    provider::{CallRecorder, ProviderStream},
    storage::Store,
    Error, Result,
};

const MAX_IMPORT_DRAFTS: usize = 256;
const MAX_CONCURRENT_INSTALLS: usize = 4;
const TERMINAL_PROGRESS_TTL: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
struct TrackedInstallProgress {
    progress: PluginInstallProgress,
    updated_at: Instant,
}

impl TrackedInstallProgress {
    fn is_expired(&self, now: Instant) -> bool {
        matches!(
            self.progress.phase,
            PluginInstallPhase::Completed | PluginInstallPhase::Failed
        ) && now.saturating_duration_since(self.updated_at) >= TERMINAL_PROGRESS_TTL
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginModelReadiness {
    Ready,
    RuntimeUnavailable,
    ResourceUnavailable,
    ModelUnavailable,
}

#[derive(Clone)]
pub struct PluginRegistry {
    inner: Arc<RegistryInner>,
}

struct RegistryInner {
    store: Store,
    runtime: PluginRuntime,
    catalog: PluginCatalog,
    state: PluginStateStore,
    entries: RwLock<Option<Vec<PluginEntry>>>,
    workers: WorkerPool,
    oauth: OAuthSessionStore,
    install_tasks: RwLock<BTreeMap<String, TrackedInstallProgress>>,
    install_semaphore: Arc<Semaphore>,
    plugin_op_locks: PluginOpLocks,
    slots: Arc<ResourceSlotTracker>,
    agent: agent::Session,
    codex: agent::Session,
}

#[derive(Default)]
struct PluginOpLocks {
    locks: StdMutex<HashMap<String, Weak<AsyncMutex<()>>>>,
}

impl PluginOpLocks {
    async fn lock(&self, plugin_id: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut map = self.locks.lock().expect("plugin op locks poisoned");
            map.retain(|_, weak| weak.strong_count() > 0);
            map.get(plugin_id)
                .and_then(Weak::upgrade)
                .unwrap_or_else(|| {
                    let fresh = Arc::new(AsyncMutex::new(()));
                    map.insert(plugin_id.to_owned(), Arc::downgrade(&fresh));
                    fresh
                })
        };
        lock.lock_owned().await
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResponse {
    pub added: usize,
    pub updated: usize,
    pub warnings: Vec<String>,
    pub model_sync_error: Option<String>,
}

impl PluginRegistry {
    pub fn managed(store: Store, runtime: PluginRuntime, app_version: String) -> Result<Self> {
        let data = PluginDataStore::managed()?;
        Ok(Self {
            inner: Arc::new(RegistryInner {
                store,
                runtime,
                catalog: PluginCatalog::managed(app_version)?,
                state: PluginStateStore::new(data),
                entries: RwLock::new(None),
                workers: WorkerPool::new(),
                oauth: OAuthSessionStore::new(),
                install_tasks: RwLock::new(BTreeMap::new()),
                install_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_INSTALLS)),
                plugin_op_locks: PluginOpLocks::default(),
                slots: Arc::new(ResourceSlotTracker::new()),
                agent: Default::default(),
                codex: Default::default(),
            }),
        })
    }

    fn session(&self, kind: Kind) -> &agent::Session {
        match kind {
            Kind::Antigravity => &self.inner.agent,
            Kind::Codex => &self.inner.codex,
        }
    }

    pub(super) fn antigravity_installed(&self) -> bool {
        self.inner.catalog.agent_installed(Kind::Antigravity)
    }

    pub async fn antigravity_accounts(
        &self,
        op: agent::profiles::Operation,
    ) -> std::result::Result<agent::profiles::Accounts, String> {
        agent::profiles::manage(self, &self.inner.agent, op)
            .await
            .map_err(str::to_owned)
    }

    async fn agent_access<T>(
        &self,
        kind: Kind,
        grant: impl FnOnce(&PluginSettings, &agent::Session, Backend) -> Option<T>,
    ) -> Option<T> {
        let id = kind.id();
        if !self
            .inner
            .catalog
            .installed_root()
            .join(kind.directory())
            .is_dir()
        {
            return None;
        }
        let _guard = self.lock_plugin_op(id).await;
        let settings = self.inner.state.plugin_settings(id).await.ok()?;
        if !settings.enabled || !self.inner.catalog.agent_installed(kind) {
            return None;
        }
        let backend = match kind {
            Kind::Antigravity => agent::profiles::Accounts::load(self.state())
                .await
                .ok()?
                .backend()
                .ok()?,
            Kind::Codex => {
                let selected = self.active_codex_account().await?;
                Backend::Codex(self.clone(), selected.id)
            }
        };
        grant(&settings, self.session(kind), backend)
    }

    async fn active_codex_account(&self) -> Option<ResourceRecord> {
        self.inner
            .state
            .resources(Kind::Codex.id(), "chatgpt-plan")
            .await
            .ok()?
            .into_iter()
            .find(|r| r.preferred && r.state.is_ready(super::state::now_ms()))
    }

    pub(super) async fn codex_token(
        &self,
        account_id: &str,
    ) -> std::result::Result<(String, i64), &'static str> {
        let mut record = self
            .active_codex_account()
            .await
            .filter(|r| r.id == account_id)
            .ok_or("auth")?;
        let now = super::state::now_ms();
        if record.private_data["expiresAtMs"]
            .as_i64()
            .unwrap_or_default()
            <= now + 120_000
        {
            let executable = self.executable().map_err(|_| "runtime")?;
            let entry = self
                .find_entry(&executable, Kind::Codex.id())
                .await
                .map_err(|_| "auth")?;
            record = self
                .prepare_resource(&entry, "chatgpt-plan", record)
                .await
                .map_err(|_| "auth")?;
        }
        let data = &record.private_data;
        let scopes = data["scopes"].as_array().ok_or("auth")?;
        if !record.preferred
            || !record.state.is_ready(now)
            || !["chatgpt.tokens.use.direct", "resource.invoke"]
                .iter()
                .all(|s| scopes.iter().any(|v| v == *s))
        {
            return Err("auth");
        }
        let expires = data["expiresAtMs"]
            .as_i64()
            .filter(|x| *x > now)
            .ok_or("auth")?;
        Ok((
            data["accessToken"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("auth")?
                .to_owned(),
            expires,
        ))
    }

    /// Inspect the official catalog without granting Cursor access or opening a chat.
    pub(crate) async fn agent_models(&self, plugin_id: &str) -> Result<Vec<agent::cursor::Choice>> {
        let kind = Kind::from_id(plugin_id)
            .ok_or_else(|| Error::Config("Expected a built-in agent".into()))?;
        let Some((session, backend)) = self
            .agent_access(kind, |_, agent, backend| Some((agent.cursor(), backend)))
            .await
        else {
            return Ok(Vec::new());
        };
        Ok(session.catalog(&backend, true).await)
    }

    pub(crate) async fn cursor_agent(&self, kind: Kind) -> Option<agent::cursor::CursorAgent> {
        self.agent_access(kind, |settings, agent, backend| {
            settings.cursor_acp.then(|| agent::cursor::CursorAgent {
                sessions: agent.cursor(),
                hidden_models: settings.hidden_cursor_models.clone(),
                backend,
            })
        })
        .await
    }
    pub(crate) async fn agent_delegate(&self, kind: Kind) -> Option<agent::Delegate> {
        self.agent_access(kind, |settings, agent, backend| {
            (settings.enabled_clients == [control_api::HarnessClient::Cursor])
                .then(|| agent.delegate(backend, self.store().clone()))
        })
        .await
    }
    pub async fn agent_status(&self, kind: Kind) -> std::result::Result<&'static str, String> {
        let backend = self
            .agent_access(kind, |_, _, backend| Some(backend))
            .await
            .ok_or("disabled")?;
        agent::status(backend).await
    }
    pub async fn connect_agent(
        &self,
        kind: Kind,
        id: String,
        emit: impl Fn(serde_json::Value) -> bool + Send + Sync + 'static,
    ) -> std::result::Result<(), String> {
        self.agent_access(kind, |_, agent, backend| {
            agent.start(backend, id, emit);
            Some(())
        })
        .await
        .ok_or_else(|| "disabled".into())
    }
    pub fn agent_command(
        &self,
        kind: Kind,
        id: &str,
        action: agent::Action,
    ) -> std::result::Result<(), String> {
        self.session(kind).send(id, action, self.store())
    }

    /// 列表接口：并行拼装静态能力与本地落盘资源摘要，不冷启动任何插件 Worker。
    pub async fn plugins(&self) -> Vec<PluginDescriptor> {
        let Some(executable) = self.inner.runtime.executable() else {
            let manifests = self.inner.catalog.manifests();
            return futures_util::future::join_all(manifests.into_iter().map(|info| async move {
                let settings = self
                    .inner
                    .state
                    .plugin_settings(&info.manifest.id)
                    .await
                    .unwrap_or_default();
                static_descriptor(info, settings)
            }))
            .await;
        };
        let entries = self.entries(&executable).await;
        futures_util::future::join_all(entries.iter().map(|entry| self.descriptor_summary(entry)))
            .await
    }

    /// 单插件详情接口：按需启动该插件 Worker 并执行 `resource.present` 返回完整展示与配额指标。
    pub async fn plugin(&self, plugin_id: &str) -> Result<PluginDescriptor> {
        let Some(executable) = self.inner.runtime.executable() else {
            let info = self
                .inner
                .catalog
                .manifests()
                .into_iter()
                .find(|info| info.manifest.id == plugin_id)
                .ok_or_else(|| Error::RunNotFound(format!("plugin {plugin_id}")))?;
            let settings = self
                .inner
                .state
                .plugin_settings(plugin_id)
                .await
                .unwrap_or_default();
            return Ok(static_descriptor(info, settings));
        };
        let entry = self.find_entry(&executable, plugin_id).await?;
        Ok(self.descriptor_detailed(&entry, &executable).await)
    }

    pub async fn update_plugin_settings(
        &self,
        plugin_id: &str,
        patch: PluginSettingsPatch,
    ) -> Result<()> {
        let _guard = if Kind::from_id(plugin_id).is_some() {
            Some(self.lock_plugin_op(plugin_id).await)
        } else {
            None
        };
        let exists = self
            .inner
            .catalog
            .manifests()
            .into_iter()
            .any(|info| info.manifest.id == plugin_id);
        if !exists {
            return Err(Error::RunNotFound(format!("plugin {plugin_id}")));
        }
        let previous = self
            .inner
            .state
            .plugin_settings(plugin_id)
            .await
            .unwrap_or_default();
        let updated = self
            .inner
            .state
            .update_plugin_settings(plugin_id, patch)
            .await?;
        if let Some(kind) = Kind::from_id(plugin_id) {
            if !updated.enabled {
                self.session(kind).stop();
            } else {
                if previous.enabled_clients != updated.enabled_clients {
                    self.session(kind).cancel_delegates();
                }
                if previous.cursor_acp && !updated.cursor_acp {
                    self.session(kind).cancel_cursor();
                }
            }
        }
        if previous.login_browser != updated.login_browser {
            self.inner.workers.stop_one(plugin_id).await;
        }
        Ok(())
    }

    pub fn detected_browsers(&self) -> Vec<DetectedBrowser> {
        browsers::detect_installed_browsers()
    }

    pub async fn open_login_url(&self, plugin_id: &str, url: &str) -> Result<()> {
        let exists = self
            .inner
            .catalog
            .manifests()
            .into_iter()
            .any(|info| info.manifest.id == plugin_id);
        if !exists {
            return Err(Error::RunNotFound(format!("plugin {plugin_id}")));
        }
        let settings = self
            .inner
            .state
            .plugin_settings(plugin_id)
            .await
            .unwrap_or_default();
        browsers::open_url_in_browser(url, settings.login_browser.as_deref())
    }

    pub(crate) fn installed_root(&self) -> &Path {
        self.inner.catalog.installed_root()
    }

    pub(crate) fn app_version(&self) -> &str {
        self.inner.catalog.app_version()
    }

    pub(crate) fn installed_manifests(&self) -> Vec<StaticPluginInfo> {
        self.inner.catalog.manifests()
    }

    pub async fn install_progress_list(&self) -> Vec<PluginInstallProgress> {
        let now = Instant::now();
        let mut tasks = self.inner.install_tasks.write().await;
        tasks.retain(|_, entry| !entry.is_expired(now));
        tasks.values().map(|entry| entry.progress.clone()).collect()
    }

    pub(crate) async fn set_install_progress(&self, progress: PluginInstallProgress) {
        let now = Instant::now();
        let mut tasks = self.inner.install_tasks.write().await;
        tasks.retain(|_, entry| !entry.is_expired(now));
        tasks.insert(
            progress.task_id.clone(),
            TrackedInstallProgress {
                progress,
                updated_at: now,
            },
        );
    }

    pub(crate) async fn acquire_install_permit(&self) -> OwnedSemaphorePermit {
        Arc::clone(&self.inner.install_semaphore)
            .acquire_owned()
            .await
            .expect("plugin install semaphore is never closed")
    }

    /// Per-plugin exclusive lock serializing install commit/reload and uninstall for the
    /// same `plugin_id` while allowing different plugins to proceed concurrently.
    pub(crate) async fn lock_plugin_op(&self, plugin_id: &str) -> OwnedMutexGuard<()> {
        self.inner.plugin_op_locks.lock(plugin_id).await
    }

    /// 停止受影响插件的 Worker 并清理目录缓存，使安装/更新/卸载立即生效。
    pub async fn reload(&self, plugin_id: Option<&str>) {
        match plugin_id {
            Some(plugin_id) => self.inner.workers.stop_one(plugin_id).await,
            None => self.inner.workers.stop_all().await,
        }
        *self.inner.entries.write().await = None;
    }

    /// 卸载非内置插件：按插件加互斥锁、停止 Worker、清除本地持久化状态、后台线程删除目录并刷新缓存。
    pub async fn uninstall_plugin(&self, plugin_id: &str) -> Result<()> {
        let _op_guard = self.lock_plugin_op(plugin_id).await;
        let target = self
            .inner
            .catalog
            .manifests()
            .into_iter()
            .find(|info| info.manifest.id == plugin_id)
            .ok_or_else(|| Error::RunNotFound(format!("plugin {plugin_id}")))?;
        if !target.can_uninstall {
            return Err(Error::Config(format!(
                "built-in plugin '{plugin_id}' cannot be uninstalled"
            )));
        }
        let installed_root = self.inner.catalog.installed_root().canonicalize()?;
        let directory = target.directory.canonicalize()?;
        if !directory.starts_with(&installed_root) || directory == installed_root {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' is not inside the managed installed directory"
            )));
        }
        self.inner.workers.stop_one(plugin_id).await;
        if let Some(kind) = Kind::from_id(plugin_id) {
            self.session(kind).stop();
        }
        self.inner.state.clear(plugin_id).await?;
        tokio::task::spawn_blocking(move || std::fs::remove_dir_all(&directory))
            .await
            .map_err(|error| Error::Store(format!("plugin uninstall task failed: {error}")))??;
        *self.inner.entries.write().await = None;
        Ok(())
    }

    /// 已满足调用条件的全部插件模型；每个模型独立进入 Cursor 目录。
    pub async fn configured_models(&self) -> Vec<PluginModelDescriptor> {
        self.models_for(false).await
    }
    pub async fn image_models(&self) -> Vec<PluginModelDescriptor> {
        self.models_for(true).await
    }
    async fn models_for(&self, images: bool) -> Vec<PluginModelDescriptor> {
        let Some(executable) = self.inner.runtime.executable() else {
            return Vec::new();
        };
        let mut models = Vec::new();
        for entry in self.entries(&executable).await {
            if Kind::from_id(&entry.manifest.id).is_some() {
                continue;
            }
            let settings = self
                .inner
                .state
                .plugin_settings(&entry.manifest.id)
                .await
                .unwrap_or_default();
            if !settings.enabled {
                continue;
            }
            let effective_name = settings.effective_name(&entry.manifest.name);
            for provider in &entry.definition.providers {
                if images
                    && (!provider.supports_image_generation
                        || !settings
                            .enabled_clients
                            .contains(&control_api::HarnessClient::Cursor))
                {
                    continue;
                }
                if !self.provider_configured(&entry, provider).await {
                    continue;
                }
                let stored = self
                    .inner
                    .state
                    .models(&entry.manifest.id, &provider.id)
                    .await
                    .unwrap_or_default();
                models.extend(
                    stored
                        .iter()
                        .filter(|model| model.enabled && model.image_generation == images)
                        .map(|model| {
                            PluginModelDescriptor::new(
                                &entry.manifest.id,
                                effective_name,
                                &entry.icon,
                                provider,
                                model,
                                settings.enabled_clients.clone(),
                            )
                        }),
                );
            }
        }
        models
    }

    pub async fn model_descriptor(&self, model_id: &str) -> Result<PluginModelDescriptor> {
        let (plugin_id, provider_id, upstream_id) = parse_model_id(model_id)
            .ok_or_else(|| Error::Provider(format!("invalid plugin model ID: {model_id}")))?;
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let provider = self.find_provider(&entry, provider_id)?;
        let stored = self
            .inner
            .state
            .models(plugin_id, provider_id)
            .await?
            .into_iter()
            .find(|model| model.id == upstream_id && !model.image_generation)
            .ok_or_else(|| Error::RunNotFound(format!("plugin model {model_id}")))?;
        let settings = self
            .inner
            .state
            .plugin_settings(plugin_id)
            .await
            .unwrap_or_default();
        Ok(PluginModelDescriptor::new(
            plugin_id,
            settings.effective_name(&entry.manifest.name),
            &entry.icon,
            provider,
            &stored,
            settings.enabled_clients.clone(),
        ))
    }

    pub async fn plan_model(&self, model_id: &str) -> Result<PluginInvocationPlan> {
        let model = self.model_descriptor(model_id).await?;
        let request_url = format!("plugin://{}/{}", model.plugin_id, model.provider_id);
        Ok(PluginInvocationPlan { model, request_url })
    }

    pub async fn check_model_ready(&self, model_id: &str) -> PluginModelReadiness {
        let Some((plugin_id, provider_id, upstream_id)) = parse_model_id(model_id) else {
            return PluginModelReadiness::ModelUnavailable;
        };
        let Ok(executable) = self.executable() else {
            return PluginModelReadiness::RuntimeUnavailable;
        };
        let Ok(entry) = self.find_entry(&executable, plugin_id).await else {
            return PluginModelReadiness::ModelUnavailable;
        };
        let settings = self
            .inner
            .state
            .plugin_settings(plugin_id)
            .await
            .unwrap_or_default();
        if !settings.enabled {
            return PluginModelReadiness::ModelUnavailable;
        }
        let Ok(provider) = self.find_provider(&entry, provider_id) else {
            return PluginModelReadiness::ModelUnavailable;
        };
        let Ok(models) = self.inner.state.models(plugin_id, provider_id).await else {
            return PluginModelReadiness::ModelUnavailable;
        };
        if !models
            .iter()
            .any(|model| model.id == upstream_id && model.enabled && !model.image_generation)
        {
            return PluginModelReadiness::ModelUnavailable;
        }
        if let Some(resource_type) = &provider.resource_type {
            if scheduler::select_resource(&self.inner.state, plugin_id, resource_type)
                .await
                .is_err()
            {
                return PluginModelReadiness::ResourceUnavailable;
            }
        }
        PluginModelReadiness::Ready
    }

    pub fn stream_model(
        &self,
        invocation: ModelInvocation,
        cancellation: CancellationToken,
        recorder: Option<CallRecorder>,
    ) -> ProviderStream {
        invoke::stream_model(self.clone(), invocation, cancellation, recorder, None)
    }

    pub async fn oauth_begin(
        &self,
        plugin_id: &str,
        resource_type: &str,
        method_id: &str,
        values: serde_json::Value,
    ) -> Result<OAuthBeginResponse> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let resource = self.find_resource(&entry, resource_type)?;
        let settings = self
            .inner
            .state
            .plugin_settings(plugin_id)
            .await
            .unwrap_or_default();
        // Only accept a local record ID from the UI. Registration and credentials
        // are owned by the host and never round-trip through the browser.
        let values = if resource.add.iter().any(|m| {
            m.id == method_id
                && m.method_type == super::descriptor::OAUTH2_AUTHORIZATION_CODE_ADD_METHOD
        }) {
            let selected = match values
                .get("resourceId")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                Some(id) => Some(
                    self.find_record(plugin_id, resource_type, id)
                        .await?
                        .snapshot(resource_type),
                ),
                None => None,
            };
            serde_json::json!({"hostId": self.inner.state.oauth_host_id(plugin_id).await?, "resource": selected})
        } else {
            values
        };
        let plugin_name = settings.effective_name(&entry.manifest.name).to_owned();
        let worker = self.worker(&entry, &executable).await;
        self.inner
            .oauth
            .begin(&entry, plugin_name, resource, method_id, values, worker)
            .await
    }

    pub async fn oauth_poll(
        &self,
        session_id: &str,
        code: Option<String>,
    ) -> Result<OAuthPollResponse> {
        let has_code = code
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty());
        let work = match self.inner.oauth.take_poll_work(session_id, has_code).await {
            Ok(work) => work,
            Err(response) => return Ok(response),
        };
        match work {
            OAuthPollWork::DeviceCode {
                plugin_id,
                resource_type,
                method_id,
                session,
                poll_interval_ms,
                is_code_mode,
            } => {
                self.poll_device_code(
                    session_id,
                    plugin_id,
                    resource_type,
                    method_id,
                    session,
                    poll_interval_ms,
                    code,
                    is_code_mode,
                )
                .await
            }
            OAuthPollWork::AuthorizationCode {
                plugin_id,
                resource_type,
                method_id,
                session,
                redirect_uri,
                code_verifier,
                callback_request,
            } => {
                self.complete_authorization_code(
                    session_id,
                    plugin_id,
                    resource_type,
                    method_id,
                    session,
                    redirect_uri,
                    code_verifier,
                    callback_request,
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn poll_device_code(
        &self,
        session_id: &str,
        plugin_id: String,
        resource_type: String,
        method_id: String,
        session: serde_json::Value,
        poll_interval_ms: i64,
        code: Option<String>,
        is_code_mode: bool,
    ) -> Result<OAuthPollResponse> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, &plugin_id).await?;
        let value = self
            .worker(&entry, &executable)
            .await
            .invoke(
                "oauth.poll",
                serde_json::json!({
                    "resourceType": resource_type,
                    "methodId": method_id,
                    "session": session,
                    "code": code,
                }),
                CancellationToken::new(),
            )
            .await?;
        let poll: OAuth2Poll = serde_json::from_value(value)?;
        match poll {
            OAuth2Poll::Pending { session } => {
                self.inner.oauth.update(session_id, session, None).await;
                Ok(OAuthPollResponse::Pending { poll_interval_ms })
            }
            OAuth2Poll::SlowDown { session } => {
                let interval = oauth_session::slow_down_interval(poll_interval_ms);
                self.inner
                    .oauth
                    .update(session_id, session, Some(interval))
                    .await;
                Ok(OAuthPollResponse::Pending {
                    poll_interval_ms: interval,
                })
            }
            OAuth2Poll::Completed { resources } => {
                let response = self
                    .persist_oauth_resources(
                        &entry,
                        &executable,
                        &plugin_id,
                        &resource_type,
                        resources,
                    )
                    .await?;
                self.inner.oauth.remove(session_id).await;
                Ok(response)
            }
            OAuth2Poll::Denied { message } => {
                self.inner.oauth.remove(session_id).await;
                Ok(OAuthPollResponse::Denied { message })
            }
            OAuth2Poll::Failed { message } => {
                if !is_code_mode {
                    self.inner.oauth.remove(session_id).await;
                }
                Ok(OAuthPollResponse::Failed { message })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn complete_authorization_code(
        &self,
        session_id: &str,
        plugin_id: String,
        resource_type: String,
        method_id: String,
        session: serde_json::Value,
        redirect_uri: String,
        code_verifier: String,
        callback_request: CallbackRequest,
    ) -> Result<OAuthPollResponse> {
        let CallbackRequest {
            result,
            client_id,
            response,
        } = callback_request;
        let code = match result {
            Ok(code) => code,
            Err(message) => {
                self.inner.oauth.remove(session_id).await;
                oauth_session::send_callback_outcome(response, false, Some(message.clone()));
                return Ok(OAuthPollResponse::Denied {
                    message: Some(message),
                });
            }
        };

        let result = async {
            let executable = self.executable()?;
            let entry = self.find_entry(&executable, &plugin_id).await?;
            let value = self
                .worker(&entry, &executable)
                .await
                .invoke(
                    "oauth.complete",
                    serde_json::json!({
                        "resourceType": resource_type,
                        "methodId": method_id,
                        "session": session,
                        "authorization": {
                            "code": code,
                            "redirectUri": redirect_uri,
                            "codeVerifier": code_verifier,
                            "clientId": client_id,
                        },
                    }),
                    CancellationToken::new(),
                )
                .await?;
            let resources: Vec<ResourceDraft> = serde_json::from_value(value)?;
            self.persist_oauth_resources(&entry, &executable, &plugin_id, &resource_type, resources)
                .await
        }
        .await;

        self.inner.oauth.remove(session_id).await;
        match result {
            Ok(completed) => {
                oauth_session::send_callback_outcome(response, true, None);
                Ok(completed)
            }
            Err(error) => {
                let message = error.to_string();
                oauth_session::send_callback_outcome(response, false, Some(message.clone()));
                Ok(OAuthPollResponse::Failed { message })
            }
        }
    }

    async fn persist_oauth_resources(
        &self,
        entry: &PluginEntry,
        executable: &Path,
        plugin_id: &str,
        resource_type: &str,
        resources: Vec<ResourceDraft>,
    ) -> Result<OAuthPollResponse> {
        let definition = self.find_resource(entry, resource_type)?;
        let guard = self.lock_rotating_credentials(plugin_id, definition).await;
        let replacing_active = plugin_id == Kind::Codex.id()
            && self
                .active_codex_account()
                .await
                .is_some_and(|account| resources.iter().any(|draft| draft.key == account.key));
        let permission_error = resources.iter().find_map(|draft| match &draft.state {
            Some(super::state::ResourceStateInput::Invalid { message }) => message.clone(),
            _ => None,
        });
        let outcome = self
            .inner
            .state
            .upsert_resources(plugin_id, resource_type, resources)
            .await?;
        if replacing_active {
            self.inner.codex.stop();
        }
        drop(guard);
        let model_sync_error = if plugin_id == super::builtin::CODEX_PLAN_ID {
            permission_error
        } else {
            self.sync_provider_models_for_resource(entry, executable, resource_type)
                .await
        };
        Ok(OAuthPollResponse::Completed {
            added: outcome.added,
            updated: outcome.updated,
            model_sync_error,
        })
    }

    pub async fn submit_form(
        &self,
        plugin_id: &str,
        resource_type: &str,
        method_id: &str,
        values: serde_json::Value,
    ) -> Result<ImportResponse> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let resource = self.find_resource(&entry, resource_type)?;
        let method = resource
            .add
            .iter()
            .find(|method| method.id == method_id)
            .ok_or_else(|| {
                Error::Config(format!(
                    "plugin '{plugin_id}' does not define add method '{method_id}'"
                ))
            })?;
        if method.method_type != FORM_ADD_METHOD {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' add method '{method_id}' is not a form method"
            )));
        }
        let value = self
            .worker(&entry, &executable)
            .await
            .invoke(
                "form.submit",
                serde_json::json!({
                    "resourceType": resource_type,
                    "methodId": method_id,
                    "values": values,
                }),
                CancellationToken::new(),
            )
            .await?;
        let resources: Vec<ResourceDraft> = serde_json::from_value(value)?;
        if resources.is_empty() {
            return Err(Error::Config(
                "form submission produced no resources".into(),
            ));
        }
        let outcome = self
            .inner
            .state
            .upsert_resources(plugin_id, resource_type, resources)
            .await?;
        let model_sync_error = self
            .sync_provider_models_for_resource(&entry, &executable, resource_type)
            .await;
        Ok(ImportResponse {
            added: outcome.added,
            updated: outcome.updated,
            warnings: Vec::new(),
            model_sync_error,
        })
    }

    pub async fn import_resources(
        &self,
        plugin_id: &str,
        resource_type: &str,
        files: serde_json::Value,
    ) -> Result<ImportResponse> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let resource = self.find_resource(&entry, resource_type)?;
        if resource.import.is_none() {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' resource '{resource_type}' does not support import"
            )));
        }
        let value = self
            .worker(&entry, &executable)
            .await
            .invoke(
                "import.parse",
                serde_json::json!({ "resourceType": resource_type, "files": files }),
                CancellationToken::new(),
            )
            .await?;
        let parsed: ImportParseResult = serde_json::from_value(value)?;
        if parsed.resources.is_empty() {
            return Err(Error::Config(
                parsed
                    .warnings
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "import produced no resources".into()),
            ));
        }
        if parsed.resources.len() > MAX_IMPORT_DRAFTS {
            return Err(Error::Config(format!(
                "import produced more than {MAX_IMPORT_DRAFTS} resources"
            )));
        }
        let outcome = self
            .inner
            .state
            .upsert_resources(plugin_id, resource_type, parsed.resources)
            .await?;
        let model_sync_error = self
            .sync_provider_models_for_resource(&entry, &executable, resource_type)
            .await;
        Ok(ImportResponse {
            added: outcome.added,
            updated: outcome.updated,
            warnings: parsed.warnings,
            model_sync_error,
        })
    }

    /// 导出某资源类型的全部私有数据，供备份或迁移；格式与批量导入兼容。
    pub async fn export_resources(
        &self,
        plugin_id: &str,
        resource_type: &str,
    ) -> Result<serde_json::Value> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        self.find_resource(&entry, resource_type)?;
        if plugin_id == super::builtin::CODEX_PLAN_ID {
            return Err(Error::Config(
                "ChatGPT app authorizations cannot be exported".into(),
            ));
        }
        let records = self.inner.state.resources(plugin_id, resource_type).await?;
        Ok(serde_json::json!({
            "accounts": records
                .iter()
                .map(|record| record.private_data.clone())
                .collect::<Vec<_>>(),
        }))
    }

    async fn lock_rotating_credentials(
        &self,
        plugin_id: &str,
        resource: &ResourceDefinition,
    ) -> Option<OwnedMutexGuard<()>> {
        if resource.refresh_before_use {
            Some(self.lock_plugin_op(plugin_id).await)
        } else {
            None
        }
    }

    /// Keep token rotation out of model call recordings. Persist it before
    /// streaming, even if the user cancels the turn while refresh is in flight.
    pub(super) async fn prepare_resource(
        &self,
        entry: &PluginEntry,
        resource_type: &str,
        record: ResourceRecord,
    ) -> Result<ResourceRecord> {
        if !self.find_resource(entry, resource_type)?.refresh_before_use {
            return Ok(record);
        }
        let registry = self.clone();
        let plugin_id = entry.manifest.id.clone();
        let resource_type = resource_type.to_owned();
        tokio::spawn(async move {
            registry
                .refresh_record(&plugin_id, &resource_type, &record.id, true)
                .await
        })
        .await
        .map_err(|e| Error::Provider(format!("plugin refresh failed: {e}")))?
    }

    pub async fn refresh_resource(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<()> {
        self.refresh_record(plugin_id, resource_type, resource_id, false)
            .await
            .map(|_| ())
    }

    async fn refresh_record(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
        before_use: bool,
    ) -> Result<ResourceRecord> {
        // Load after locking so queued requests see the newest refresh token.
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let resource = self.find_resource(&entry, resource_type)?;
        let _guard = self.lock_rotating_credentials(plugin_id, resource).await;
        if !resource.can_refresh {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' resource '{resource_type}' does not support refresh"
            )));
        }
        let record = self
            .find_record(plugin_id, resource_type, resource_id)
            .await?;
        if before_use && !record.state.is_ready(super::state::now_ms()) {
            return Err(Error::PluginResource);
        }
        let value = self
            .worker(&entry, &executable)
            .await
            .invoke(
                "resource.refresh",
                serde_json::json!({
                    "resourceType": resource_type,
                    "resource": record.snapshot(resource_type),
                }),
                CancellationToken::new(),
            )
            .await?;
        let patch: ResourcePatch = serde_json::from_value(value)?;
        if patch.private_data.is_none() && patch.state.is_none() {
            return Ok(record);
        }
        self.inner
            .state
            .apply_patch(plugin_id, resource_type, resource_id, patch)
            .await?;
        let updated = self
            .find_record(plugin_id, resource_type, resource_id)
            .await?;
        if plugin_id == Kind::Codex.id()
            && updated.preferred
            && !updated.state.is_ready(super::state::now_ms())
        {
            self.inner.codex.stop();
        }
        if before_use && !updated.state.is_ready(super::state::now_ms()) {
            return Err(Error::PluginResource);
        }
        Ok(updated)
    }

    pub async fn resource_action(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
        action_id: &str,
        input: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let resource = self.find_resource(&entry, resource_type)?;
        let action = resource
            .actions
            .iter()
            .find(|action| action.id == action_id)
            .ok_or_else(|| {
                Error::Config(format!(
                    "plugin '{plugin_id}' resource '{resource_type}' does not define action '{action_id}'"
                ))
            })?;
        if !matches!(action.target.as_str(), "resource" | "card") {
            return Err(Error::Config(format!(
                "plugin '{plugin_id}' resource action '{action_id}' has an invalid target"
            )));
        }
        let record = self
            .find_record(plugin_id, resource_type, resource_id)
            .await?;
        let value = self
            .worker(&entry, &executable)
            .await
            .invoke(
                "resource.action",
                serde_json::json!({
                    "resourceType": resource_type,
                    "actionId": action_id,
                    "resource": record.snapshot(resource_type),
                    "input": input,
                }),
                CancellationToken::new(),
            )
            .await?;
        let result: ResourceActionResult = serde_json::from_value(value)?;
        if let Some(patch) = result.patch.clone() {
            self.inner
                .state
                .apply_patch(plugin_id, resource_type, resource_id, patch)
                .await?;
        }
        Ok(serde_json::to_value(ResourceActionResponse::from(result))?)
    }

    pub async fn delete_resource(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<()> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let resource = self.find_resource(&entry, resource_type)?;
        let _guard = self.lock_rotating_credentials(plugin_id, resource).await;
        let record = self
            .find_record(plugin_id, resource_type, resource_id)
            .await?;
        if plugin_id == Kind::Codex.id() && record.preferred {
            self.inner.codex.stop();
        }
        if resource.can_remove {
            if let Err(error) = self
                .worker(&entry, &executable)
                .await
                .invoke(
                    "resource.remove",
                    serde_json::json!({
                        "resourceType": resource_type,
                        "resource": record.snapshot(resource_type),
                    }),
                    CancellationToken::new(),
                )
                .await
            {
                if plugin_id == super::builtin::CODEX_PLAN_ID {
                    return Err(Error::Provider("无法确认 ChatGPT 授权已撤销。请在 ChatGPT 设置中断开连接后重试。 / Unable to confirm revocation. Disconnect the app in ChatGPT settings and retry.".into()));
                }
                tracing::warn!(plugin = %plugin_id, %error, "plugin resource remove hook failed");
            }
        }
        self.inner
            .state
            .remove_resource(plugin_id, resource_type, resource_id)
            .await?;
        Ok(())
    }

    pub async fn update_resource_settings(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
        preferred: Option<bool>,
        concurrency: Option<ResourceConcurrencySetting>,
    ) -> Result<()> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        self.find_resource(&entry, resource_type)?;
        let _guard = if plugin_id == Kind::Codex.id() {
            if concurrency.is_some() {
                return Err(Error::Config(
                    "Codex does not use account scheduling".into(),
                ));
            }
            let guard = self.lock_plugin_op(plugin_id).await;
            let account = self
                .find_record(plugin_id, resource_type, resource_id)
                .await?;
            if preferred != Some(true) || !account.state.is_ready(super::state::now_ms()) {
                return Err(Error::Config("Choose a signed-in ChatGPT account".into()));
            }
            if account.preferred {
                return Ok(());
            }
            Some(guard)
        } else {
            None
        };
        self.inner
            .state
            .update_resource_settings(
                plugin_id,
                resource_type,
                resource_id,
                preferred,
                concurrency,
            )
            .await?;
        if plugin_id == Kind::Codex.id() {
            self.inner.codex.stop();
        }
        Ok(())
    }

    pub async fn sync_models(&self, plugin_id: &str, provider_id: &str) -> Result<usize> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let provider = self.find_provider(&entry, provider_id)?.clone();
        self.sync_provider_models(&entry, &executable, &provider)
            .await
    }

    pub async fn set_model_enabled(
        &self,
        plugin_id: &str,
        provider_id: &str,
        input: &control_api::PluginModelEnabledRequest,
    ) -> Result<()> {
        let executable = self.executable()?;
        let entry = self.find_entry(&executable, plugin_id).await?;
        let provider = self.find_provider(&entry, provider_id)?;
        if !provider.has_models {
            return Err(Error::Config(format!(
                "plugin provider '{provider_id}' does not enumerate models"
            )));
        }
        if input.image_generation == Some(true) && !provider.supports_image_generation {
            return Err(Error::Config(
                "Plugin does not implement image generation".into(),
            ));
        }
        self.inner
            .state
            .set_model_enabled(plugin_id, provider_id, input)
            .await
    }

    pub async fn remove(&self, plugin_id: &str) -> Result<()> {
        let _guard = if let Some(kind) = Kind::from_id(plugin_id) {
            let guard = self.lock_plugin_op(plugin_id).await;
            self.session(kind).stop();
            Some(guard)
        } else {
            None
        };
        self.inner.workers.stop_one(plugin_id).await;
        self.inner.state.clear(plugin_id).await
    }

    pub(crate) fn store(&self) -> &Store {
        &self.inner.store
    }

    pub(crate) fn state(&self) -> &PluginStateStore {
        &self.inner.state
    }

    pub(crate) fn slots(&self) -> &Arc<ResourceSlotTracker> {
        &self.inner.slots
    }

    pub(crate) fn executable(&self) -> Result<std::path::PathBuf> {
        self.inner
            .runtime
            .executable()
            .ok_or_else(|| Error::Config("plugin runtime is not ready".into()))
    }

    pub(crate) async fn find_entry(
        &self,
        executable: &Path,
        plugin_id: &str,
    ) -> Result<PluginEntry> {
        self.entries(executable)
            .await
            .into_iter()
            .find(|entry| entry.manifest.id == plugin_id)
            .ok_or_else(|| Error::RunNotFound(format!("plugin {plugin_id}")))
    }

    pub(crate) fn find_provider<'a>(
        &self,
        entry: &'a PluginEntry,
        provider_id: &str,
    ) -> Result<&'a ProviderDefinition> {
        if Kind::from_id(&entry.manifest.id).is_some() {
            return Err(Error::Config("An agent is not a model provider".into()));
        }
        entry
            .definition
            .providers
            .iter()
            .find(|provider| provider.id == provider_id)
            .ok_or_else(|| {
                Error::RunNotFound(format!(
                    "plugin '{}' provider {provider_id}",
                    entry.manifest.id
                ))
            })
    }

    pub(crate) fn find_resource<'a>(
        &self,
        entry: &'a PluginEntry,
        resource_type: &str,
    ) -> Result<&'a ResourceDefinition> {
        entry
            .definition
            .resources
            .iter()
            .find(|resource| resource.resource_type == resource_type)
            .ok_or_else(|| {
                Error::RunNotFound(format!(
                    "plugin '{}' resource type {resource_type}",
                    entry.manifest.id
                ))
            })
    }

    pub(crate) async fn worker(&self, entry: &PluginEntry, executable: &Path) -> Arc<PluginWorker> {
        let settings = self
            .inner
            .state
            .plugin_settings(&entry.manifest.id)
            .await
            .unwrap_or_default();
        let extra_env = browsers::worker_browser_env(settings.login_browser.as_deref());
        self.inner
            .workers
            .get_or_spawn(
                entry,
                executable,
                self.inner.catalog.loader(),
                &self.inner.store,
                extra_env,
            )
            .await
    }

    async fn descriptor_summary(&self, entry: &PluginEntry) -> PluginDescriptor {
        let plugin_id = &entry.manifest.id;
        let settings = self
            .inner
            .state
            .plugin_settings(plugin_id)
            .await
            .unwrap_or_default();
        let effective_name = settings.effective_name(&entry.manifest.name);
        let providers = self
            .provider_descriptors(entry, effective_name, &settings.enabled_clients)
            .await;
        let mut resources = Vec::with_capacity(entry.definition.resources.len());
        for definition in &entry.definition.resources {
            let records = self
                .inner
                .state
                .resources(plugin_id, &definition.resource_type)
                .await
                .unwrap_or_default();
            let views = records
                .iter()
                .map(|record| {
                    PluginResourceView::summary_from_record(
                        record,
                        self.inner.slots.count(&record.id),
                    )
                })
                .collect();
            resources.push(resource_descriptor(definition, views));
        }
        build_plugin_descriptor(entry, settings, providers, resources)
    }

    async fn descriptor_detailed(
        &self,
        entry: &PluginEntry,
        executable: &Path,
    ) -> PluginDescriptor {
        let plugin_id = &entry.manifest.id;
        let settings = self
            .inner
            .state
            .plugin_settings(plugin_id)
            .await
            .unwrap_or_default();
        let effective_name = settings.effective_name(&entry.manifest.name);
        let providers = self
            .provider_descriptors(entry, effective_name, &settings.enabled_clients)
            .await;
        let mut resources = Vec::with_capacity(entry.definition.resources.len());
        for definition in &entry.definition.resources {
            let records = self
                .inner
                .state
                .resources(plugin_id, &definition.resource_type)
                .await
                .unwrap_or_default();
            let views = self
                .present_resources(entry, executable, definition, &records)
                .await;
            resources.push(resource_descriptor(definition, views));
        }
        build_plugin_descriptor(entry, settings, providers, resources)
    }

    async fn provider_descriptors(
        &self,
        entry: &PluginEntry,
        effective_name: &str,
        enabled_clients: &[control_api::HarnessClient],
    ) -> Vec<PluginProviderDescriptor> {
        let plugin_id = &entry.manifest.id;
        let mut providers = Vec::with_capacity(entry.definition.providers.len());
        for provider in &entry.definition.providers {
            let stored = self
                .inner
                .state
                .models(plugin_id, &provider.id)
                .await
                .unwrap_or_default();
            let configured = self.provider_configured(entry, provider).await;
            providers.push(PluginProviderDescriptor {
                id: provider.id.clone(),
                plugin_id: plugin_id.clone(),
                display_name: provider.display_name.clone(),
                description: provider.description.clone(),
                provider_type: provider.provider_type.clone(),
                resource_type: provider.resource_type.clone(),
                has_models: provider.has_models,
                configured,
                models: stored
                    .iter()
                    .map(|model| {
                        PluginModelDescriptor::new(
                            plugin_id,
                            effective_name,
                            &entry.icon,
                            provider,
                            model,
                            enabled_clients.to_vec(),
                        )
                    })
                    .collect(),
            });
        }
        providers
    }

    async fn present_resources(
        &self,
        entry: &PluginEntry,
        executable: &Path,
        definition: &ResourceDefinition,
        records: &[ResourceRecord],
    ) -> Vec<PluginResourceView> {
        if records.is_empty() {
            return Vec::new();
        }
        let snapshots = records
            .iter()
            .map(|record| record.snapshot(&definition.resource_type))
            .collect::<Vec<_>>();
        let presented = self
            .worker(entry, executable)
            .await
            .invoke(
                "resource.present",
                serde_json::json!({
                    "resourceType": definition.resource_type,
                    "resources": snapshots,
                }),
                CancellationToken::new(),
            )
            .await
            .and_then(|value| {
                serde_json::from_value::<Vec<ResourcePresentation>>(value).map_err(Error::from)
            });
        match presented {
            Ok(views) if views.len() == records.len() => records
                .iter()
                .zip(views)
                .map(|(record, view)| {
                    PluginResourceView::from_record(
                        record,
                        view,
                        self.inner.slots.count(&record.id),
                    )
                })
                .collect(),
            Ok(_) | Err(_) => records
                .iter()
                .map(|record| {
                    PluginResourceView::summary_from_record(
                        record,
                        self.inner.slots.count(&record.id),
                    )
                })
                .collect(),
        }
    }

    async fn provider_configured(
        &self,
        entry: &PluginEntry,
        provider: &ProviderDefinition,
    ) -> bool {
        let plugin_id = &entry.manifest.id;
        if provider.has_models {
            let models = self
                .inner
                .state
                .models(plugin_id, &provider.id)
                .await
                .unwrap_or_default();
            if models.is_empty() {
                return false;
            }
        }
        match &provider.resource_type {
            Some(resource_type) => !self
                .inner
                .state
                .resources(plugin_id, resource_type)
                .await
                .unwrap_or_default()
                .is_empty(),
            None => true,
        }
    }

    async fn sync_provider_models_for_resource(
        &self,
        entry: &PluginEntry,
        executable: &Path,
        resource_type: &str,
    ) -> Option<String> {
        let mut errors = Vec::new();
        for provider in entry.definition.providers.clone() {
            if provider.resource_type.as_deref() != Some(resource_type) || !provider.has_models {
                continue;
            }
            if let Err(error) = self
                .sync_provider_models(entry, executable, &provider)
                .await
            {
                errors.push(format!("{}: {error}", provider.id));
            }
        }
        (!errors.is_empty()).then(|| errors.join("; "))
    }

    async fn sync_provider_models(
        &self,
        entry: &PluginEntry,
        executable: &Path,
        provider: &ProviderDefinition,
    ) -> Result<usize> {
        if !provider.has_models {
            return Err(Error::Config(format!(
                "plugin provider '{}' does not enumerate models",
                provider.id
            )));
        }
        let plugin_id = &entry.manifest.id;
        let resource = match &provider.resource_type {
            Some(resource_type) => {
                let record =
                    scheduler::select_resource(&self.inner.state, plugin_id, resource_type).await?;
                let record = self.prepare_resource(entry, resource_type, record).await?;
                Some(record.snapshot(resource_type))
            }
            None => None,
        };
        let value = self
            .worker(entry, executable)
            .await
            .invoke(
                "models.list",
                serde_json::json!({ "providerId": provider.id, "resource": resource }),
                CancellationToken::new(),
            )
            .await?;
        let definitions = value
            .as_array()
            .ok_or_else(|| Error::Protocol("plugin models.list must return an array".into()))?;
        let mut models = Vec::with_capacity(definitions.len());
        let mut seen = std::collections::HashSet::new();
        for definition in definitions {
            let model = StoredModel::from_definition(definition)?;
            if seen.insert(model.id.clone()) {
                models.push(model);
            }
        }
        if models.is_empty() {
            return Err(Error::Provider(format!(
                "plugin provider '{}' returned no models",
                provider.id
            )));
        }
        self.inner
            .state
            .replace_models(plugin_id, &provider.id, &models)
            .await?;
        Ok(models.len())
    }

    async fn find_record(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<ResourceRecord> {
        self.inner
            .state
            .resources(plugin_id, resource_type)
            .await?
            .into_iter()
            .find(|record| record.id == resource_id)
            .ok_or_else(|| Error::RunNotFound(format!("plugin resource {resource_id}")))
    }

    pub(crate) async fn entries(&self, executable: &Path) -> Vec<PluginEntry> {
        if let Some(entries) = self.inner.entries.read().await.as_ref() {
            return entries.clone();
        }
        let loaded = self.inner.catalog.entries(executable).await;
        *self.inner.entries.write().await = Some(loaded.clone());
        loaded
    }
}

fn static_descriptor(info: StaticPluginInfo, settings: PluginSettings) -> PluginDescriptor {
    let name = settings.effective_name(&info.manifest.name).to_owned();
    PluginDescriptor {
        cursor_acp: Kind::from_id(&info.manifest.id)
            .is_some()
            .then_some(settings.cursor_acp),
        hidden_cursor_models: settings.hidden_cursor_models,
        id: info.manifest.id,
        name,
        default_name: info.manifest.name,
        custom_name: settings.custom_name,
        enabled: settings.enabled,
        enabled_clients: settings.enabled_clients,
        login_browser: settings.login_browser,
        version: info.manifest.version,
        author: info.manifest.author,
        icon: info.icon,
        kind: info.kind,
        source: info.source,
        can_uninstall: info.can_uninstall,
        load_error: None,
        providers: Vec::new(),
        resources: Vec::new(),
    }
}

fn resource_descriptor(
    definition: &ResourceDefinition,
    resources: Vec<PluginResourceView>,
) -> PluginResourceDescriptor {
    PluginResourceDescriptor {
        resource_type: definition.resource_type.clone(),
        display_name: definition.display_name.clone(),
        add: definition.add.clone(),
        import: definition.import.clone(),
        actions: definition.actions.clone(),
        can_refresh: definition.can_refresh,
        can_remove: definition.can_remove,
        default_max_concurrency: definition.default_max_concurrency,
        resources,
    }
}

fn build_plugin_descriptor(
    entry: &PluginEntry,
    settings: PluginSettings,
    providers: Vec<PluginProviderDescriptor>,
    resources: Vec<PluginResourceDescriptor>,
) -> PluginDescriptor {
    let name = settings.effective_name(&entry.manifest.name).to_owned();
    PluginDescriptor {
        cursor_acp: Kind::from_id(&entry.manifest.id)
            .is_some()
            .then_some(settings.cursor_acp),
        hidden_cursor_models: settings.hidden_cursor_models,
        id: entry.manifest.id.clone(),
        name,
        default_name: entry.manifest.name.clone(),
        custom_name: settings.custom_name,
        enabled: settings.enabled,
        enabled_clients: settings.enabled_clients,
        login_browser: settings.login_browser,
        version: entry.manifest.version.clone(),
        author: entry.manifest.author.clone(),
        icon: entry.icon.clone(),
        kind: entry.kind,
        source: entry.source,
        can_uninstall: entry.can_uninstall,
        load_error: entry.load_error.clone(),
        providers,
        resources,
    }
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImportParseResult {
    resources: Vec<ResourceDraft>,
    #[serde(default)]
    warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn per_plugin_lock_allows_parallel_distinct_ids_and_serializes_same_id() {
        let locks = Arc::new(PluginOpLocks::default());

        let guard_a = locks.lock("plugin.a").await;
        // Distinct plugin ID acquires immediately without blocking.
        let guard_b = tokio::time::timeout(Duration::from_millis(200), locks.lock("plugin.b"))
            .await
            .expect("distinct plugin lock must not block");

        // Same plugin ID waits until guard_a is released.
        let locks_for_waiter = Arc::clone(&locks);
        let waiter = tokio::spawn(async move {
            let _guard = locks_for_waiter.lock("plugin.a").await;
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiter.is_finished(), "same-id lock must wait");

        drop(guard_a);
        tokio::time::timeout(Duration::from_millis(200), waiter)
            .await
            .expect("waiter acquires lock once released")
            .unwrap();
        drop(guard_b);

        // Weak entries are pruned on next acquisition once all guards drop.
        let _guard_c = locks.lock("plugin.c").await;
        assert_eq!(locks.locks.lock().unwrap().len(), 1);
    }
}
