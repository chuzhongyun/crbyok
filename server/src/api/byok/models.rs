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
