use std::collections::{HashMap, HashSet};

use control_api::HarnessClient;
use serde_json::{json, Value};

use crate::{plugin::PluginRegistry, storage::Store, Result};

#[derive(Clone)]
pub(crate) struct ListedModel {
    pub(crate) public_id: String,
    pub(crate) internal_id: String,
    pub(crate) raw_model_id: String,
    pub(crate) display_name: String,
    pub(crate) group_label: String,
    pub(crate) visible_clients: Vec<HarnessClient>,
    pub(crate) context_window_tokens: Option<u64>,
    pub(crate) reasoning_levels: Vec<String>,
    pub(crate) images: bool,
}

impl ListedModel {
    pub(crate) fn visible_for(&self, client: HarnessClient) -> bool {
        self.visible_clients.contains(&client)
    }
}

pub(crate) async fn list_for(
    store: &Store,
    plugins: &PluginRegistry,
    entry: control_api::RouteEntry,
) -> Result<Vec<ListedModel>> {
    collect_for(store, plugins, entry, true).await
}
pub(super) async fn collect_for(
    store: &Store,
    plugins: &PluginRegistry,
    entry: control_api::RouteEntry,
    listing: bool,
) -> Result<Vec<ListedModel>> {
    use crate::provider::routing::{group_window, Catalog};
    let mut models = list(store, plugins).await?;
    let client = match entry {
        control_api::RouteEntry::Cursor | control_api::RouteEntry::GrokCli => {
            Some(HarnessClient::Cursor)
        }
        control_api::RouteEntry::Codex => Some(HarnessClient::Codex),
        control_api::RouteEntry::ClaudeCode => Some(HarnessClient::ClaudeCode),
        control_api::RouteEntry::ClaudeDesktop => Some(HarnessClient::ClaudeDesktop),
        control_api::RouteEntry::ExternalApi => {
            models.retain(|model| crate::plugin::allowed_for_external_api(&model.internal_id));
            None
        }
    };
    let mut shown = HashSet::new();
    if let Some(client) = client {
        models.retain(|model| model.visible_for(client));
        if listing {
            let mut hidden = HashSet::new();
            for r in store
                .model_display()
                .await?
                .items
                .into_iter()
                .filter(|r| r.client == client)
            {
                if r.shown {
                    shown.insert(r.model_id);
                } else {
                    hidden.insert(r.model_id);
                }
            }
            models.retain(|m| !hidden.contains(&m.internal_id));
        }
    }
    let groups = store.routing_groups().await?;
    if !groups.is_empty() {
        let catalog = Catalog::load(store, Some(plugins), &groups).await?;
        for g in groups {
            let ms = catalog.published(&g, &entry);
            let public_id = format!("group/{}", g.slug);
            if ms.is_empty()
                || models
                    .iter()
                    .any(|m| m.public_id.eq_ignore_ascii_case(&public_id))
            {
                continue;
            }
            if listing && g.policy.hide_members {
                models.retain(|m| {
                    shown.contains(&m.internal_id)
                        || !ms.iter().any(|target| target.id == m.internal_id)
                });
            }
            models.push(ListedModel {
                internal_id: g.id.clone(),
                public_id: public_id.clone(),
                raw_model_id: public_id,
                display_name: g.name.clone(),
                group_label: "Routing groups".into(),
                visible_clients: HarnessClient::ALL.to_vec(),
                context_window_tokens: group_window(&g, &ms, false),
                reasoning_levels: catalog.levels(&g, &ms),
                images: ms.iter().all(|m| m.images),
            });
        }
    }
    Ok(models)
}
pub(crate) async fn list(store: &Store, plugins: &PluginRegistry) -> Result<Vec<ListedModel>> {
    let mut models = Vec::new();
    let mut ids = HashSet::new();
    let provider_levels: HashMap<String, Vec<String>> = store
        .providers()
        .await
        .unwrap_or_default()
        .into_iter()
        .flat_map(|provider| provider.models)
        .filter(|model| !model.supported_reasoning_levels.is_empty())
        .map(|model| (model.id, model.supported_reasoning_levels))
        .collect();
    let mut configured = store.models().await?;
    configured.sort_by(|left, right| {
        left.sort_order
            .cmp(&right.sort_order)
            .then_with(|| left.display_name.cmp(&right.display_name))
            .then_with(|| left.id.cmp(&right.id))
    });
    for model in configured {
        let group = model
            .group_name
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                url::Url::parse(&model.base_url)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_owned))
                    .unwrap_or_else(|| model.base_url.clone())
            });
        let public_id = format!("{group}/{}", model.model_id);
        if ids.insert(public_id.clone()) {
            let mut reasoning_levels = provider_levels.get(&model.id).cloned().unwrap_or_default();
            let configured_effort = model
                .reasoning_effort
                .as_deref()
                .or(model.anthropic_thinking_effort.as_deref())
                .map(str::trim)
                .filter(|value| !value.is_empty());
            if reasoning_levels.is_empty() {
                if let Some(effort) = configured_effort {
                    for level in ["low", "medium", "high", "xhigh", "max"] {
                        reasoning_levels.push(level.to_owned());
                    }
                    if !reasoning_levels
                        .iter()
                        .any(|item| item.eq_ignore_ascii_case(effort))
                    {
                        reasoning_levels.push(effort.to_owned());
                    }
                }
            } else if let Some(effort) = configured_effort {
                if !reasoning_levels
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(effort))
                {
                    reasoning_levels.push(effort.to_owned());
                }
            }
            models.push(ListedModel {
                public_id,
                internal_id: model.id,
                raw_model_id: model.model_id,
                display_name: model.display_name,
                group_label: group,
                visible_clients: model.visible_clients,
                context_window_tokens: model.context_window_tokens,
                reasoning_levels,
                images: true,
            });
        }
    }
    for model in plugins.configured_models().await {
        let public_id = format!(
            "plugin:{}:{}/{}",
            model.plugin_id, model.provider_id, model.model_id
        );
        if ids.insert(public_id.clone()) {
            models.push(ListedModel {
                public_id,
                internal_id: model.id,
                raw_model_id: model.model_id,
                display_name: model.display_name,
                group_label: model.plugin_name,
                visible_clients: model.visible_clients,
                context_window_tokens: None,
                reasoning_levels: Vec::new(),
                images: model.images,
            });
        }
    }
    Ok(models)
}

pub(super) fn response(models: &[ListedModel]) -> Value {
    json!({"object":"list","data":models.iter().map(|model| json!({
        "id":model.public_id,"object":"model","created":0,"owned_by":"crbyok",
        "name":model.display_name
    })).collect::<Vec<_>>()})
}
