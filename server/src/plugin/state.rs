//! Owns core-side persistence of plugin resources and model catalogs.
use control_api::HarnessClient;
use serde::{Deserialize, Serialize};

use super::data::PluginDataStore;
use crate::{Error, Result};

/// 核心理解的资源运行状态;插件只能通过 draft/patch/report 改变它。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ResourceState {
    Ready,
    Cooling {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_at_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Invalid {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

impl ResourceState {
    /// 冷却到期后自动恢复可用。
    pub fn is_ready(&self, now_ms: i64) -> bool {
        match self {
            Self::Ready => true,
            Self::Cooling { retry_at_ms, .. } => retry_at_ms.is_some_and(|at| at <= now_ms),
            Self::Invalid { .. } => false,
        }
    }
}

/// 核心持久化的一条插件资源。`private_data` 只回传给插件。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ResourceRecord {
    pub id: String,
    pub key: String,
    pub private_data: serde_json::Value,
    pub state: ResourceState,
    #[serde(default)]
    pub preferred: bool,
    /// None = 沿用提供商默认并发; Some(0) = 不限制; Some(n) = 最大并发 n。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u32>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

pub const MAX_RESOURCE_CONCURRENCY: u32 = 1000;
pub const MAX_PLUGIN_CUSTOM_NAME_CHARS: usize = 80;
pub const MAX_PLUGIN_LOGIN_BROWSER_CHARS: usize = 512;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PluginSettings {
    #[serde(default)]
    pub cursor_acp: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_cursor_models: Vec<String>,
    #[serde(default = "default_plugin_enabled")]
    pub enabled: bool,
    #[serde(default = "HarnessClient::all")]
    pub enabled_clients: Vec<HarnessClient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_browser: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginSettingsPatch {
    pub cursor_acp: Option<bool>,
    pub hidden_cursor_models: Option<Vec<String>>,
    pub enabled: Option<bool>,
    pub enabled_clients: Option<Vec<HarnessClient>>,
    pub custom_name: Option<String>,
    pub login_browser: Option<String>,
}

fn default_plugin_enabled() -> bool {
    true
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            enabled_clients: HarnessClient::all(),
            cursor_acp: false,
            hidden_cursor_models: Vec::new(),
            custom_name: None,
            login_browser: None,
        }
    }
}

impl PluginSettings {
    pub fn effective_name<'a>(&'a self, default_name: &'a str) -> &'a str {
        self.custom_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(default_name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceConcurrencySetting {
    Inherit,
    Unlimited,
    Custom(u32),
}

impl ResourceRecord {
    /// 传给插件的快照形状(SDK 的 ResourceSnapshot)。
    pub fn snapshot(&self, resource_type: &str) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "type": resource_type,
            "key": self.key,
            "privateData": self.private_data,
            "state": state_json(&self.state),
        })
    }
}

fn state_json(state: &ResourceState) -> serde_json::Value {
    match state {
        ResourceState::Ready => serde_json::json!({ "status": "ready" }),
        ResourceState::Cooling {
            retry_at_ms,
            message,
        } => serde_json::json!({
            "status": "cooling",
            "retryAtMs": retry_at_ms,
            "message": message,
        }),
        ResourceState::Invalid { message } => serde_json::json!({
            "status": "invalid",
            "message": message,
        }),
    }
}

/// 插件返回的新资源(SDK 的 ResourceDraft)。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceDraft {
    pub key: String,
    pub private_data: serde_json::Value,
    #[serde(default)]
    pub state: Option<ResourceStateInput>,
}

/// 插件对单条资源的部分更新(SDK 的 ResourcePatch)。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourcePatch {
    #[serde(default)]
    pub private_data: Option<serde_json::Value>,
    #[serde(default)]
    pub state: Option<ResourceStateInput>,
}

/// SDK 侧 camelCase 状态输入,转换成核心存储形状。
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ResourceStateInput {
    Ready,
    Cooling {
        #[serde(default, rename = "retryAtMs")]
        retry_at_ms: Option<i64>,
        #[serde(default)]
        message: Option<String>,
    },
    Invalid {
        #[serde(default)]
        message: Option<String>,
    },
}

impl From<ResourceStateInput> for ResourceState {
    fn from(input: ResourceStateInput) -> Self {
        match input {
            ResourceStateInput::Ready => Self::Ready,
            ResourceStateInput::Cooling {
                retry_at_ms,
                message,
            } => Self::Cooling {
                retry_at_ms,
                message,
            },
            ResourceStateInput::Invalid { message } => Self::Invalid { message },
        }
    }
}

/// 插件发现的一个模型(SDK 的 ModelDefinition),由核心整体替换目录。
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct StoredModel {
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub visible_clients: Option<Vec<HarnessClient>>,
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub max_output_tokens: Option<u64>,
    #[serde(default)]
    pub images: bool,
    #[serde(default)]
    pub image_generation: bool,
    #[serde(default)]
    pub custom_name: Option<String>,
    #[serde(default = "default_model_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub private_data: serde_json::Value,
}

fn default_model_enabled() -> bool {
    true
}

impl StoredModel {
    pub fn from_definition(value: &serde_json::Value) -> Result<Self> {
        let object = value
            .as_object()
            .ok_or_else(|| Error::Protocol("plugin model definition must be an object".into()))?;
        let id = object
            .get("id")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| Error::Protocol("plugin model definition requires id".into()))?;
        let display_name = object
            .get("displayName")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| {
                Error::Protocol("plugin model definition requires displayName".into())
            })?;
        let capabilities = object
            .get("capabilities")
            .and_then(|value| value.as_object());
        let capability = |name: &str| {
            capabilities
                .and_then(|value| value.get(name))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        };
        Ok(Self {
            id: id.to_owned(),
            display_name: display_name.to_owned(),
            description: object
                .get("description")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            max_output_tokens: object
                .get("maxOutputTokens")
                .and_then(serde_json::Value::as_u64),
            images: capability("images"),
            image_generation: false,
            visible_clients: None,
            pending: false,
            custom_name: None,
            enabled: true,
            private_data: object
                .get("privateData")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        })
    }

    /// 传给插件的模型快照(SDK 的 ModelSnapshot)。
    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "displayName": self.display_name,
            "description": self.description,
            "maxOutputTokens": self.max_output_tokens,
            "capabilities": { "images": self.images },
            "privateData": self.private_data,
        })
    }
}

/// 资源与模型目录的核心存储,构建在插件私有 JSON 文件之上。
#[derive(Clone)]
pub struct PluginStateStore {
    pub(super) data: PluginDataStore,
    resource_writes: std::sync::Arc<tokio::sync::Mutex<()>>,
}

pub struct UpsertOutcome {
    pub added: usize,
    pub updated: usize,
}

impl PluginStateStore {
    pub fn new(data: PluginDataStore) -> Self {
        Self {
            data,
            resource_writes: Default::default(),
        }
    }

    /// One opaque UUID per plugin installation, independent of login and account choice.
    pub async fn oauth_host_id(&self, plugin_id: &str) -> Result<String> {
        let _guard = self.resource_writes.lock().await;
        let key = "oauth-host-id";
        let saved = self.data.read(plugin_id, key).await?;
        if !saved.is_null() {
            return Ok(serde_json::from_value(saved)?);
        }
        let id = format!("urn:uuid:{}", uuid::Uuid::new_v4());
        self.data
            .update(plugin_id, key, &serde_json::json!(id))
            .await?;
        Ok(id)
    }

    pub async fn resources(
        &self,
        plugin_id: &str,
        resource_type: &str,
    ) -> Result<Vec<ResourceRecord>> {
        let value = self
            .data
            .read(plugin_id, &resource_key(resource_type))
            .await?;
        if value.is_null() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_value(value)?)
    }

    pub async fn upsert_resources(
        &self,
        plugin_id: &str,
        resource_type: &str,
        drafts: Vec<ResourceDraft>,
    ) -> Result<UpsertOutcome> {
        let _guard = self.resource_writes.lock().await;
        let mut records = self.resources(plugin_id, resource_type).await?;
        let now = now_ms();
        let mut outcome = UpsertOutcome {
            added: 0,
            updated: 0,
        };
        for draft in drafts {
            if draft.key.trim().is_empty() {
                return Err(Error::Protocol("plugin resource draft requires key".into()));
            }
            let state = draft
                .state
                .map_or(ResourceState::Ready, ResourceState::from);
            match records.iter_mut().find(|record| record.key == draft.key) {
                Some(existing) => {
                    existing.private_data = draft.private_data;
                    existing.state = state;
                    existing.updated_at_ms = now;
                    outcome.updated += 1;
                }
                None => {
                    records.push(ResourceRecord {
                        id: uuid::Uuid::new_v4().to_string(),
                        key: draft.key,
                        private_data: draft.private_data,
                        state,
                        preferred: plugin_id == super::builtin::CODEX_PLAN_ID && records.is_empty(),
                        max_concurrency: None,
                        created_at_ms: now,
                        updated_at_ms: now,
                    });
                    outcome.added += 1;
                }
            }
        }
        self.save_resources(plugin_id, resource_type, &records)
            .await?;
        Ok(outcome)
    }

    pub async fn apply_patch(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
        patch: ResourcePatch,
    ) -> Result<()> {
        let _guard = self.resource_writes.lock().await;
        let mut records = self.resources(plugin_id, resource_type).await?;
        let record = records
            .iter_mut()
            .find(|record| record.id == resource_id)
            .ok_or_else(|| Error::RunNotFound(format!("plugin resource {resource_id}")))?;
        if let Some(private_data) = patch.private_data {
            record.private_data = private_data;
        }
        if let Some(state) = patch.state {
            record.state = state.into();
        }
        record.updated_at_ms = now_ms();
        self.save_resources(plugin_id, resource_type, &records)
            .await
    }

    pub async fn update_resource_settings(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
        preferred: Option<bool>,
        concurrency: Option<ResourceConcurrencySetting>,
    ) -> Result<()> {
        let _guard = self.resource_writes.lock().await;
        if let Some(ResourceConcurrencySetting::Custom(limit)) = concurrency {
            if limit == 0 || limit > MAX_RESOURCE_CONCURRENCY {
                return Err(Error::Config(format!(
                    "resource concurrency must be between 1 and {MAX_RESOURCE_CONCURRENCY}"
                )));
            }
        }
        let mut records = self.resources(plugin_id, resource_type).await?;
        if !records.iter().any(|record| record.id == resource_id) {
            return Err(Error::RunNotFound(format!("plugin resource {resource_id}")));
        }
        let now = now_ms();
        for record in &mut records {
            if record.id == resource_id {
                if let Some(pref) = preferred {
                    record.preferred = pref;
                }
                if let Some(setting) = concurrency {
                    record.max_concurrency = match setting {
                        ResourceConcurrencySetting::Inherit => None,
                        ResourceConcurrencySetting::Unlimited => Some(0),
                        ResourceConcurrencySetting::Custom(limit) => Some(limit),
                    };
                }
                record.updated_at_ms = now;
            } else if preferred == Some(true) && record.preferred {
                record.preferred = false;
                record.updated_at_ms = now;
            }
        }
        self.save_resources(plugin_id, resource_type, &records)
            .await
    }

    pub async fn remove_resource(
        &self,
        plugin_id: &str,
        resource_type: &str,
        resource_id: &str,
    ) -> Result<ResourceRecord> {
        let _guard = self.resource_writes.lock().await;
        let mut records = self.resources(plugin_id, resource_type).await?;
        let index = records
            .iter()
            .position(|record| record.id == resource_id)
            .ok_or_else(|| Error::RunNotFound(format!("plugin resource {resource_id}")))?;
        let removed = records.remove(index);
        self.save_resources(plugin_id, resource_type, &records)
            .await?;
        Ok(removed)
    }

    pub async fn models(&self, plugin_id: &str, provider_id: &str) -> Result<Vec<StoredModel>> {
        let value = self.data.read(plugin_id, &model_key(provider_id)).await?;
        if value.is_null() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_value(value)?)
    }

    pub async fn replace_models(
        &self,
        plugin_id: &str,
        provider_id: &str,
        models: &[StoredModel],
    ) -> Result<()> {
        let _guard = self.resource_writes.lock().await;
        let previous = self.models(plugin_id, provider_id).await?;
        let models = models
            .iter()
            .cloned()
            .map(|mut model| {
                if let Some(old) = previous.iter().find(|old| old.id == model.id) {
                    model.enabled = old.enabled;
                    model.pending = old.pending;
                    model.visible_clients.clone_from(&old.visible_clients);
                    model.image_generation = old.image_generation;
                    model.custom_name.clone_from(&old.custom_name);
                } else if !previous.is_empty() {
                    // A later sync must not silently grant a new model to every client.
                    model.pending = true;
                    model.enabled = false;
                }
                model
            })
            .collect::<Vec<_>>();
        self.data
            .update(
                plugin_id,
                &model_key(provider_id),
                &serde_json::to_value(models)?,
            )
            .await
    }

    pub async fn set_model_enabled(
        &self,
        plugin_id: &str,
        provider_id: &str,
        input: &control_api::PluginModelEnabledRequest,
    ) -> Result<()> {
        let _guard = self.resource_writes.lock().await;
        let mut models = self.models(plugin_id, provider_id).await?;
        let model = models
            .iter_mut()
            .find(|model| model.id == input.model_id)
            .ok_or_else(|| Error::RunNotFound(format!("plugin model {}", input.model_id)))?;
        model.enabled = input.enabled;
        model.pending = false;
        if let Some(clients) = &input.visible_clients {
            model.visible_clients = Some(HarnessClient::normalize(clients));
        }
        let image_generation = input.image_generation;
        let display_name = input.display_name.as_deref();
        if let Some(images) = image_generation {
            model.image_generation = images;
        }
        if let Some(name) = display_name {
            let name = name.trim();
            model.custom_name =
                (!name.is_empty() && name != model.display_name).then(|| name.to_owned());
        }
        self.data
            .update(
                plugin_id,
                &model_key(provider_id),
                &serde_json::to_value(models)?,
            )
            .await
    }

    pub async fn plugin_settings(&self, plugin_id: &str) -> Result<PluginSettings> {
        let value = self.data.read(plugin_id, PLUGIN_SETTINGS_KEY).await?;
        if value.is_null() {
            let mut settings = PluginSettings::default();
            if super::agent::Kind::from_id(plugin_id).is_some() {
                settings.enabled_clients.clear();
            }
            return Ok(settings);
        }
        // Client visibility from a provider installation cannot authorize sending tasks.
        let granted = value["codex_delegation"] == true;
        let mut settings: PluginSettings = serde_json::from_value(value)?;
        if plugin_id == super::builtin::CODEX_PLAN_ID && !granted {
            settings.enabled_clients.clear();
        }
        Ok(settings)
    }

    pub async fn update_plugin_settings(
        &self,
        plugin_id: &str,
        patch: PluginSettingsPatch,
    ) -> Result<PluginSettings> {
        let mut settings = self.plugin_settings(plugin_id).await?;
        if let Some(enabled) = patch.enabled {
            settings.enabled = enabled;
        }
        if let Some(show) = patch.cursor_acp {
            if super::agent::Kind::from_id(plugin_id).is_none() {
                return Err(Error::Config(
                    "Cursor agent selection requires a built-in agent".into(),
                ));
            }
            settings.cursor_acp = show;
        }
        if let Some(mut hidden) = patch.hidden_cursor_models {
            let kind = super::agent::Kind::from_id(plugin_id).ok_or_else(|| {
                Error::Config("Cursor model visibility requires a built-in agent".into())
            })?;
            if hidden.iter().any(|id| {
                id.strip_prefix(kind.prefix()).is_none_or(|model| {
                    model.trim().is_empty() || model.chars().any(char::is_control)
                })
            }) {
                return Err(Error::Config("Invalid agent model ID".into()));
            }
            hidden.sort_unstable();
            hidden.dedup();
            settings.hidden_cursor_models = hidden;
        }
        if let Some(clients) = patch.enabled_clients {
            if super::agent::Kind::from_id(plugin_id).is_some()
                && !clients.is_empty()
                && clients != [HarnessClient::Cursor]
            {
                return Err(Error::Config(
                    "Agent delegation is only available in Cursor".into(),
                ));
            }
            settings.enabled_clients = HarnessClient::normalize(&clients);
        }
        if let Some(name) = patch.custom_name {
            let trimmed = name.trim();
            if trimmed.chars().count() > MAX_PLUGIN_CUSTOM_NAME_CHARS {
                return Err(Error::Config(format!(
                    "plugin custom name must be at most {MAX_PLUGIN_CUSTOM_NAME_CHARS} characters"
                )));
            }
            settings.custom_name = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        if let Some(browser) = patch.login_browser {
            let trimmed = browser.trim();
            if trimmed.chars().count() > MAX_PLUGIN_LOGIN_BROWSER_CHARS {
                return Err(Error::Config(format!(
                    "plugin login browser must be at most {MAX_PLUGIN_LOGIN_BROWSER_CHARS} characters"
                )));
            }
            if trimmed.chars().any(char::is_control) {
                return Err(Error::Config(
                    "plugin login browser must not contain control characters".into(),
                ));
            }
            settings.login_browser = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        let mut value = serde_json::to_value(&settings)?;
        if plugin_id == super::builtin::CODEX_PLAN_ID {
            value["codex_delegation"] =
                serde_json::Value::Bool(settings.enabled_clients == [HarnessClient::Cursor]);
        }
        self.data
            .update(plugin_id, PLUGIN_SETTINGS_KEY, &value)
            .await?;
        Ok(settings)
    }

    pub async fn clear(&self, plugin_id: &str) -> Result<()> {
        let _guard = self.resource_writes.lock().await;
        self.data.clear(plugin_id).await
    }

    async fn save_resources(
        &self,
        plugin_id: &str,
        resource_type: &str,
        records: &[ResourceRecord],
    ) -> Result<()> {
        self.data
            .update(
                plugin_id,
                &resource_key(resource_type),
                &serde_json::to_value(records)?,
            )
            .await
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or_default()
}

const PLUGIN_SETTINGS_KEY: &str = "plugin-settings";

fn resource_key(resource_type: &str) -> String {
    format!("resources-{resource_type}")
}

fn model_key(provider_id: &str) -> String {
    format!("models-{provider_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, PluginStateStore) {
        let root = tempfile::tempdir().unwrap();
        let data = PluginDataStore::for_test(root.path().join("data")).unwrap();
        (root, PluginStateStore::new(data))
    }

    #[tokio::test]
    async fn oauth_host_is_stable_across_restarts_and_scoped_to_plugin() {
        let (root, state) = store();
        let first = state.oauth_host_id("dev.first").await.unwrap();
        let reopened =
            PluginStateStore::new(PluginDataStore::for_test(root.path().join("data")).unwrap());
        assert_eq!(first, reopened.oauth_host_id("dev.first").await.unwrap());
        assert_ne!(first, reopened.oauth_host_id("dev.second").await.unwrap());
        assert_eq!(uuid::Uuid::parse_str(&first).unwrap().get_version_num(), 4);
    }

    #[tokio::test]
    async fn upserts_resources_by_key_and_applies_patches() {
        let (_root, store) = store();
        let outcome = store
            .upsert_resources(
                "dev.example",
                "account",
                vec![ResourceDraft {
                    key: "acct-1".into(),
                    private_data: serde_json::json!({"token":"one"}),
                    state: None,
                }],
            )
            .await
            .unwrap();
        assert_eq!(outcome.added, 1);
        let outcome = store
            .upsert_resources(
                "dev.example",
                "account",
                vec![ResourceDraft {
                    key: "acct-1".into(),
                    private_data: serde_json::json!({"token":"two"}),
                    state: None,
                }],
            )
            .await
            .unwrap();
        assert_eq!(outcome.updated, 1);
        let records = store.resources("dev.example", "account").await.unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].private_data["token"], "two");

        store
            .apply_patch(
                "dev.example",
                "account",
                &records[0].id,
                ResourcePatch {
                    private_data: None,
                    state: Some(ResourceStateInput::Cooling {
                        retry_at_ms: Some(200),
                        message: None,
                    }),
                },
            )
            .await
            .unwrap();
        let records = store.resources("dev.example", "account").await.unwrap();
        assert!(!records[0].state.is_ready(100));
        assert!(records[0].state.is_ready(300), "cooling expires over time");
    }

    #[tokio::test]
    async fn replaces_model_catalogs() {
        let (_root, store) = store();
        let model = StoredModel::from_definition(&serde_json::json!({
            "id": "gpt-test",
            "displayName": "GPT Test",
            "capabilities": {"images": true},
            "privateData": {"reasoningEfforts": ["low"]},
        }))
        .unwrap();
        store
            .replace_models("dev.example", "codex", &[model])
            .await
            .unwrap();
        let models = store.models("dev.example", "codex").await.unwrap();
        assert_eq!(models.len(), 1);
        assert!(models[0].images);
        assert!(models[0].enabled && !models[0].pending);
        let mut catalog = models.clone();
        let mut new = models[0].clone();
        new.id = "later".into();
        catalog.push(new);
        for _ in 0..2 {
            store
                .replace_models("dev.example", "codex", &catalog)
                .await
                .unwrap();
            let updated = store.models("dev.example", "codex").await.unwrap();
            assert!(updated[1].pending && !updated[1].enabled);
        }
        assert!(!models[0].image_generation);
        store
            .set_model_enabled(
                "dev.example",
                "codex",
                &control_api::PluginModelEnabledRequest {
                    model_id: "gpt-test".into(),
                    enabled: true,
                    image_generation: Some(true),
                    display_name: Some("Art".into()),
                    visible_clients: Some(vec![HarnessClient::Codex]),
                },
            )
            .await
            .unwrap();
        store
            .replace_models("dev.example", "codex", &models)
            .await
            .unwrap();
        let models = store.models("dev.example", "codex").await.unwrap();
        assert_eq!(models[0].visible_clients, Some(vec![HarnessClient::Codex]));
        assert!(models[0].image_generation);
        assert_eq!(models[0].custom_name.as_deref(), Some("Art"));
        assert_eq!(models[0].private_data["reasoningEfforts"][0], "low");
    }

    #[tokio::test]
    async fn updates_preferred_exclusively_and_persists_concurrency() {
        let (_root, store) = store();
        store
            .upsert_resources(
                "dev.example",
                "account",
                vec![
                    ResourceDraft {
                        key: "acct-1".into(),
                        private_data: serde_json::json!({"token":"one"}),
                        state: None,
                    },
                    ResourceDraft {
                        key: "acct-2".into(),
                        private_data: serde_json::json!({"token":"two"}),
                        state: None,
                    },
                ],
            )
            .await
            .unwrap();
        let records = store.resources("dev.example", "account").await.unwrap();
        let first_id = records[0].id.clone();
        let second_id = records[1].id.clone();

        store
            .update_resource_settings(
                "dev.example",
                "account",
                &first_id,
                Some(true),
                Some(ResourceConcurrencySetting::Custom(4)),
            )
            .await
            .unwrap();
        let records = store.resources("dev.example", "account").await.unwrap();
        assert!(records[0].preferred);
        assert!(!records[1].preferred);
        assert_eq!(records[0].max_concurrency, Some(4));

        // Setting preferred on acct-2 clears acct-1.
        store
            .update_resource_settings(
                "dev.example",
                "account",
                &second_id,
                Some(true),
                Some(ResourceConcurrencySetting::Unlimited),
            )
            .await
            .unwrap();
        let records = store.resources("dev.example", "account").await.unwrap();
        assert!(!records[0].preferred);
        assert!(records[1].preferred);
        assert_eq!(records[1].max_concurrency, Some(0));

        // Inherit resets override back to None.
        store
            .update_resource_settings(
                "dev.example",
                "account",
                &second_id,
                None,
                Some(ResourceConcurrencySetting::Inherit),
            )
            .await
            .unwrap();
        let records = store.resources("dev.example", "account").await.unwrap();
        assert_eq!(records[1].max_concurrency, None);

        // Out-of-range custom concurrency is rejected.
        assert!(store
            .update_resource_settings(
                "dev.example",
                "account",
                &first_id,
                None,
                Some(ResourceConcurrencySetting::Custom(0)),
            )
            .await
            .is_err());
        assert!(store
            .update_resource_settings(
                "dev.example",
                "account",
                &first_id,
                None,
                Some(ResourceConcurrencySetting::Custom(1001)),
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn codex_add_preserves_manual_choice_without_fallback_on_removal() {
        let (_root, store) = store();
        let id = crate::plugin::builtin::CODEX_PLAN_ID;
        let ty = "chatgpt-plan";
        let draft = |key: &str| ResourceDraft {
            key: key.into(),
            private_data: serde_json::json!({}),
            state: None,
        };
        for key in ["first", "second"] {
            store
                .upsert_resources(id, ty, vec![draft(key)])
                .await
                .unwrap();
        }
        let rows = store.resources(id, ty).await.unwrap();
        assert!(rows[0].preferred && !rows[1].preferred);
        store
            .update_resource_settings(id, ty, &rows[1].id, Some(true), None)
            .await
            .unwrap();
        store
            .upsert_resources(id, ty, vec![draft("first"), draft("third")])
            .await
            .unwrap();
        let rows = store.resources(id, ty).await.unwrap();
        assert_eq!(
            rows.iter()
                .filter(|r| r.preferred)
                .map(|r| r.key.as_str())
                .collect::<Vec<_>>(),
            ["second"]
        );
        store.remove_resource(id, ty, &rows[1].id).await.unwrap();
        assert!(store
            .resources(id, ty)
            .await
            .unwrap()
            .iter()
            .all(|r| !r.preferred));
    }

    #[tokio::test]
    async fn codex_provider_visibility_cannot_grant_delegation() {
        let (_root, store) = store();
        let id = crate::plugin::builtin::CODEX_PLAN_ID;
        store
            .data
            .update(
                id,
                PLUGIN_SETTINGS_KEY,
                &serde_json::json!({"enabled_clients":["cursor"]}),
            )
            .await
            .unwrap();
        assert!(store
            .plugin_settings(id)
            .await
            .unwrap()
            .enabled_clients
            .is_empty());
        store
            .update_plugin_settings(
                id,
                PluginSettingsPatch {
                    enabled_clients: Some(vec![HarnessClient::Cursor]),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(
            store.plugin_settings(id).await.unwrap().enabled_clients,
            [HarnessClient::Cursor]
        );
    }

    #[tokio::test]
    async fn agent_visibility_is_persistent_scoped_and_never_grants_access() {
        let (_root, store) = store();
        for kind in crate::plugin::agent::Kind::ALL {
            let id = kind.id();
            let model = format!("{}alpha", kind.prefix());
            let patch = |hidden| PluginSettingsPatch {
                hidden_cursor_models: Some(hidden),
                ..Default::default()
            };
            assert!(store
                .update_plugin_settings("dev.example", patch(vec![]))
                .await
                .is_err());
            assert!(store
                .update_plugin_settings(id, patch(vec!["unscoped".into()]))
                .await
                .is_err());
            store
                .update_plugin_settings(id, patch(vec![model.clone(), model.clone()]))
                .await
                .unwrap();
            let stored = store.plugin_settings(id).await.unwrap();
            assert_eq!(stored.hidden_cursor_models, [model]);
            assert!(!stored.cursor_acp);
            assert!(stored.enabled_clients.is_empty());
            let cleared = store
                .update_plugin_settings(id, patch(Vec::new()))
                .await
                .unwrap();
            assert!(cleared.hidden_cursor_models.is_empty());
        }
    }

    #[tokio::test]
    async fn antigravity_delegation_requires_explicit_cursor_opt_in() {
        let (_root, store) = store();
        let id = crate::plugin::builtin::ANTIGRAVITY_ACP_ID;
        assert!(store
            .plugin_settings(id)
            .await
            .unwrap()
            .enabled_clients
            .is_empty());
        for clients in [vec![HarnessClient::Cursor], vec![]] {
            store
                .update_plugin_settings(
                    id,
                    PluginSettingsPatch {
                        enabled_clients: Some(clients.clone()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                store.plugin_settings(id).await.unwrap().enabled_clients,
                clients
            );
        }
    }

    #[tokio::test]
    async fn updates_plugin_enabled_and_custom_name_settings() {
        let (_root, store) = store();
        let initial = store.plugin_settings("dev.example").await.unwrap();
        assert!(initial.enabled);
        assert_eq!(initial.custom_name, None);
        assert_eq!(initial.login_browser, None);
        assert_eq!(initial.effective_name("Default Plugin"), "Default Plugin");

        let renamed = store
            .update_plugin_settings(
                "dev.example",
                PluginSettingsPatch {
                    custom_name: Some("  My Custom Provider  ".into()),
                    login_browser: Some("  /Applications/Microsoft Edge.app  ".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(renamed.enabled);
        assert_eq!(renamed.custom_name.as_deref(), Some("My Custom Provider"));
        assert_eq!(
            renamed.login_browser.as_deref(),
            Some("/Applications/Microsoft Edge.app")
        );
        assert_eq!(
            renamed.effective_name("Default Plugin"),
            "My Custom Provider"
        );

        // Toggling the master switch preserves the custom name and login browser.
        let disabled = store
            .update_plugin_settings(
                "dev.example",
                PluginSettingsPatch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(!disabled.enabled);
        assert_eq!(disabled.custom_name.as_deref(), Some("My Custom Provider"));
        assert_eq!(
            disabled.login_browser.as_deref(),
            Some("/Applications/Microsoft Edge.app")
        );

        // Clearing custom name and login browser with blank strings restores defaults.
        let cleared = store
            .update_plugin_settings(
                "dev.example",
                PluginSettingsPatch {
                    custom_name: Some("   ".into()),
                    login_browser: Some("  ".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(!cleared.enabled);
        assert_eq!(cleared.custom_name, None);
        assert_eq!(cleared.login_browser, None);
        assert_eq!(cleared.effective_name("Default Plugin"), "Default Plugin");

        // Overlong custom name or control characters in browser path are rejected.
        assert!(store
            .update_plugin_settings(
                "dev.example",
                PluginSettingsPatch {
                    custom_name: Some("x".repeat(81)),
                    ..Default::default()
                },
            )
            .await
            .is_err());
        assert!(store
            .update_plugin_settings(
                "dev.example",
                PluginSettingsPatch {
                    login_browser: Some("/bin/chrome\n--bad".into()),
                    ..Default::default()
                },
            )
            .await
            .is_err());
    }
}
