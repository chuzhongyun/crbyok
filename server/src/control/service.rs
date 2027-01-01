//! Implements control API routing and shared state.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Instant,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use url::Url;

use super::ads::{
    announcement_cache_path, announcement_endpoint, write_announcement_cache, AdDismissalInput,
    AdRuntime, AdSlot, AnnouncementSlot, AnnouncementsPayload, PromotionsPayload, ADS_ENDPOINTS,
    APP_VERSION_HEADER, DEVICE_ID_HEADER, DISABLED_AD_IDS_HEADER, LANGUAGE_HEADER, OS_HEADER,
};

use crate::{
    harness::ClientHarnessManager,
    local_app::CursorHarness,
    model::{
        ContentPart, CursorRunTraceArtifact, CursorRunTraceSummary, LlmCallRequest,
        LlmCallResponseChunk, LlmCallSummary, ModelConfig, ModelConfigInput, ModelInvocation,
        ModelRequest, ModelSpec, ModelType, Overview, ProjectedContent, ProjectedMessage,
        PromptSpec, ProviderConfig, ProviderConfigInput, ProviderModelConfig, ProviderModelInput,
        ProviderModelUpdateInput, ProviderType, Role,
    },
    plugin::{PluginDescriptor, PluginRegistry, PluginRuntime, PluginRuntimeStatus},
    provider::{is_valid_response_event, ModelEvent, Provider},
    storage::{
        ClearLogsReport, CommitSettings, ConversationSize, ConversationUsageList, DesktopSettings,
        ExternalApiSettingsInput, ExternalApiStatus, MaintenanceStatus, PortSettings,
        ProxySettings, ProxySettingsInput, PruneMode, PruneOutcome, QuotaStatus, StatisticsStorage,
        StorageQuota, StorageReport, StorageRetention, Store, TabSettings, TableUsageReport,
    },
    Error, Result,
};

#[derive(Clone)]
pub struct ControlService {
    pub(crate) startup: Option<super::Startup>,
    pub(crate) capture: crate::cursor::diagnostics::Recorder,
    pub(super) diagnostics: super::diagnostics::Snapshots,
    store: Store,
    cursor_harness: CursorHarness,
    client_harnesses: ClientHarnessManager,
    remote: crate::remote::RemoteService,
    pub(super) provider: Arc<dyn Provider>,
    plugin_runtime: PluginRuntime,
    plugins: PluginRegistry,
    pub(super) clients: crate::network::NetworkClients,
    redaction: crate::redaction::RedactionEngine,
    app_version: String,
    /// Recreated on every process start so clients can tell two backends
    /// apart even when they share a data root.
    backend_instance_id: String,
    model_tests: Arc<Mutex<BTreeMap<String, CancellationToken>>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiscoveredModels {
    pub models: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ModelDiscoveryInput {
    #[serde(rename = "type")]
    pub model_type: ModelType,
    pub base_url: String,
    pub api_key: String,
    #[serde(default)]
    pub custom_headers_enabled: bool,
    #[serde(default = "empty_json_object")]
    pub custom_headers: serde_json::Value,
}

fn empty_json_object() -> serde_json::Value {
    serde_json::json!({})
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelConnectivityResult {
    pub duration_ms: u64,
    pub first_valid_response_ms: Option<u64>,
    pub output_tokens: u64,
    pub tokens_per_second: f64,
    pub tokens_estimated: bool,
    pub output: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CallDetail {
    pub call: CallSummary,
    pub request: Option<LlmCallRequest>,
    pub response_chunks: Vec<LlmCallResponseChunk>,
    pub cursor_trace: Option<CursorTraceDetail>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CallSummary {
    #[serde(flatten)]
    pub call: LlmCallSummary,
    pub call_kind: &'static str,
    pub route: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct CursorTraceDetail {
    pub trace: CursorRunTraceSummary,
    pub artifacts: Vec<CursorTraceArtifactDetail>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CursorTraceArtifactDetail {
    pub seq: i64,
    pub artifact_type: String,
    pub source: String,
    pub metadata: serde_json::Value,
    pub created_at_ms: i64,
    pub byte_count: usize,
    pub encoding: &'static str,
    pub data: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct ObservabilitySettings {
    pub detailed: bool,
}

impl ControlService {
    pub fn new(
        store: Store,
        provider: Arc<dyn Provider>,
        plugin_runtime: PluginRuntime,
        plugins: PluginRegistry,
        clients: crate::network::NetworkClients,
        app_version: String,
    ) -> Result<Self> {
        let cursor_harness =
            CursorHarness::new(store.clone(), Some(plugins.clone()), clients.clone())?;
        let remote = crate::remote::RemoteService::new(
            store.clone(),
            plugins.clone(),
            clients.clone(),
            cursor_harness.clone(),
            crate::cursor::remote_host::RemoteHostRpc::default(),
        );
        Ok(Self {
            startup: None,
            capture: Default::default(),
            diagnostics: Default::default(),
            cursor_harness,
            client_harnesses: ClientHarnessManager::new(
                store.clone(),
                plugins.clone(),
                clients.clone(),
            ),
            remote,
            store,
            provider,
            plugin_runtime,
            plugins,
            clients,
            redaction: crate::redaction::RedactionEngine::new(),
            app_version,
            backend_instance_id: uuid::Uuid::new_v4().to_string(),
            model_tests: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }

    pub fn with_redaction(mut self, redaction: crate::redaction::RedactionEngine) -> Self {
        self.redaction = redaction;
        self
    }

    pub fn with_remote_host_rpc(
        mut self,
        remote_host_rpc: crate::cursor::remote_host::RemoteHostRpc,
    ) -> Self {
        self.remote = crate::remote::RemoteService::new(
            self.store.clone(),
            self.plugins.clone(),
            self.clients.clone(),
            self.cursor_harness.clone(),
            remote_host_rpc,
        );
        self
    }

    pub fn remote(&self) -> &crate::remote::RemoteService {
        &self.remote
    }

    pub fn cursor_harness(&self) -> &CursorHarness {
        &self.cursor_harness
    }

    pub fn client_harnesses(&self) -> &ClientHarnessManager {
        &self.client_harnesses
    }

    pub fn public_tab_outage_count(&self) -> u64 {
        self.clients.public_tab_outage_count()
    }

    pub fn backend_instance_id(&self) -> &str {
        &self.backend_instance_id
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn app_version(&self) -> &str {
        &self.app_version
    }

    pub fn plugin_registry(&self) -> &PluginRegistry {
        &self.plugins
    }

    pub async fn plugins(&self) -> Vec<PluginDescriptor> {
        self.plugins.plugins().await
    }

    pub async fn plugin(&self, plugin_id: &str) -> Result<PluginDescriptor> {
        self.plugins.plugin(plugin_id).await
    }

    pub async fn plugin_oauth_begin(
        &self,
        plugin_id: &str,
        resource_type: &str,
        method_id: &str,
        values: BTreeMap<String, String>,
    ) -> Result<crate::plugin::OAuthBeginResponse> {
        let payload = serde_json::to_value(values)?;
        self.plugins
            .oauth_begin(plugin_id, resource_type, method_id, payload)
            .await
    }

    pub async fn plugin_oauth_poll(
        &self,
        session_id: &str,
        code: Option<String>,
    ) -> Result<crate::plugin::OAuthPollResponse> {
        self.plugins.oauth_poll(session_id, code).await
    }

    pub async fn plugin_form_submit(
        &self,
        plugin_id: &str,
        resource_type: &str,
        method_id: &str,
        values: BTreeMap<String, String>,
    ) -> Result<crate::plugin::ImportResponse> {
        let payload = serde_json::to_value(values)?;
        self.plugins
            .submit_form(plugin_id, resource_type, method_id, payload)
            .await
    }

    pub async fn plugin_import(
        &self,
        plugin_id: &str,
        resource_type: &str,
        files: serde_json::Value,
    ) -> Result<crate::plugin::ImportResponse> {
        self.plugins
            .import_resources(plugin_id, resource_type, files)
            .await
    }

    pub async fn plugin_export_resources(
        &self,
        plugin_id: &str,
        resource_type: &str,
    ) -> Result<serde_json::Value> {
        self.plugins
            .export_resources(plugin_id, resource_type)
            .await
    }

    pub async fn plugin_refresh_resource(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<()> {
        self.plugins
            .refresh_resource(plugin_id, resource_type, resource_id)
            .await
    }

    pub async fn plugin_resource_action(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
        action_id: &str,
        input: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.plugins
            .resource_action(plugin_id, resource_type, resource_id, action_id, input)
            .await
    }

    pub async fn plugin_delete_resource(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<()> {
        self.plugins
            .delete_resource(plugin_id, resource_type, resource_id)
            .await
    }

    pub async fn plugin_update_resource_settings(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
        preferred: Option<bool>,
        concurrency: Option<crate::plugin::ResourceConcurrencySetting>,
    ) -> Result<()> {
        self.plugins
            .update_resource_settings(
                plugin_id,
                resource_type,
                resource_id,
                preferred,
                concurrency,
            )
            .await
    }

    pub async fn plugin_sync_models(&self, plugin_id: &str, provider_id: &str) -> Result<usize> {
        self.plugins.sync_models(plugin_id, provider_id).await
    }

    pub async fn plugin_update_settings(
        &self,
        plugin_id: &str,
        patch: crate::plugin::PluginSettingsPatch,
    ) -> Result<()> {
        self.plugins.update_plugin_settings(plugin_id, patch).await
    }

    pub fn plugin_browsers(&self) -> Vec<crate::plugin::DetectedBrowser> {
        self.plugins.detected_browsers()
    }

    pub async fn plugin_open_login_url(&self, plugin_id: &str, url: &str) -> Result<()> {
        self.plugins.open_login_url(plugin_id, url).await
    }

    pub async fn remove_plugin_configuration(&self, plugin_id: &str) -> Result<()> {
        self.plugins.remove(plugin_id).await
    }

    pub async fn uninstall_plugin(&self, plugin_id: &str) -> Result<()> {
        self.plugins.uninstall_plugin(plugin_id).await
    }

    pub async fn remote_plugin_catalog(&self) -> Result<crate::plugin::RemotePluginCatalog> {
        crate::plugin::marketplace::fetch_catalog(&self.store, &self.plugins).await
    }

    pub async fn install_remote_plugin(
        &self,
        input: crate::plugin::InstallRemotePluginInput,
    ) -> Result<crate::plugin::InstallRemotePluginResult> {
        crate::plugin::marketplace::install_or_update(&self.store, &self.plugins, input).await
    }

    pub async fn plugin_install_progress(&self) -> Vec<crate::plugin::PluginInstallProgress> {
        self.plugins.install_progress_list().await
    }

    pub async fn plugin_registry_settings(&self) -> Result<crate::storage::PluginRegistrySettings> {
        self.store.plugin_registry_settings().await
    }

    pub async fn set_plugin_registry_settings(
        &self,
        settings: crate::storage::PluginRegistrySettings,
    ) -> Result<crate::storage::PluginRegistrySettings> {
        self.store.set_plugin_registry_settings(settings).await
    }

    pub fn plugin_runtime_status(&self) -> PluginRuntimeStatus {
        self.plugin_runtime.status()
    }

    pub fn initialize_plugin_runtime(&self) -> PluginRuntimeStatus {
        self.plugin_runtime.initialize(self.store.clone())
    }

    pub fn cancel_plugin_runtime_initialization(&self) -> PluginRuntimeStatus {
        self.plugin_runtime.cancel_initialization()
    }

    async fn fetch_announcements(
        &self,
        client: &reqwest::Client,
        language: &str,
    ) -> Result<Vec<AnnouncementSlot>> {
        let endpoint = announcement_endpoint(language);
        let fetched: Result<AnnouncementsPayload> = async {
            let response = client
                .get(endpoint)
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await?;
            let status = response.status();
            if !status.is_success() {
                let message = response.text().await.unwrap_or_default();
                return Err(Error::Provider(format!(
                    "announcement JSON request failed ({status}): {}",
                    message.chars().take(200).collect::<String>()
                )));
            }
            response
                .json::<AnnouncementsPayload>()
                .await
                .map_err(Error::from)?
                .validate()
        }
        .await;

        let payload = match fetched {
            Ok(payload) => {
                match announcement_cache_path(language) {
                    Ok(cache_path) => {
                        if let Err(error) = write_announcement_cache(&cache_path, &payload).await {
                            tracing::warn!(%error, path = %cache_path.display(), "failed to update announcement cache");
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "failed to resolve announcement cache path")
                    }
                }
                payload
            }
            Err(fetch_error) => {
                tracing::warn!(%fetch_error, endpoint, "announcement JSON request failed; trying last valid cache");
                let cache_result: Result<AnnouncementsPayload> = async {
                    let cache_path = announcement_cache_path(language)?;
                    let cached = tokio::fs::read(cache_path).await?;
                    serde_json::from_slice::<AnnouncementsPayload>(&cached)
                        .map_err(Error::from)?
                        .validate()
                }
                .await;
                match cache_result {
                    Ok(payload) => payload,
                    Err(cache_error) => {
                        tracing::warn!(%cache_error, "no valid cached announcements are available");
                        return Err(fetch_error);
                    }
                }
            }
        };

        Ok(payload.into_active_items(chrono::Utc::now()))
    }

    async fn fetch_promotions(
        &self,
        client: &reqwest::Client,
        installation_id: &str,
        disabled_ad_ids: Option<&str>,
        language: &str,
    ) -> Result<Vec<AdSlot>> {
        let mut last_error: Option<Error> = None;

        for endpoint in ADS_ENDPOINTS {
            let mut request = client
                .get(endpoint)
                .header(DEVICE_ID_HEADER, installation_id)
                .header(OS_HEADER, std::env::consts::OS)
                .header(APP_VERSION_HEADER, &self.app_version)
                .header(LANGUAGE_HEADER, language)
                .timeout(std::time::Duration::from_secs(8));
            if let Some(disabled_ad_ids) = disabled_ad_ids.filter(|value| !value.is_empty()) {
                request = request.header(DISABLED_AD_IDS_HEADER, disabled_ad_ids);
            }
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) => {
                    tracing::warn!(%error, endpoint, "advertisement endpoint request failed, trying fallback");
                    last_error = Some(error.into());
                    continue;
                }
            };
            let status = response.status();
            if !status.is_success() {
                let message = response.text().await.unwrap_or_default();
                tracing::warn!(%status, endpoint, "advertisement endpoint returned error status, trying fallback");
                last_error = Some(Error::Provider(format!(
                    "advertisement service failed ({status}): {}",
                    message.chars().take(200).collect::<String>()
                )));
                continue;
            }
            match response.json::<PromotionsPayload>().await {
                Ok(parsed) => match parsed.into_menu_slots() {
                    Ok(valid) => return Ok(valid),
                    Err(error) => {
                        tracing::warn!(%error, endpoint, "advertisement payload validation failed, trying fallback");
                        last_error = Some(error);
                    }
                },
                Err(error) => {
                    tracing::warn!(%error, endpoint, "advertisement payload decode failed, trying fallback");
                    last_error = Some(error.into());
                }
            }
        }

        Err(last_error
            .unwrap_or_else(|| Error::Provider("all advertisement endpoints failed".into())))
    }

    pub(super) async fn about_config(
        &self,
        language: &str,
    ) -> Option<control_api::AboutConfigResponse> {
        let client = match self.clients.default_client().await {
            Ok(client) => client,
            Err(error) => {
                tracing::warn!(%error, "failed to build HTTP client for about config");
                return None;
            }
        };
        let endpoint = super::about::about_endpoint(language);
        let cache_path = super::about::about_cache_path(language).ok();
        super::about::fetch_with_cache(&client, endpoint, cache_path.as_deref()).await
    }

    pub(super) async fn ads(
        &self,
        disabled_ad_ids: Option<&str>,
        language: &str,
    ) -> Result<AdRuntime> {
        let client = self.clients.default_client().await?;
        let installation_id = self.store.installation_id().await?;
        let (announcements_result, promotions_result) = tokio::join!(
            self.fetch_announcements(&client, language),
            self.fetch_promotions(&client, &installation_id, disabled_ad_ids, language),
        );

        let mut runtime = match (announcements_result, promotions_result) {
            (Ok(announcements), Ok(promotions)) => AdRuntime {
                announcements,
                promotions,
            },
            (Ok(announcements), Err(error)) => {
                tracing::warn!(%error, "promotions fetch failed; returning announcements only");
                AdRuntime {
                    announcements,
                    promotions: Vec::new(),
                }
            }
            (Err(error), Ok(promotions)) => {
                tracing::warn!(%error, "announcements fetch failed; returning promotions only");
                AdRuntime {
                    announcements: Vec::new(),
                    promotions,
                }
            }
            (Err(ann_err), Err(promo_err)) => {
                tracing::warn!(%ann_err, %promo_err, "both announcements and promotions endpoints failed");
                return Err(promo_err);
            }
        };
        runtime.cache_images(&client).await;
        Ok(runtime)
    }

    pub(super) async fn dismiss_ad(&self, ad_id: &str, input: &AdDismissalInput) -> Result<()> {
        let client = self.clients.default_client().await?;
        let installation_id = self.store.installation_id().await?;
        let mut last_error: Option<Error> = None;

        for raw_endpoint in ADS_ENDPOINTS {
            let mut endpoint = Url::parse(raw_endpoint).map_err(|error| {
                Error::Config(format!("advertisement endpoint is invalid: {error}"))
            })?;
            endpoint.set_query(None);
            endpoint
                .path_segments_mut()
                .map_err(|_| {
                    Error::Config("advertisement endpoint cannot contain an ad id".into())
                })?
                .push(ad_id)
                .push("dismissals");
            let response = match client
                .post(endpoint)
                .header(DEVICE_ID_HEADER, &installation_id)
                .header(OS_HEADER, std::env::consts::OS)
                .header(APP_VERSION_HEADER, &self.app_version)
                .json(input)
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    last_error = Some(error.into());
                    continue;
                }
            };
            let status = response.status();
            if status.is_success() {
                return Ok(());
            }
            let message = response.text().await.unwrap_or_default();
            last_error = Some(Error::Provider(format!(
                "advertisement dismissal failed ({status}): {}",
                message.chars().take(200).collect::<String>()
            )));
        }

        Err(last_error.unwrap_or_else(|| {
            Error::Provider("all advertisement dismissal endpoints failed".into())
        }))
    }

    pub async fn models(&self) -> Result<Vec<ModelConfig>> {
        self.store.models().await
    }

    pub async fn overview(
        &self,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
        model_hashes: Option<&str>,
        bucket_ms: Option<i64>,
    ) -> Result<Overview> {
        self.store
            .overview(start_ms, end_ms, model_hashes, bucket_ms)
            .await
    }

    pub async fn create_models(&self, models: &[ModelConfigInput]) -> Result<Vec<ModelConfig>> {
        self.store.create_models(models).await
    }

    pub async fn reorder_models(&self, model_hashes: &[String]) -> Result<Vec<ModelConfig>> {
        self.store.reorder_models(model_hashes).await
    }

    pub async fn delete_model(&self, model_hash: &str) -> Result<()> {
        self.store.delete_model(model_hash).await
    }

    pub async fn update_model(
        &self,
        model_hash: &str,
        input: &ModelConfigInput,
    ) -> Result<ModelConfig> {
        self.store.update_model(model_hash, input).await
    }

    pub async fn test_model(
        &self,
        model_hash: &str,
        test_id: &str,
    ) -> Result<ModelConnectivityResult> {
        let cancellation = CancellationToken::new();
        let cancellation = {
            let mut tests = self
                .model_tests
                .lock()
                .expect("model test registry mutex poisoned");
            tests
                .entry(test_id.to_owned())
                .or_insert_with(|| cancellation.clone())
                .clone()
        };
        let result = self.run_model_test(model_hash, cancellation).await;
        self.model_tests
            .lock()
            .expect("model test registry mutex poisoned")
            .remove(test_id);
        result
    }

    pub fn cancel_model_test(&self, test_id: &str) {
        let cancellation = {
            let mut tests = self
                .model_tests
                .lock()
                .expect("model test registry mutex poisoned");
            tests.entry(test_id.to_owned()).or_default().clone()
        };
        cancellation.cancel();
    }

    async fn run_model_test(
        &self,
        model_hash: &str,
        cancellation: CancellationToken,
    ) -> Result<ModelConnectivityResult> {
        const TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);
        const TEST_PROMPT: &str = "Output the numbers 1 through 120 separated by a single space. No commas, no newlines, no explanation.";

        let mut model = ModelSpec::new(model_hash);
        if model_hash.starts_with(crate::plugin::ADAPTER_ID_PREFIX) {
            let descriptor = self.plugins.model_descriptor(model_hash).await?;
            model.display_name = Some(descriptor.display_name);
            model.max_output_tokens = Some(descriptor.max_output_tokens.unwrap_or(65_536));
        } else {
            let configured = self
                .store
                .model(model_hash)
                .await?
                .ok_or_else(|| Error::RunNotFound(format!("model {model_hash}")))?;
            configured.configure(&mut model);
            model.max_output_tokens = Some(configured.max_output_tokens().unwrap_or(65_536));
        }
        let call_id = format!("model-test-{}", uuid::Uuid::new_v4());
        let invocation = ModelInvocation {
            call_id: call_id.clone(),
            run_id: call_id.clone(),
            conversation_id: call_id.clone(),
            provider_call_index: 0,
            request: std::sync::Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: String::new(),
                    tools: Vec::new(),
                },
                model,
                vec![ProjectedMessage {
                    message_id: "connectivity-test".into(),
                    role: Role::User,
                    content: ProjectedContent::Parts(vec![ContentPart::Text {
                        text: TEST_PROMPT.into(),
                    }]),
                }],
            )),
        };
        let started = Instant::now();
        let mut first_valid_response_at = None;
        let mut output_tokens = None;
        let mut output = String::new();
        let stream = self.provider.stream(invocation, cancellation.clone());
        let completed = tokio::time::timeout(TEST_TIMEOUT, async {
            futures_util::pin_mut!(stream);
            let mut finished = false;
            while let Some(event) = stream.next().await {
                let event = event?;
                if first_valid_response_at.is_none() && is_valid_response_event(&event) {
                    first_valid_response_at = Some(Instant::now());
                }
                match event {
                    ModelEvent::TextDelta(delta) => {
                        output.push_str(&delta);
                    }
                    ModelEvent::Usage(usage) => {
                        if let Some(tokens) = usage.output_tokens.filter(|tokens| *tokens > 0) {
                            output_tokens = Some(
                                output_tokens.map_or(tokens, |current: u64| current.max(tokens)),
                            );
                        }
                    }
                    ModelEvent::Done(_) => finished = true,
                    _ => {}
                }
            }
            if cancellation.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if !finished {
                return Err(Error::Protocol(
                    "provider stream ended without Done during connectivity test".into(),
                ));
            }
            Ok(())
        })
        .await;
        match completed {
            Ok(result) => result?,
            Err(_) => {
                cancellation.cancel();
                self.store
                    .finish_llm_call(
                        &call_id,
                        "error",
                        None,
                        started.elapsed().as_millis().min(i64::MAX as u128) as i64,
                        Some("timeout"),
                        Some("model connectivity test timed out after 45 seconds"),
                    )
                    .await?;
                return Err(Error::Provider(
                    "model connectivity test timed out after 45 seconds".into(),
                ));
            }
        }
        let elapsed = started.elapsed();
        let output = output.trim().to_string();
        if first_valid_response_at.is_none() {
            return Err(Error::Provider(
                "model connectivity test received no valid response".into(),
            ));
        }
        let tokens_estimated = output_tokens.is_none();
        let output_tokens = output_tokens.unwrap_or_else(|| estimate_output_tokens(&output));
        Ok(ModelConnectivityResult {
            duration_ms: elapsed.as_millis().min(u128::from(u64::MAX)) as u64,
            first_valid_response_ms: first_valid_response_at.map(|first| {
                first
                    .duration_since(started)
                    .as_millis()
                    .min(u128::from(u64::MAX)) as u64
            }),
            output_tokens,
            tokens_per_second: if elapsed.is_zero() {
                0.0
            } else {
                output_tokens as f64 / elapsed.as_secs_f64()
            },
            tokens_estimated,
            output,
        })
    }

    pub async fn providers(&self) -> Result<Vec<ProviderConfig>> {
        self.store.providers().await
    }

    pub async fn create_provider(&self, input: &ProviderConfigInput) -> Result<ProviderConfig> {
        self.store.create_provider(input).await
    }

    pub async fn import_local_magpie(&self) -> Result<ProviderConfig> {
        let magpie = super::magpie::discover().await?;
        let base_url = format!("http://127.0.0.1:{}", magpie.port);
        if self
            .store
            .providers()
            .await?
            .iter()
            .any(|provider| provider.name == "Magpie" && provider.base_url == base_url)
        {
            return Err(Error::Config("本机 Magpie 已添加".into()));
        }

        let discovered_models = magpie
            .models
            .iter()
            .map(|model| model.model_id.clone())
            .collect();
        self.store
            .create_provider(&ProviderConfigInput {
                sort_order: 0,
                name: "Magpie".into(),
                icon: "brand:magpie".into(),
                enabled: true,
                enabled_clients: control_api::HarnessClient::all(),
                model_type: ModelType::OpenAi,
                base_url,
                use_full_url: false,
                api_key: Some("magpie-crbyok".into()),
                clear_credential: false,
                openai_endpoint: crate::model::OPENAI_CHAT_ENDPOINT.into(),
                openai_extra_params_enabled: false,
                openai_extra_params: serde_json::json!({}),
                custom_headers_enabled: false,
                custom_headers: serde_json::json!({}),
                anthropic_extra_params_enabled: false,
                anthropic_extra_params: serde_json::json!({}),
                discovered_models,
                models: magpie.models,
            })
            .await
    }

    pub async fn update_provider(
        &self,
        id: &str,
        input: &ProviderConfigInput,
    ) -> Result<ProviderConfig> {
        self.store.update_provider(id, input).await
    }

    pub async fn delete_provider(&self, id: &str) -> Result<()> {
        self.store.delete_provider(id).await
    }

    pub async fn sync_provider_models(
        &self,
        provider_id: &str,
        models: &[ProviderModelInput],
    ) -> Result<ProviderConfig> {
        self.store.sync_provider_models(provider_id, models).await
    }

    pub async fn update_provider_model(
        &self,
        provider_id: &str,
        model_row_id: &str,
        input: &ProviderModelUpdateInput,
    ) -> Result<ProviderModelConfig> {
        self.store
            .update_provider_model(provider_id, model_row_id, input)
            .await
    }

    pub async fn discover_provider_models(&self, provider_id: &str) -> Result<ProviderConfig> {
        let provider = self
            .store
            .provider(provider_id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {provider_id}")))?;
        let api_key = self.store.provider_api_key(provider_id).await?;
        let client = self.clients.default_client().await?;
        let base_url = crate::model::normalize_request_url(&provider.base_url)?;
        let default_headers = self.store.default_headers_settings().await?;
        let merged_headers = crate::provider::merge_header_objects(
            &default_headers,
            provider.custom_headers_enabled,
            &provider.custom_headers,
        );
        let discovered = discover_models_from_endpoint(
            &client,
            match provider.model_type {
                ModelType::OpenAi => ProviderType::OpenAiResponses,
                ModelType::Anthropic => ProviderType::Anthropic,
                ModelType::Gemini => ProviderType::Gemini,
            },
            &base_url,
            &api_key,
            &merged_headers,
        )
        .await?;
        self.store
            .save_provider_discovered_models(provider_id, &discovered.models)
            .await
    }

    pub async fn fetch_provider_favicon(&self, base_url: &str) -> Result<String> {
        let normalized = crate::model::normalize_request_url(base_url)?;
        let client = self.clients.default_client().await?;
        fetch_favicon_data_url(&client, &normalized).await
    }

    pub async fn discover_models(&self, input: &ModelDiscoveryInput) -> Result<DiscoveredModels> {
        let client = self.clients.default_client().await?;
        let base_url = crate::model::normalize_request_url(&input.base_url)?;
        let default_headers = self.store.default_headers_settings().await?;
        let merged_headers = crate::provider::merge_header_objects(
            &default_headers,
            input.custom_headers_enabled,
            &input.custom_headers,
        );
        discover_models_from_endpoint(
            &client,
            match input.model_type {
                ModelType::OpenAi => ProviderType::OpenAiResponses,
                ModelType::Anthropic => ProviderType::Anthropic,
                ModelType::Gemini => ProviderType::Gemini,
            },
            &base_url,
            &input.api_key,
            &merged_headers,
        )
        .await
    }

    pub async fn calls(&self, limit: i64) -> Result<Vec<CallSummary>> {
        let mut calls = self
            .store
            .llm_calls(limit)
            .await?
            .into_iter()
            .map(|call| {
                let route = call_route(&call.run_id, &call.provider_type);
                CallSummary {
                    call,
                    call_kind: "provider_llm",
                    route,
                }
            })
            .collect::<Vec<_>>();
        calls.extend(
            self.store
                .official_cursor_traces(limit)
                .await?
                .into_iter()
                .map(official_call),
        );
        calls.sort_by_key(|call| std::cmp::Reverse(call.call.created_at_ms));
        calls.truncate(limit.clamp(1, 500) as usize);
        Ok(calls)
    }

    pub async fn call(&self, call_id: &str) -> Result<CallDetail> {
        if let Some(call) = self.store.llm_call(call_id).await? {
            let cursor_trace = self.cursor_trace_detail(&call).await?;
            let route = call_route(&call.run_id, &call.provider_type);
            return Ok(CallDetail {
                request: self.store.llm_call_request(call_id).await?,
                response_chunks: self.store.llm_call_chunks(call_id).await?,
                call: CallSummary {
                    call,
                    call_kind: "provider_llm",
                    route,
                },
                cursor_trace,
            });
        }
        let request_id = call_id.strip_prefix("cursor:").unwrap_or(call_id);
        let trace = self
            .store
            .cursor_trace(request_id)
            .await?
            .filter(|trace| trace.route == "cursor_official")
            .ok_or_else(|| Error::RunNotFound(format!("call {call_id}")))?;
        Ok(CallDetail {
            call: official_call(trace.clone()),
            request: None,
            response_chunks: Vec::new(),
            cursor_trace: Some(self.cursor_trace_detail_from(trace).await?),
        })
    }

    /// Returns the Cursor trace linked to a provider call or an official
    /// trace addressed by its synthetic `cursor:<request_id>` call id.
    pub async fn call_trace(&self, call_id: &str) -> Result<Option<CursorTraceDetail>> {
        if let Some(call) = self.store.llm_call(call_id).await? {
            return self.cursor_trace_detail(&call).await;
        }
        let request_id = call_id.strip_prefix("cursor:").unwrap_or(call_id);
        let Some(trace) = self.store.cursor_trace(request_id).await? else {
            return Ok(None);
        };
        if trace.route != "cursor_official" {
            return Ok(None);
        }
        Ok(Some(self.cursor_trace_detail_from(trace).await?))
    }

    async fn cursor_trace_detail(
        &self,
        call: &LlmCallSummary,
    ) -> Result<Option<CursorTraceDetail>> {
        let Some(trace) = self
            .store
            .cursor_trace_for_run(&call.run_id, &call.conversation_id)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(self.cursor_trace_detail_from(trace).await?))
    }

    async fn cursor_trace_detail_from(
        &self,
        trace: CursorRunTraceSummary,
    ) -> Result<CursorTraceDetail> {
        let artifacts = self
            .store
            .cursor_trace_artifacts(&trace.request_id)
            .await?
            .into_iter()
            .map(cursor_artifact)
            .collect();
        Ok(CursorTraceDetail { trace, artifacts })
    }

    pub async fn observability(&self) -> Result<ObservabilitySettings> {
        Ok(ObservabilitySettings {
            detailed: self.store.detailed_logging().await?,
        })
    }

    pub async fn set_observability(
        &self,
        settings: ObservabilitySettings,
    ) -> Result<ObservabilitySettings> {
        self.store.set_detailed_logging(settings.detailed).await?;
        Ok(settings)
    }

    pub async fn ports(&self) -> Result<PortSettings> {
        self.store.port_settings().await
    }

    /// Read shape for the UI: whether a key is stored, never the key itself.
    pub async fn external_api_settings(&self) -> Result<ExternalApiStatus> {
        self.store.external_api_status().await
    }

    pub async fn set_external_api_settings(
        &self,
        settings: ExternalApiSettingsInput,
    ) -> Result<ExternalApiStatus> {
        self.store.set_external_api_settings(settings).await
    }

    pub async fn set_ports(&self, settings: PortSettings) -> Result<PortSettings> {
        self.store.set_port_settings(settings).await?;
        Ok(settings)
    }

    pub async fn statistics_storage(&self) -> Result<StatisticsStorage> {
        self.store.statistics_storage().await
    }

    pub async fn clear_statistics_storage(&self) -> Result<StatisticsStorage> {
        self.store.clear_statistics_storage().await
    }

    pub async fn clear_all_statistics_storage(&self) -> Result<StatisticsStorage> {
        self.store.clear_all_statistics_storage().await
    }

    pub async fn storage_report(&self) -> Result<StorageReport> {
        self.store.storage_report().await
    }

    pub async fn storage_table_usage(&self) -> Result<TableUsageReport> {
        self.store.table_usage().await
    }

    pub async fn conversation_usage_list(
        &self,
        query: &crate::storage::ConversationListQuery,
    ) -> Result<ConversationUsageList> {
        self.store.conversation_usage_list(query).await
    }

    pub async fn conversation_preview(
        &self,
        conversation_id: &str,
    ) -> Result<crate::storage::ConversationPreview> {
        self.store.conversation_preview(conversation_id).await
    }

    pub async fn clear_old_logs(&self) -> Result<ClearLogsReport> {
        self.store.clear_old_logs().await
    }

    pub async fn conversation_sizes(
        &self,
        conversation_ids: &[String],
    ) -> Result<Vec<ConversationSize>> {
        self.store.conversation_sizes(conversation_ids).await
    }

    pub async fn conversation_bytes(&self, conversation_ids: &[String]) -> Result<i64> {
        self.store.conversation_bytes(conversation_ids).await
    }

    pub async fn prune_conversations(
        &self,
        conversation_ids: &[String],
        mode: PruneMode,
    ) -> Result<Vec<PruneOutcome>> {
        self.store
            .prune_conversations(conversation_ids, None, mode)
            .await
    }

    pub async fn maintain_storage(&self, convert_auto_vacuum: bool) -> Result<MaintenanceStatus> {
        self.store.maintain(convert_auto_vacuum).await
    }

    pub async fn storage_retention(&self) -> Result<StorageRetention> {
        self.store.storage_retention().await
    }

    pub async fn set_storage_retention(
        &self,
        settings: StorageRetention,
    ) -> Result<StorageRetention> {
        self.store.set_storage_retention(settings).await
    }

    pub async fn storage_quota(&self) -> Result<QuotaStatus> {
        self.store.quota_status().await
    }

    pub async fn set_storage_quota(&self, quota: StorageQuota) -> Result<QuotaStatus> {
        self.store.set_storage_quota(quota).await?;
        self.store.quota_status().await
    }

    pub async fn proxy_settings(&self) -> Result<ProxySettings> {
        self.store.proxy_settings().await
    }

    pub async fn set_proxy_settings(&self, settings: ProxySettingsInput) -> Result<ProxySettings> {
        if settings.mode.is_custom() {
            let local_proxy_port = match self.cursor_harness.proxy_port().await {
                Some(port) => port,
                None => self.store.port_settings().await?.proxy_port,
            };
            crate::network::reject_self_proxy(&settings.address, local_proxy_port)?;
        }
        let settings = self.store.set_proxy_settings(settings).await?;
        self.clients.invalidate().await;
        self.cursor_harness.invalidate_compatibility_cache();
        Ok(settings)
    }

    pub async fn tab_settings(&self) -> Result<TabSettings> {
        self.store.tab_settings().await
    }

    pub async fn default_headers_settings(&self) -> Result<crate::storage::DefaultHeadersSettings> {
        self.store.default_headers_settings().await
    }

    pub async fn redaction_settings(&self) -> Result<crate::redaction::RedactionSettings> {
        self.store.redaction_settings().await
    }

    pub async fn set_redaction_settings(
        &self,
        settings: crate::redaction::RedactionSettings,
    ) -> Result<crate::redaction::RedactionSettings> {
        self.store.set_redaction_settings(settings).await
    }

    pub async fn preview_redaction(
        &self,
        settings: crate::redaction::RedactionSettings,
        text: &str,
    ) -> Result<crate::redaction::RedactionPreview> {
        self.redaction.preview(&settings, text).await
    }

    pub fn redaction_local_model_status(&self) -> crate::redaction::LocalModelStatus {
        self.redaction.local_model_status()
    }

    pub fn download_redaction_local_model(&self) -> crate::redaction::LocalModelStatus {
        self.redaction
            .start_local_model_download(self.clients.clone())
    }

    pub fn delete_redaction_local_model(&self) -> Result<crate::redaction::LocalModelStatus> {
        self.redaction.delete_local_model()
    }

    pub async fn set_default_headers_settings(
        &self,
        settings: crate::storage::DefaultHeadersSettings,
    ) -> Result<crate::storage::DefaultHeadersSettings> {
        self.store.set_default_headers_settings(settings).await
    }

    pub async fn set_tab_settings(&self, settings: TabSettings) -> Result<TabSettings> {
        self.cursor_harness.set_tab_settings(settings).await
    }

    pub async fn desktop_settings(&self) -> Result<DesktopSettings> {
        self.store.desktop_settings().await
    }

    pub async fn set_silent_start(&self, silent_start: bool) -> Result<DesktopSettings> {
        self.store.set_silent_start(silent_start).await
    }

    pub async fn cursor_error_settings(&self) -> Result<crate::storage::CursorErrorSettings> {
        self.store.cursor_error_settings().await
    }

    pub async fn update_cursor_error_settings(
        &self,
        input: crate::storage::CursorErrorSettingsInput,
    ) -> Result<crate::storage::CursorErrorSettings> {
        self.store.update_cursor_error_settings(input).await
    }

    pub async fn commit_settings(&self) -> Result<CommitSettings> {
        self.store.commit_settings().await
    }

    pub async fn set_commit_settings(&self, settings: CommitSettings) -> Result<CommitSettings> {
        self.store.set_commit_settings(settings).await
    }

    pub async fn review_settings(&self) -> Result<crate::storage::ReviewSettings> {
        self.store.review_settings().await
    }

    pub async fn set_review_settings(
        &self,
        settings: crate::storage::ReviewSettings,
    ) -> Result<crate::storage::ReviewSettings> {
        self.store.set_review_settings(settings).await
    }
}

pub(crate) fn call_route(run_id: &str, provider_type: &str) -> &'static str {
    if run_id.starts_with("external-api:") {
        "external_api"
    } else if provider_type == crate::model::ProviderType::Plugin.as_str() {
        "plugin"
    } else {
        "local_byok"
    }
}

pub(crate) fn official_call(trace: CursorRunTraceSummary) -> CallSummary {
    let model_id = trace.model_id.clone().unwrap_or_else(|| "Cursor".into());
    let ttfb = trace
        .first_response_at_ms
        .map(|value| (value - trace.received_at_ms).max(0));
    let duration = trace
        .finished_at_ms
        .map(|value| (value - trace.received_at_ms).max(0));
    let error = trace.error_message.clone();
    CallSummary {
        call: LlmCallSummary {
            call_id: format!("cursor:{}", trace.request_id),
            run_id: trace.request_id.clone(),
            routing: None,
            failover: None,
            cursor_http_version: trace.cursor_http_version.clone(),
            conversation_id: trace
                .conversation_id
                .clone()
                .unwrap_or_else(|| trace.request_id.clone()),
            provider_call_index: 0,
            model_hash: None,
            provider_type: "cursor-official".into(),
            provider_url: "https://api2.cursor.sh".into(),
            request_type: "cursor-run-sse".into(),
            request_url: "https://api2.cursor.sh/agent.v1.AgentService/RunSSE".into(),
            model_id: model_id.clone(),
            display_name: model_id,
            reasoning_effort: None,
            fast: None,
            status: trace.status.clone(),
            finish_reason: None,
            created_at_ms: trace.received_at_ms,
            request_started_at_ms: Some(trace.received_at_ms),
            response_headers_at_ms: trace.first_response_at_ms,
            first_event_at_ms: trace.first_response_at_ms,
            first_text_at_ms: None,
            first_valid_response_at_ms: None,
            finished_at_ms: trace.finished_at_ms,
            queue_ms: None,
            ttfb_ms: ttfb,
            ttft_ms: None,
            ttfr_ms: None,
            duration_ms: duration,
            input_tokens: None,
            output_tokens: None,
            total_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            reasoning_tokens: None,
            usage: None,
            message_count: 0,
            tool_count: 0,
            request_bytes: Some(trace.request_bytes),
            response_bytes: trace.response_bytes,
            stream_event_count: trace.response_event_count,
            http_status: trace.http_status,
            error_kind: error.as_ref().map(|_| "cursor_official".into()),
            error_message: error,
            detailed: true,
            redaction: None,
        },
        call_kind: "cursor_official",
        route: "cursor_official",
    }
}

fn cursor_artifact(artifact: CursorRunTraceArtifact) -> CursorTraceArtifactDetail {
    let byte_count = artifact.data.len();
    let (encoding, data) = match readable_utf8(&artifact.data) {
        Some(value) => ("utf8", value.into()),
        None => ("base64", STANDARD.encode(&artifact.data)),
    };
    CursorTraceArtifactDetail {
        seq: artifact.seq,
        artifact_type: artifact.artifact_type,
        source: artifact.source,
        metadata: artifact.metadata,
        created_at_ms: artifact.created_at_ms,
        byte_count,
        encoding,
        data,
    }
}

fn readable_utf8(data: &[u8]) -> Option<&str> {
    let value = std::str::from_utf8(data).ok()?;
    value
        .chars()
        .all(|character| !character.is_control() || matches!(character, '\n' | '\r' | '\t'))
        .then_some(value)
}

async fn discover_models_from_endpoint(
    client: &reqwest::Client,
    provider_type: ProviderType,
    base_url: &str,
    api_key: &str,
    custom_headers: &serde_json::Value,
) -> Result<DiscoveredModels> {
    let mut models = match provider_type {
        ProviderType::OpenAiChat | ProviderType::OpenAiResponses => {
            openai_models(client, base_url, api_key, custom_headers).await?
        }
        ProviderType::Anthropic => {
            anthropic_models(client, base_url, api_key, custom_headers).await?
        }
        ProviderType::Gemini => gemini_models(client, base_url, api_key, custom_headers).await?,
        ProviderType::OpenAiImages | ProviderType::Plugin => {
            return Err(Error::Config(
                "plugin providers discover models through their plugin".into(),
            ))
        }
    };
    models.sort();
    models.dedup();
    Ok(DiscoveredModels { models })
}

fn model_discovery_url(base_url: &str) -> Result<Url> {
    let mut url = Url::parse(base_url)
        .map_err(|error| Error::Config(format!("invalid model request URL: {error}")))?;
    if url.host_str().is_none() {
        return Err(Error::Config(
            "model request URL must contain a host".into(),
        ));
    }
    // 在现有路径上追加，而不是整段替换：多数编程套餐的 API 挂在子路径下
    // （/api/anthropic、/coding、/api/paas/v4 等），直接 set_path("/v1/models")
    // 会把这些前缀吃掉，发现请求必然 404
    let path = url.path().trim_end_matches('/');
    let last = path.rsplit('/').next().unwrap_or("");
    let versioned = last.len() > 1
        && last.starts_with('v')
        && last[1..].bytes().all(|byte| byte.is_ascii_digit());
    let new_path = if let Some(parent) = path.strip_suffix("/chat/completions") {
        // 完整请求 URL：剥掉端点段（chat/completions 是两段），换成 models
        format!("{parent}/models")
    } else if let Some(parent) = path
        .strip_suffix("/responses")
        .or_else(|| path.strip_suffix("/messages"))
        .or_else(|| path.strip_suffix("/completions"))
    {
        format!("{parent}/models")
    } else if path.is_empty() {
        "/v1/models".to_string()
    } else if versioned {
        // 已带版本段（/v1、/api/v3、/api/paas/v4）：只补 models
        format!("{path}/models")
    } else {
        format!("{path}/v1/models")
    };
    url.set_path(&new_path);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn model_discovery_urls(base_url: &str) -> Result<Vec<Url>> {
    let mut configured = Url::parse(base_url)
        .map_err(|error| Error::Config(format!("invalid model request URL: {error}")))?;
    let path = configured.path().trim_end_matches('/');
    let tail = path.rsplit('/').next().unwrap_or_default();
    if matches!(tail.to_ascii_lowercase().as_str(), "model" | "models") {
        configured.set_query(None);
        configured.set_fragment(None);
        return Ok(vec![configured]);
    }

    let primary = model_discovery_url(base_url)?;
    let versioned = tail.len() > 1
        && tail.starts_with('v')
        && tail[1..].bytes().all(|byte| byte.is_ascii_digit());
    let complete_request_url = [
        "/chat/completions",
        "/responses",
        "/messages",
        "/completions",
    ]
    .iter()
    .any(|suffix| path.to_ascii_lowercase().ends_with(suffix));
    if versioned || complete_request_url {
        return Ok(vec![primary]);
    }

    let Some(prefix) = primary.path().strip_suffix("/v1/models") else {
        return Ok(vec![primary]);
    };
    let mut fallback = primary.clone();
    fallback.set_path(&format!("{prefix}/models"));
    Ok(vec![primary, fallback])
}

enum DiscoveryAttemptError {
    Auth(Error),
    Http(Error),
    NonJson(Error),
    Transport(Error),
}

impl DiscoveryAttemptError {
    fn into_error(self) -> Error {
        match self {
            Self::Auth(error)
            | Self::Http(error)
            | Self::NonJson(error)
            | Self::Transport(error) => error,
        }
    }

    fn priority(&self) -> u8 {
        match self {
            Self::Auth(_) => 4,
            Self::Http(_) => 3,
            Self::Transport(_) => 2,
            Self::NonJson(_) => 1,
        }
    }
}

fn keep_better_error(
    current: Option<DiscoveryAttemptError>,
    candidate: DiscoveryAttemptError,
) -> Option<DiscoveryAttemptError> {
    match current {
        Some(existing) if existing.priority() >= candidate.priority() => Some(existing),
        _ => Some(candidate),
    }
}

async fn openai_models(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    custom_headers: &serde_json::Value,
) -> Result<Vec<String>> {
    let mut best_error = None;
    for url in model_discovery_urls(base_url)? {
        match openai_models_at(client, url, api_key, custom_headers).await {
            Ok(models) => return Ok(models),
            Err(error @ DiscoveryAttemptError::Auth(_)) => return Err(error.into_error()),
            Err(error) => best_error = keep_better_error(best_error, error),
        }
    }
    Err(best_error
        .map(DiscoveryAttemptError::into_error)
        .unwrap_or_else(|| Error::Provider("no model discovery URL available".into())))
}

async fn openai_models_at(
    client: &reqwest::Client,
    url: Url,
    api_key: &str,
    custom_headers: &serde_json::Value,
) -> std::result::Result<Vec<String>, DiscoveryAttemptError> {
    let mut request = client
        .get(url.clone())
        .timeout(std::time::Duration::from_secs(20));
    if !api_key.is_empty() {
        request = request.bearer_auth(api_key);
    }
    let response = apply_discovery_headers(request, custom_headers)
        .map_err(DiscoveryAttemptError::Transport)?
        .send()
        .await
        .map_err(|error| {
            DiscoveryAttemptError::Transport(Error::Provider(format!(
                "model discovery request to {url} failed: {error}"
            )))
        })?;
    let body = decode_discovery_json(&url, response).await?;
    Ok(extract_discovered_model_ids(&body))
}

async fn anthropic_models(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    custom_headers: &serde_json::Value,
) -> Result<Vec<String>> {
    let mut best_error = None;
    for url in model_discovery_urls(base_url)? {
        match anthropic_models_at(client, url, api_key, custom_headers).await {
            Ok(models) => return Ok(models),
            Err(error @ DiscoveryAttemptError::Auth(_)) => return Err(error.into_error()),
            Err(error) => best_error = keep_better_error(best_error, error),
        }
    }
    Err(best_error
        .map(DiscoveryAttemptError::into_error)
        .unwrap_or_else(|| Error::Provider("no model discovery URL available".into())))
}

async fn anthropic_models_at(
    client: &reqwest::Client,
    url: Url,
    api_key: &str,
    custom_headers: &serde_json::Value,
) -> std::result::Result<Vec<String>, DiscoveryAttemptError> {
    match anthropic_models_with_auth(client, &url, api_key, custom_headers, false).await {
        Ok(models) => Ok(models),
        Err(first_error @ DiscoveryAttemptError::Auth(_))
            if !api_key.is_empty() && !has_header(custom_headers, "authorization") =>
        {
            match anthropic_models_with_auth(client, &url, api_key, custom_headers, true).await {
                Ok(models) => Ok(models),
                Err(_) => Err(first_error),
            }
        }
        Err(error) => Err(error),
    }
}

async fn anthropic_models_with_auth(
    client: &reqwest::Client,
    url: &Url,
    api_key: &str,
    custom_headers: &serde_json::Value,
    use_bearer_auth: bool,
) -> std::result::Result<Vec<String>, DiscoveryAttemptError> {
    let mut after_id = None::<String>;
    let mut found = BTreeSet::new();
    loop {
        let mut request = client
            .get(url.clone())
            .timeout(std::time::Duration::from_secs(20))
            .query(&[("limit", "100")])
            .header("anthropic-version", "2023-06-01");
        if !api_key.is_empty() {
            if use_bearer_auth {
                request = request.bearer_auth(api_key);
            } else {
                request = request.header("x-api-key", api_key);
            }
        }
        if let Some(after_id) = &after_id {
            request = request.query(&[("after_id", after_id)]);
        }
        let response = apply_discovery_headers(request, custom_headers)
            .map_err(DiscoveryAttemptError::Transport)?
            .send()
            .await
            .map_err(|error| {
                DiscoveryAttemptError::Transport(Error::Provider(format!(
                    "model discovery request to {url} failed: {error}"
                )))
            })?;
        let body = decode_discovery_json(url, response).await?;
        found.extend(extract_discovered_model_ids(&body));
        if body.get("has_more").and_then(serde_json::Value::as_bool) != Some(true) {
            break;
        }
        after_id = body
            .get("last_id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        if after_id.is_none() {
            return Err(DiscoveryAttemptError::Http(Error::Provider(
                "Anthropic model response has_more without last_id".into(),
            )));
        }
    }
    Ok(found.into_iter().collect())
}

fn gemini_discovery_urls(base_url: &str) -> Result<Vec<Url>> {
    let mut url = Url::parse(base_url)
        .map_err(|error| Error::Config(format!("invalid model request URL: {error}")))?;
    if url.host_str().is_none() {
        return Err(Error::Config(
            "model request URL must contain a host".into(),
        ));
    }
    url.set_query(None);
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_owned();
    let stripped = if let Some(idx) = path.find("/models/") {
        &path[..idx]
    } else if let Some(prefix) = path.strip_suffix("/models") {
        prefix
    } else {
        path.as_str()
    };
    let tail = stripped.rsplit('/').next().unwrap_or_default();
    let has_version = tail.strip_prefix('v').is_some_and(|rest| {
        let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        digits > 0
            && (rest[digits..].is_empty()
                || rest[digits..].eq_ignore_ascii_case("alpha")
                || rest[digits..].eq_ignore_ascii_case("beta"))
    });
    if has_version {
        let mut target = url.clone();
        target.set_path(&format!("{stripped}/models"));
        return Ok(vec![target]);
    }
    let mut primary = url.clone();
    primary.set_path(&format!("{stripped}/v1beta/models"));
    let mut fallback = url;
    fallback.set_path(&format!("{stripped}/models"));
    Ok(vec![primary, fallback])
}

async fn gemini_models(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    custom_headers: &serde_json::Value,
) -> Result<Vec<String>> {
    let mut best_error = None;
    for url in gemini_discovery_urls(base_url)? {
        match gemini_models_at(client, url, api_key, custom_headers).await {
            Ok(models) => return Ok(models),
            Err(error @ DiscoveryAttemptError::Auth(_)) => return Err(error.into_error()),
            Err(error) => best_error = keep_better_error(best_error, error),
        }
    }
    Err(best_error
        .map(DiscoveryAttemptError::into_error)
        .unwrap_or_else(|| Error::Provider("no model discovery URL available".into())))
}

async fn gemini_models_at(
    client: &reqwest::Client,
    url: Url,
    api_key: &str,
    custom_headers: &serde_json::Value,
) -> std::result::Result<Vec<String>, DiscoveryAttemptError> {
    match gemini_models_with_auth(client, &url, api_key, custom_headers, false).await {
        Ok(models) => Ok(models),
        Err(first_error @ DiscoveryAttemptError::Auth(_))
            if !api_key.is_empty() && !has_header(custom_headers, "authorization") =>
        {
            match gemini_models_with_auth(client, &url, api_key, custom_headers, true).await {
                Ok(models) => Ok(models),
                Err(_) => Err(first_error),
            }
        }
        Err(error) => Err(error),
    }
}

async fn gemini_models_with_auth(
    client: &reqwest::Client,
    url: &Url,
    api_key: &str,
    custom_headers: &serde_json::Value,
    use_bearer_auth: bool,
) -> std::result::Result<Vec<String>, DiscoveryAttemptError> {
    let mut page_token = None::<String>;
    let mut found = BTreeSet::new();
    for _ in 0..10 {
        let mut request = client
            .get(url.clone())
            .timeout(std::time::Duration::from_secs(20))
            .query(&[("pageSize", "100")]);
        if !api_key.is_empty() {
            if use_bearer_auth {
                request = request.bearer_auth(api_key);
            } else if !has_header(custom_headers, "x-goog-api-key") {
                request = request.header("x-goog-api-key", api_key);
            }
        }
        if let Some(token) = &page_token {
            request = request.query(&[("pageToken", token)]);
        }
        let response = apply_discovery_headers(request, custom_headers)
            .map_err(DiscoveryAttemptError::Transport)?
            .send()
            .await
            .map_err(|error| {
                DiscoveryAttemptError::Transport(Error::Provider(format!(
                    "model discovery request to {url} failed: {error}"
                )))
            })?;
        let body = decode_discovery_json(url, response).await?;
        found.extend(extract_gemini_model_ids(&body));
        page_token = body
            .get("nextPageToken")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if page_token.is_none() {
            break;
        }
    }
    Ok(found.into_iter().collect())
}

fn extract_gemini_model_ids(body: &serde_json::Value) -> Vec<String> {
    if let Some(models) = body.get("models").and_then(serde_json::Value::as_array) {
        let mut ids = Vec::new();
        for item in models {
            let Some(obj) = item.as_object() else {
                if let Some(s) = item.as_str() {
                    let clean = s.trim().strip_prefix("models/").unwrap_or(s.trim());
                    if !clean.is_empty() {
                        ids.push(clean.to_owned());
                    }
                }
                continue;
            };
            if let Some(methods) = obj
                .get("supportedGenerationMethods")
                .and_then(serde_json::Value::as_array)
            {
                if !methods.is_empty()
                    && !methods
                        .iter()
                        .any(|m| m.as_str() == Some("generateContent"))
                {
                    continue;
                }
            }
            if let Some(raw) = obj
                .get("name")
                .or_else(|| obj.get("id"))
                .and_then(serde_json::Value::as_str)
            {
                let clean = raw.trim().strip_prefix("models/").unwrap_or(raw.trim());
                if !clean.is_empty() {
                    ids.push(clean.to_owned());
                }
            }
        }
        if !ids.is_empty() {
            return ids;
        }
    }
    extract_discovered_model_ids(body)
        .into_iter()
        .map(|id| id.strip_prefix("models/").unwrap_or(&id).to_owned())
        .collect()
}

async fn decode_discovery_json(
    url: &Url,
    response: reqwest::Response,
) -> std::result::Result<serde_json::Value, DiscoveryAttemptError> {
    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("unknown")
        .to_owned();
    let bytes = response.bytes().await.map_err(|error| {
        DiscoveryAttemptError::Transport(Error::Provider(format!(
            "failed reading model discovery response from {url} ({status}): {error}"
        )))
    })?;
    let trimmed = strip_utf8_bom(bytes.as_ref());
    let parsed = serde_json::from_slice::<serde_json::Value>(trimmed);
    if !status.is_success() {
        let detail = match &parsed {
            Ok(json) => extract_error_message(json).unwrap_or_else(|| body_preview(trimmed)),
            Err(_) => body_preview(trimmed),
        };
        let error = Error::Provider(format!(
            "model discovery failed ({status}, {url}): {detail}"
        ));
        return if matches!(
            status,
            reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
        ) {
            Err(DiscoveryAttemptError::Auth(error))
        } else {
            Err(DiscoveryAttemptError::Http(error))
        };
    }
    parsed.map_err(|parse_error| {
        let preview = body_preview(trimmed);
        DiscoveryAttemptError::NonJson(Error::Provider(format!(
            "model discovery at {url} returned invalid JSON ({status}, {content_type}): {parse_error}; body: {preview}"
        )))
    })
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    let without_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let start = without_bom
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(without_bom.len());
    let end = without_bom
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |index| index + 1);
    &without_bom[start..end]
}

fn body_preview(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "<empty body>".into();
    }
    let text = String::from_utf8_lossy(bytes);
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut preview: String = collapsed.chars().take(200).collect();
    if collapsed.chars().count() > 200 {
        preview.push('…');
    }
    preview
}

fn extract_error_message(value: &serde_json::Value) -> Option<String> {
    let candidate = value
        .pointer("/error/message")
        .or_else(|| value.get("error").filter(|v| v.is_string()))
        .or_else(|| value.get("message"))
        .or_else(|| value.get("detail"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    candidate.map(str::to_owned)
}

fn extract_discovered_model_ids(body: &serde_json::Value) -> Vec<String> {
    let candidates = [
        body.get("data"),
        body.pointer("/data/models"),
        body.get("models"),
        Some(body),
    ];
    for candidate in candidates.into_iter().flatten() {
        let ids = model_ids(candidate);
        if !ids.is_empty() {
            return ids;
        }
    }
    Vec::new()
}

fn model_ids(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| match item {
            serde_json::Value::String(id) => Some(id.trim().to_owned()).filter(|s| !s.is_empty()),
            serde_json::Value::Object(object) => object
                .get("id")
                .or_else(|| object.get("name"))
                .or_else(|| object.get("model"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            _ => None,
        })
        .collect()
}

fn has_header(headers: &serde_json::Value, target: &str) -> bool {
    headers
        .as_object()
        .is_some_and(|object| object.keys().any(|name| name.eq_ignore_ascii_case(target)))
}

fn estimate_output_tokens(output: &str) -> u64 {
    let words = output.split_whitespace().count() as u64;
    if words > 0 {
        words
    } else if output.is_empty() {
        0
    } else {
        (output.chars().count() as u64).div_ceil(4)
    }
}

fn apply_discovery_headers(
    mut request: reqwest::RequestBuilder,
    headers: &serde_json::Value,
) -> Result<reqwest::RequestBuilder> {
    if !has_header(headers, "accept") {
        request = request.header(reqwest::header::ACCEPT, "application/json");
    }
    // Avoid broken zstd/brotli/gzip middleboxes on third-party relays when
    // fetching small JSON model catalogs unless the user explicitly overrides it.
    if !has_header(headers, "accept-encoding") {
        request = request.header(reqwest::header::ACCEPT_ENCODING, "identity");
    }
    let object = headers
        .as_object()
        .ok_or_else(|| Error::Config("custom headers must be an object".into()))?;
    for (name, value) in object {
        if name.eq_ignore_ascii_case("user-agent") {
            continue;
        }
        let value = value
            .as_str()
            .ok_or_else(|| Error::Config(format!("custom header {name} must be a string")))?;
        let name = HeaderName::try_from(name)
            .map_err(|error| Error::Config(format!("invalid header name: {error}")))?;
        let value = HeaderValue::try_from(value)
            .map_err(|error| Error::Config(format!("invalid header value: {error}")))?;
        request = request.header(name, value);
    }
    Ok(request)
}

async fn fetch_favicon_data_url(client: &reqwest::Client, base_url: &str) -> Result<String> {
    const MAX_FAVICON_BYTES: usize = 90_000;
    let parsed = Url::parse(base_url)
        .map_err(|error| Error::Config(format!("invalid provider URL: {error}")))?;
    let mut origin = parsed.clone();
    origin.set_path("/");
    origin.set_query(None);
    origin.set_fragment(None);

    let mut candidates = Vec::new();
    // Try reading the site root HTML to locate declared <link rel="icon"> tags.
    if let Ok(response) = client
        .get(origin.clone())
        .timeout(std::time::Duration::from_secs(8))
        .header(reqwest::header::ACCEPT, "text/html,*/*")
        .send()
        .await
    {
        if response.status().is_success() {
            if let Ok(html) = response.text().await {
                candidates.extend(extract_html_icon_urls(&origin, &html));
            }
        }
    }
    for path in [
        "/favicon.svg",
        "/favicon.png",
        "/favicon.ico",
        "/apple-touch-icon.png",
    ] {
        if let Ok(url) = origin.join(path) {
            if !candidates.iter().any(|existing| existing == &url) {
                candidates.push(url);
            }
        }
    }

    for candidate in candidates.into_iter().take(6) {
        let Ok(response) = client
            .get(candidate.clone())
            .timeout(std::time::Duration::from_secs(8))
            .header(reqwest::header::ACCEPT, "image/*,*/*;q=0.8")
            .send()
            .await
        else {
            continue;
        };
        if !response.status().is_success() {
            continue;
        }
        let header_mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| {
                value
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            });
        let Ok(bytes) = response.bytes().await else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > MAX_FAVICON_BYTES {
            continue;
        }
        let Some(mime) = detect_favicon_mime(header_mime.as_deref(), candidate.path(), &bytes)
        else {
            continue;
        };
        return Ok(format!("data:{mime};base64,{}", STANDARD.encode(&bytes)));
    }

    Err(Error::Provider(format!(
        "no website icon found for {}",
        origin.host_str().unwrap_or(base_url)
    )))
}

fn extract_html_icon_urls(origin: &Url, html: &str) -> Vec<Url> {
    let document = scraper::Html::parse_document(html);
    let Ok(selector) = scraper::Selector::parse("link[rel][href]") else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for element in document.select(&selector) {
        let rel = element
            .value()
            .attr("rel")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !rel
            .split_whitespace()
            .any(|token| token == "icon" || token == "apple-touch-icon")
        {
            continue;
        }
        let Some(href) = element.value().attr("href").map(str::trim) else {
            continue;
        };
        if href.is_empty() || href.starts_with("data:") {
            continue;
        }
        if let Ok(resolved) = origin.join(href) {
            if matches!(resolved.scheme(), "http" | "https")
                && !urls.iter().any(|existing| existing == &resolved)
            {
                urls.push(resolved);
            }
        }
    }
    urls
}

fn detect_favicon_mime(
    header_mime: Option<&str>,
    path: &str,
    bytes: &[u8],
) -> Option<&'static str> {
    // Reject HTML error pages disguised as 200 OK.
    let head = std::str::from_utf8(&bytes[..bytes.len().min(64)])
        .unwrap_or("")
        .trim_start()
        .to_ascii_lowercase();
    if head.starts_with("<!doctype html") || head.starts_with("<html") {
        return None;
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) || bytes.starts_with(&[0x00, 0x00, 0x02, 0x00])
    {
        return Some("image/x-icon");
    }
    if head.starts_with("<svg") || head.contains("<svg") {
        return Some("image/svg+xml");
    }
    match header_mime {
        Some("image/png") => Some("image/png"),
        Some("image/jpeg" | "image/jpg") => Some("image/jpeg"),
        Some("image/webp") => Some("image/webp"),
        Some("image/gif") => Some("image/gif"),
        Some("image/svg+xml") => Some("image/svg+xml"),
        Some("image/x-icon" | "image/vnd.microsoft.icon") => Some("image/x-icon"),
        _ if path.to_ascii_lowercase().ends_with(".ico") => Some("image/x-icon"),
        _ => None,
    }
}

#[cfg(test)]
mod discovery_tests {
    use axum::{
        http::{HeaderMap, StatusCode},
        routing::get,
        Router,
    };

    use super::*;

    async fn spawn_mock_upstream(router: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn openai_discovery_handles_bom_and_models_key_and_html_fallback() {
        let base_url = spawn_mock_upstream(
            Router::new()
                .route(
                    "/v1/models",
                    get(|| async {
                        (
                            StatusCode::OK,
                            [("content-type", "application/json")],
                            "\u{feff}{\"models\":[{\"id\":\"deepseek-v4\"},{\"name\":\"glm-5\"}]}",
                        )
                    }),
                )
                .route(
                    "/models",
                    get(|| async { (StatusCode::OK, "<!DOCTYPE html><html>SPA</html>") }),
                ),
        )
        .await;
        let client = reqwest::Client::new();
        let discovered = discover_models_from_endpoint(
            &client,
            ProviderType::OpenAiResponses,
            &base_url,
            "sk-test",
            &empty_json_object(),
        )
        .await
        .unwrap();
        assert_eq!(discovered.models, vec!["deepseek-v4", "glm-5"]);
    }

    #[tokio::test]
    async fn openai_discovery_preserves_auth_error_instead_of_html_decode_error() {
        let base_url = spawn_mock_upstream(
            Router::new()
                .route(
                    "/v1/models",
                    get(|| async {
                        (
                            StatusCode::UNAUTHORIZED,
                            [("content-type", "application/json")],
                            r#"{"error":{"message":"invalid api key"}}"#,
                        )
                    }),
                )
                .route(
                    "/models",
                    get(|| async { (StatusCode::OK, "<!DOCTYPE html><html>SPA</html>") }),
                ),
        )
        .await;
        let client = reqwest::Client::new();
        let err = discover_models_from_endpoint(
            &client,
            ProviderType::OpenAiResponses,
            &base_url,
            "sk-bad",
            &empty_json_object(),
        )
        .await
        .unwrap_err();
        let message = err.to_string();
        assert!(message.contains("401"), "unexpected error: {message}");
        assert!(
            message.contains("invalid api key"),
            "unexpected error: {message}"
        );
    }

    #[tokio::test]
    async fn anthropic_discovery_falls_back_to_bearer_auth_on_401() {
        let base_url = spawn_mock_upstream(Router::new().route(
            "/v1/models",
            get(|headers: HeaderMap| async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("");
                if auth == "Bearer sk-relay" {
                    (
                        StatusCode::OK,
                        [("content-type", "application/json")],
                        r#"{"data":[{"id":"claude-sonnet-4-5"}]}"#,
                    )
                } else {
                    (
                        StatusCode::UNAUTHORIZED,
                        [("content-type", "text/plain")],
                        "bearer token required",
                    )
                }
            }),
        ))
        .await;
        let client = reqwest::Client::new();
        let discovered = discover_models_from_endpoint(
            &client,
            ProviderType::Anthropic,
            &base_url,
            "sk-relay",
            &empty_json_object(),
        )
        .await
        .unwrap();
        assert_eq!(discovered.models, vec!["claude-sonnet-4-5"]);
    }

    #[tokio::test]
    async fn gemini_discovery_strips_models_prefix_and_filters_generate_content() {
        let base_url = spawn_mock_upstream(Router::new().route(
            "/v1beta/models",
            get(|headers: HeaderMap| async move {
                assert_eq!(
                    headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()),
                    Some("AIza-test")
                );
                (
                    StatusCode::OK,
                    [("content-type", "application/json")],
                    r#"{"models":[{"name":"models/gemini-2.5-pro","supportedGenerationMethods":["generateContent","countTokens"]},{"name":"models/text-embedding-004","supportedGenerationMethods":["embedContent"]}]}"#,
                )
            }),
        ))
        .await;
        let client = reqwest::Client::new();
        let discovered = discover_models_from_endpoint(
            &client,
            ProviderType::Gemini,
            &base_url,
            "AIza-test",
            &empty_json_object(),
        )
        .await
        .unwrap();
        assert_eq!(discovered.models, vec!["gemini-2.5-pro"]);
    }
}
