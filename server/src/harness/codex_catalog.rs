//! Renders CR BYOK configured models into Codex's `model_catalog_json` schema (`crbyok-models.json`).
use std::{collections::HashMap, fs, path::Path};

use serde::Serialize;
use serde_json::Value;

use crate::api::byok::ListedModel;

const FALLBACK_BASE_INSTRUCTIONS: &str = "\
You are Codex, an agentic coding assistant. Collaborate directly with the user in their workspace, \
inspect files before editing, use available tools accurately, keep changes minimal and verified, \
and communicate concisely.";

const DEFAULT_CONTEXT_WINDOW: u64 = 200_000;
const EFFECTIVE_CONTEXT_WINDOW_PERCENT: u64 = 95;
const DEFAULT_REASONING_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

#[derive(Serialize)]
struct CodexCatalogFile {
    models: Vec<CodexCatalogEntry>,
}

#[derive(Serialize)]
struct CodexReasoningLevel {
    effort: String,
    description: String,
}

#[derive(Serialize)]
struct CodexTruncationPolicy {
    mode: &'static str,
    limit: u64,
}

#[derive(Serialize)]
struct CodexCatalogEntry {
    slug: String,
    display_name: String,
    description: String,
    base_instructions: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_messages: Option<Value>,
    default_reasoning_level: Option<String>,
    supported_reasoning_levels: Vec<CodexReasoningLevel>,
    shell_type: &'static str,
    visibility: &'static str,
    supported_in_api: bool,
    priority: usize,
    support_verbosity: bool,
    default_verbosity: Option<String>,
    apply_patch_tool_type: &'static str,
    truncation_policy: CodexTruncationPolicy,
    experimental_supported_tools: Vec<String>,
    input_modalities: Vec<&'static str>,
    context_window: u64,
    effective_context_window_percent: u64,
    service_tiers: Vec<Value>,
    supports_search_tool: bool,
    supports_parallel_tool_calls: bool,
    supports_reasoning_summaries: bool,
}

struct CachedOfficialModel {
    base_instructions: String,
    model_messages: Option<Value>,
    context_window: Option<u64>,
    reasoning_levels: Vec<String>,
    default_reasoning_level: Option<String>,
}

/// Renders all visible CR BYOK models into Codex's `model_catalog_json` JSON string
/// alongside the deduplicated reasoning effort levels referenced by the catalog.
///
/// The preferred default model (if set) is ranked first (`priority = 1`) so Codex
/// Desktop and CLI surface it at the top of the model picker.
pub(crate) fn render_catalog_json(
    models: &[ListedModel],
    default_public_id: Option<&str>,
    preferred_effort: Option<&str>,
    models_cache_path: Option<&Path>,
) -> crate::Result<(String, Vec<String>)> {
    let official_cache = models_cache_path
        .map(load_official_cache)
        .unwrap_or_default();

    let mut ordered: Vec<&ListedModel> = models
        .iter()
        .filter(|model| {
            model.visible_for(control_api::HarnessClient::Codex)
                || default_public_id == Some(model.public_id.as_str())
        })
        .collect();
    if let Some(default_id) = default_public_id {
        if let Some(pos) = ordered
            .iter()
            .position(|model| model.public_id == default_id)
        {
            let primary = ordered.remove(pos);
            ordered.insert(0, primary);
        }
    }

    let entries: Vec<CodexCatalogEntry> = ordered
        .into_iter()
        .enumerate()
        .map(|(idx, model)| {
            build_entry(
                model,
                idx + 1,
                preferred_effort,
                lookup_official(&official_cache, &model.raw_model_id),
            )
        })
        .collect();

    let mut efforts = Vec::new();
    for entry in &entries {
        for level in &entry.supported_reasoning_levels {
            if !efforts.iter().any(|existing| existing == &level.effort) {
                efforts.push(level.effort.clone());
            }
        }
    }

    let mut json = serde_json::to_string_pretty(&CodexCatalogFile { models: entries })?;
    json.push('\n');
    Ok((json, efforts))
}

fn build_entry(
    model: &ListedModel,
    priority: usize,
    preferred_effort: Option<&str>,
    official: Option<&CachedOfficialModel>,
) -> CodexCatalogEntry {
    let base_instructions = official
        .map(|entry| entry.base_instructions.clone())
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| FALLBACK_BASE_INSTRUCTIONS.to_owned());
    let model_messages = official.and_then(|entry| entry.model_messages.clone());

    let levels: Vec<String> = if !model.reasoning_levels.is_empty() {
        model.reasoning_levels.clone()
    } else if let Some(official_levels) =
        official.filter(|entry| !entry.reasoning_levels.is_empty())
    {
        official_levels.reasoning_levels.clone()
    } else {
        DEFAULT_REASONING_LEVELS
            .iter()
            .map(|level| (*level).to_owned())
            .collect()
    };

    let default_reasoning_level = preferred_effort
        .filter(|effort| levels.iter().any(|item| item == effort))
        .map(str::to_owned)
        .or_else(|| {
            official
                .and_then(|entry| entry.default_reasoning_level.clone())
                .filter(|effort| levels.iter().any(|item| item == effort))
        })
        .or_else(|| {
            ["medium", "high"]
                .into_iter()
                .find(|candidate| levels.iter().any(|item| item == candidate))
                .map(str::to_owned)
        })
        .or_else(|| levels.first().cloned());

    let supported_reasoning_levels = levels
        .into_iter()
        .map(|effort| CodexReasoningLevel {
            effort,
            description: String::new(),
        })
        .collect();

    let display_name = if model.group_label.is_empty()
        || model
            .display_name
            .to_ascii_lowercase()
            .contains(&model.group_label.to_ascii_lowercase())
    {
        model.display_name.clone()
    } else {
        format!("{} ({})", model.display_name, model.group_label)
    };

    let mut input_modalities = vec!["text"];
    if model.images {
        input_modalities.push("image");
    }

    let context_window = model
        .context_window_tokens
        .or_else(|| official.and_then(|entry| entry.context_window))
        .unwrap_or(DEFAULT_CONTEXT_WINDOW);

    CodexCatalogEntry {
        slug: model.public_id.clone(),
        display_name,
        description: format!("{} via CR BYOK", model.display_name),
        base_instructions,
        model_messages,
        default_reasoning_level,
        supported_reasoning_levels,
        shell_type: "unified_exec",
        visibility: "list",
        supported_in_api: true,
        priority,
        support_verbosity: false,
        default_verbosity: None,
        apply_patch_tool_type: "freeform",
        truncation_policy: CodexTruncationPolicy {
            mode: "tokens",
            limit: 10_000,
        },
        experimental_supported_tools: Vec::new(),
        input_modalities,
        context_window,
        effective_context_window_percent: EFFECTIVE_CONTEXT_WINDOW_PERCENT,
        service_tiers: Vec::new(),
        supports_search_tool: false,
        supports_parallel_tool_calls: true,
        supports_reasoning_summaries: true,
    }
}

fn load_official_cache(path: &Path) -> HashMap<String, CachedOfficialModel> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return HashMap::new();
    };
    let Some(models) = parsed.get("models").and_then(Value::as_array) else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for item in models {
        let Some(slug) = item
            .get("slug")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|slug| !slug.is_empty())
        else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if description.ends_with("via CR BYOK") || description.ends_with("via magpie") {
            continue;
        }
        let model_messages = item.get("model_messages").cloned().filter(Value::is_object);
        let base_instructions = item
            .get("base_instructions")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .or_else(|| {
                model_messages
                    .as_ref()
                    .and_then(|msgs| msgs.get("instructions_template"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
            })
            .unwrap_or_default()
            .to_owned();
        if base_instructions.is_empty() {
            continue;
        }
        let context_window = item.get("context_window").and_then(Value::as_u64);
        let default_reasoning_level = item
            .get("default_reasoning_level")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let reasoning_levels = item
            .get("supported_reasoning_levels")
            .and_then(Value::as_array)
            .map(|levels| {
                levels
                    .iter()
                    .filter_map(|lvl| lvl.get("effort").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        map.insert(
            slug.to_ascii_lowercase(),
            CachedOfficialModel {
                base_instructions,
                model_messages,
                context_window,
                reasoning_levels,
                default_reasoning_level,
            },
        );
    }
    map
}

fn lookup_official<'a>(
    cache: &'a HashMap<String, CachedOfficialModel>,
    raw_model_id: &str,
) -> Option<&'a CachedOfficialModel> {
    let tail = raw_model_id
        .rsplit('/')
        .next()
        .unwrap_or(raw_model_id)
        .to_ascii_lowercase();
    let mut best: Option<(&str, &CachedOfficialModel)> = None;
    for (slug, entry) in cache {
        if tail.starts_with(slug.as_str())
            && best.is_none_or(|(best_slug, _)| slug.len() > best_slug.len())
        {
            best = Some((slug.as_str(), entry));
        }
    }
    best.map(|(_, entry)| entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_codex_catalog_with_primary_first_and_official_cache_inheritance() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("models_cache.json");
        fs::write(
            &cache,
            r#"{
              "models": [
                {
                  "slug": "gpt-5.4",
                  "base_instructions": "Official GPT-5.4 instructions",
                  "context_window": 272000,
                  "default_reasoning_level": "medium",
                  "supported_reasoning_levels": [{"effort": "low"}, {"effort": "medium"}, {"effort": "high"}]
                }
              ]
            }"#,
        )
        .unwrap();

        let models = vec![
            ListedModel {
                public_id: "Anthropic/claude-sonnet-4-5".into(),
                internal_id: "m1".into(),
                raw_model_id: "claude-sonnet-4-5".into(),
                display_name: "Claude Sonnet 4.5".into(),
                group_label: "Anthropic".into(),
                visible_clients: control_api::HarnessClient::all(),
                context_window_tokens: Some(200_000),
                reasoning_levels: vec![],
                images: true,
            },
            ListedModel {
                public_id: "OpenAI/gpt-5.4".into(),
                internal_id: "m2".into(),
                raw_model_id: "gpt-5.4".into(),
                display_name: "GPT-5.4".into(),
                group_label: "OpenAI".into(),
                visible_clients: control_api::HarnessClient::all(),
                context_window_tokens: None,
                reasoning_levels: vec![],
                images: true,
            },
        ];

        let (rendered, efforts) =
            render_catalog_json(&models, Some("OpenAI/gpt-5.4"), Some("high"), Some(&cache))
                .unwrap();
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        let items = parsed["models"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert!(efforts.iter().any(|level| level == "max"));
        assert_eq!(items[0]["slug"], "OpenAI/gpt-5.4");
        assert_eq!(items[0]["priority"], 1);
        assert_eq!(
            items[0]["base_instructions"],
            "Official GPT-5.4 instructions"
        );
        assert_eq!(items[0]["context_window"], 272_000);
        assert_eq!(items[0]["default_reasoning_level"], "high");
        assert_eq!(items[1]["slug"], "Anthropic/claude-sonnet-4-5");
        assert_eq!(items[1]["priority"], 2);
        assert!(!items[1]["base_instructions"].as_str().unwrap().is_empty());
        assert_eq!(items[1]["supports_parallel_tool_calls"], true);
        assert_eq!(items[1]["supports_reasoning_summaries"], true);
    }

    #[test]
    fn codex_catalog_filters_out_non_codex_models_unless_selected_as_default() {
        let models = vec![
            ListedModel {
                public_id: "ClaudeOnly/claude-opus-4-6".into(),
                internal_id: "m1".into(),
                raw_model_id: "claude-opus-4-6".into(),
                display_name: "Claude Opus".into(),
                group_label: "ClaudeOnly".into(),
                visible_clients: vec![control_api::HarnessClient::ClaudeCode],
                context_window_tokens: Some(200_000),
                reasoning_levels: vec![],
                images: true,
            },
            ListedModel {
                public_id: "OpenAI/gpt-5.4".into(),
                internal_id: "m2".into(),
                raw_model_id: "gpt-5.4".into(),
                display_name: "GPT-5.4".into(),
                group_label: "OpenAI".into(),
                visible_clients: vec![control_api::HarnessClient::Codex],
                context_window_tokens: Some(272_000),
                reasoning_levels: vec!["medium".into(), "max".into()],
                images: true,
            },
        ];

        let (rendered, _) = render_catalog_json(&models, None, None, None).unwrap();
        let parsed: Value = serde_json::from_str(&rendered).unwrap();
        let items = parsed["models"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["slug"], "OpenAI/gpt-5.4");
    }
}
