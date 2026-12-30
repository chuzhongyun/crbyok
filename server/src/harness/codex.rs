//! Lossless, reversible TOML configuration and `model_catalog_json` management for Codex CLI and Codex App (`~/.codex/config.toml`).
use std::{
    env,
    path::{Path, PathBuf},
};

use control_api::HarnessConfigState;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use toml_edit::{value, Array, DocumentMut, InlineTable, Item, Table, Value as TomlValue};

use crate::{Error, Result};

use super::journal::{
    atomic_write_text, journal_path, read_journal, read_optional_text, remove_if_exists,
    write_journal,
};

pub(crate) const CODEX_PROVIDER_KEY: &str = "crbyok";
pub(crate) const CODEX_TOKEN_HEADER: &str = "x-crbyok-harness-token";
const CODEX_CATALOG_FILENAME: &str = "crbyok-models.json";
const CODEX_JOURNAL_NAME: &str = "codex";

/// Reasoning effort levels recognized by Codex Desktop App's
/// `[desktop] enabled-reasoning-efforts` setting, in canonical order.
const CODEX_APP_KNOWN_EFFORTS: [&str; 9] = [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];

/// Levels Codex Desktop App enables by default when `enabled-reasoning-efforts`
/// is unset (note that `"max"`, `"minimal"`, and `"none"` are hidden unless listed).
const CODEX_APP_DEFAULT_EFFORTS: [&str; 6] =
    ["low", "medium", "high", "xhigh", "ultra", "persistent"];

static CODEX_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub(crate) struct CodexApplySpec {
    pub(crate) base_url: String,
    pub(crate) token: String,
    pub(crate) model: Option<String>,
    pub(crate) reasoning_effort: Option<String>,
    pub(crate) catalog_json: Option<String>,
    pub(crate) catalog_efforts: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CodexInspection {
    pub(crate) state: HarnessConfigState,
    pub(crate) conflict_detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CodexJournal {
    file_existed: bool,
    original_text: Option<String>,
    before_model_provider: Option<String>,
    before_model: Option<String>,
    before_reasoning_effort: Option<String>,
    #[serde(default)]
    before_model_catalog_json: Option<String>,
    #[serde(default)]
    before_desktop_table_existed: bool,
    #[serde(default)]
    before_desktop_enabled_efforts: Option<Vec<String>>,
    before_provider_table_toml: Option<String>,
    applied_base_url: String,
    applied_model: Option<String>,
    applied_reasoning_effort: Option<String>,
    #[serde(default)]
    applied_model_catalog_json: Option<String>,
    #[serde(default)]
    applied_desktop_enabled_efforts: Option<Vec<String>>,
}

pub(crate) fn codex_home_dir() -> Result<PathBuf> {
    if let Some(codex_home) = env::var_os("CODEX_HOME") {
        let dir = PathBuf::from(codex_home);
        if !dir.as_os_str().is_empty() {
            return Ok(dir);
        }
    }
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    Ok(home.join(".codex"))
}

pub(crate) fn config_path() -> Result<PathBuf> {
    Ok(codex_home_dir()?.join("config.toml"))
}

pub(crate) fn catalog_path() -> Result<PathBuf> {
    Ok(codex_home_dir()?.join(CODEX_CATALOG_FILENAME))
}

pub(crate) fn models_cache_path() -> Result<PathBuf> {
    Ok(codex_home_dir()?.join("models_cache.json"))
}

fn catalog_config_ref(catalog: &Path) -> String {
    if cfg!(windows) {
        catalog
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(CODEX_CATALOG_FILENAME)
            .to_owned()
    } else {
        catalog.display().to_string()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalCodexModelConfig {
    pub(crate) model: Option<String>,
    pub(crate) reasoning_effort: Option<String>,
}

/// Reads the active default model and reasoning effort from local `$CODEX_HOME/config.toml`.
pub(crate) fn read_local_default_model() -> Result<LocalCodexModelConfig> {
    let _guard = CODEX_LOCK.lock();
    read_local_default_model_from(&config_path()?)
}

fn read_local_default_model_from(config: &Path) -> Result<LocalCodexModelConfig> {
    let Some(raw) = read_optional_text(config)? else {
        return Ok(LocalCodexModelConfig::default());
    };
    let Ok(doc) = raw.parse::<DocumentMut>() else {
        return Ok(LocalCodexModelConfig::default());
    };
    let model = doc
        .get("model")
        .and_then(Item::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let reasoning_effort = doc
        .get("model_reasoning_effort")
        .and_then(Item::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok(LocalCodexModelConfig {
        model,
        reasoning_effort,
    })
}

pub(crate) fn inspect(expected_base_url: &str) -> Result<CodexInspection> {
    let _guard = CODEX_LOCK.lock();
    inspect_paths(
        &config_path()?,
        &catalog_path()?,
        &journal_path(CODEX_JOURNAL_NAME)?,
        expected_base_url,
    )
}

pub(crate) fn apply(spec: &CodexApplySpec) -> Result<()> {
    let _guard = CODEX_LOCK.lock();
    apply_paths(
        &config_path()?,
        &catalog_path()?,
        &journal_path(CODEX_JOURNAL_NAME)?,
        spec,
    )
}

pub(crate) fn restore(token: Option<&str>) -> Result<()> {
    let _guard = CODEX_LOCK.lock();
    restore_paths(
        &config_path()?,
        &catalog_path()?,
        &journal_path(CODEX_JOURNAL_NAME)?,
        token,
    )
}

fn inspect_paths(
    config: &Path,
    catalog: &Path,
    journal_file: &Path,
    expected_base_url: &str,
) -> Result<CodexInspection> {
    let journal: Option<CodexJournal> = read_journal(journal_file)?;
    let raw = read_optional_text(config)?;
    let Some(raw) = raw else {
        return Ok(CodexInspection {
            state: HarnessConfigState::NotTakenOver,
            conflict_detail: None,
        });
    };
    let doc = match raw.parse::<DocumentMut>() {
        Ok(doc) => doc,
        Err(error) => {
            return Ok(CodexInspection {
                state: if journal.is_some() {
                    HarnessConfigState::Conflict
                } else {
                    HarnessConfigState::NotTakenOver
                },
                conflict_detail: journal
                    .is_some()
                    .then(|| format!("config.toml syntax error: {error}")),
            });
        }
    };
    let active_provider = doc.get("model_provider").and_then(Item::as_str);
    let provider_table = doc
        .get("model_providers")
        .and_then(Item::as_table)
        .and_then(|table| table.get(CODEX_PROVIDER_KEY))
        .and_then(Item::as_table);

    match (active_provider, provider_table) {
        (Some(CODEX_PROVIDER_KEY), Some(table)) => {
            let current_url = table.get("base_url").and_then(Item::as_str).unwrap_or("");
            if current_url == expected_base_url {
                let catalog_ref = doc.get("model_catalog_json").and_then(Item::as_str);
                let expected_ref = catalog_config_ref(catalog);
                if catalog_ref != Some(expected_ref.as_str()) || !catalog.is_file() {
                    return Ok(CodexInspection {
                        state: HarnessConfigState::CatalogMissing,
                        conflict_detail: Some(
                            "Codex model_catalog_json is missing or outdated; re-sync to populate CR BYOK models"
                                .into(),
                        ),
                    });
                }
                Ok(CodexInspection {
                    state: HarnessConfigState::Applied,
                    conflict_detail: None,
                })
            } else if current_url.contains("/harness/codex/v1")
                && current_url.starts_with("http://127.0.0.1:")
            {
                Ok(CodexInspection {
                    state: HarnessConfigState::PortMismatch,
                    conflict_detail: Some(format!(
                        "Codex base_url points to {current_url}, expected {expected_base_url}"
                    )),
                })
            } else {
                Ok(CodexInspection {
                    state: HarnessConfigState::Conflict,
                    conflict_detail: Some(format!(
                        "model_providers.crbyok.base_url was modified externally ({current_url})"
                    )),
                })
            }
        }
        (other, _) if journal.is_some() => Ok(CodexInspection {
            state: HarnessConfigState::Conflict,
            conflict_detail: Some(format!(
                "model_provider in config.toml was changed externally to {}",
                other.unwrap_or("<unset>")
            )),
        }),
        _ => Ok(CodexInspection {
            state: HarnessConfigState::NotTakenOver,
            conflict_detail: None,
        }),
    }
}

pub(super) fn refresh(spec: &CodexApplySpec, startup: bool) -> Result<()> {
    let _guard = CODEX_LOCK.lock();
    refresh_paths(
        &config_path()?,
        &catalog_path()?,
        &journal_path(CODEX_JOURNAL_NAME)?,
        spec,
        startup,
    )
}

fn refresh_paths(
    config: &Path,
    catalog: &Path,
    journal_file: &Path,
    spec: &CodexApplySpec,
    startup: bool,
) -> Result<()> {
    let conflict = || Error::Config("Codex configuration changed outside CR BYOK".into());
    let mut journal = read_journal::<CodexJournal>(journal_file)?.ok_or_else(conflict)?;
    let raw = read_optional_text(config)?.ok_or_else(conflict)?;
    let mut doc = raw.parse::<DocumentMut>().map_err(|_| conflict())?;
    if doc.get("model_provider").and_then(Item::as_str) != Some(CODEX_PROVIDER_KEY) {
        return Err(conflict());
    }
    let provider = doc
        .get("model_providers")
        .and_then(|v| v.get(CODEX_PROVIDER_KEY))
        .ok_or_else(conflict)?;
    let base = provider
        .get("base_url")
        .and_then(Item::as_str)
        .ok_or_else(conflict)?;
    if base != journal.applied_base_url
        || provider
            .get("experimental_bearer_token")
            .and_then(Item::as_str)
            != Some(&spec.token)
    {
        return Err(conflict());
    }
    if startup && base != spec.base_url {
        doc["model_providers"][CODEX_PROVIDER_KEY]["base_url"] = value(&spec.base_url);
        journal.applied_base_url = spec.base_url.clone();
    }
    let expected = catalog_config_ref(catalog);
    if let Some(current) = doc.get("model_catalog_json") {
        if current.as_str() != Some(&expected) {
            return Err(conflict());
        }
    } else {
        doc["model_catalog_json"] = value(&expected);
        journal.applied_model_catalog_json = Some(expected);
    }
    if let Some(json) = &spec.catalog_json {
        atomic_write_text(catalog, json)?;
    }
    if doc.to_string() != raw {
        atomic_write_text(config, &doc.to_string())?;
    }
    write_journal(journal_file, &journal)
}

fn apply_paths(
    config: &Path,
    catalog: &Path,
    journal_file: &Path,
    spec: &CodexApplySpec,
) -> Result<()> {
    let applied_catalog_ref = if spec.catalog_json.is_some() {
        Some(catalog_config_ref(catalog))
    } else {
        None
    };

    let current_text = read_optional_text(config)?;
    let mut doc = match current_text.as_deref() {
        Some(text) if !text.trim().is_empty() => text.parse::<DocumentMut>().map_err(|error| {
            Error::Config(format!("failed to parse {}: {error}", config.display()))
        })?,
        _ => DocumentMut::new(),
    };

    let current_desktop_table_existed = doc.get("desktop").is_some();
    let current_desktop_efforts = read_desktop_enabled_efforts(&doc);
    let desired_desktop_efforts = compute_desktop_enabled_efforts(
        current_desktop_efforts.as_deref(),
        &spec.catalog_efforts,
        spec.reasoning_effort.as_deref(),
    );

    let existing_journal: Option<CodexJournal> = read_journal(journal_file)?;
    let journal = match existing_journal {
        Some(mut prev) => {
            if prev.applied_desktop_enabled_efforts.is_none() {
                prev.before_desktop_table_existed = current_desktop_table_existed;
                prev.before_desktop_enabled_efforts = current_desktop_efforts.clone();
            }
            prev.applied_base_url = spec.base_url.clone();
            prev.applied_model = spec.model.clone();
            prev.applied_reasoning_effort = spec.reasoning_effort.clone();
            prev.applied_model_catalog_json = applied_catalog_ref.clone();
            if desired_desktop_efforts.is_some() {
                prev.applied_desktop_enabled_efforts = desired_desktop_efforts.clone();
            }
            prev
        }
        None => {
            let before_provider_table_toml = doc
                .get("model_providers")
                .and_then(Item::as_table)
                .and_then(|table| table.get(CODEX_PROVIDER_KEY))
                .map(|item| item.to_string());
            CodexJournal {
                file_existed: current_text.is_some(),
                original_text: current_text.clone(),
                before_model_provider: doc
                    .get("model_provider")
                    .and_then(Item::as_str)
                    .map(str::to_owned),
                before_model: doc.get("model").and_then(Item::as_str).map(str::to_owned),
                before_reasoning_effort: doc
                    .get("model_reasoning_effort")
                    .and_then(Item::as_str)
                    .map(str::to_owned),
                before_model_catalog_json: doc
                    .get("model_catalog_json")
                    .and_then(Item::as_str)
                    .map(str::to_owned),
                before_desktop_table_existed: current_desktop_table_existed,
                before_desktop_enabled_efforts: current_desktop_efforts,
                before_provider_table_toml,
                applied_base_url: spec.base_url.clone(),
                applied_model: spec.model.clone(),
                applied_reasoning_effort: spec.reasoning_effort.clone(),
                applied_model_catalog_json: applied_catalog_ref.clone(),
                applied_desktop_enabled_efforts: desired_desktop_efforts.clone(),
            }
        }
    };

    doc["model_provider"] = value(CODEX_PROVIDER_KEY);
    if let Some(model) = &spec.model {
        doc["model"] = value(model.as_str());
    } else if let Some(original_model) = &journal.before_model {
        doc["model"] = value(original_model.as_str());
    } else {
        doc.remove("model");
    }

    if let Some(effort) = &spec.reasoning_effort {
        doc["model_reasoning_effort"] = value(effort.as_str());
    } else if let Some(original_effort) = &journal.before_reasoning_effort {
        doc["model_reasoning_effort"] = value(original_effort.as_str());
    } else {
        doc.remove("model_reasoning_effort");
    }

    if let Some(catalog_ref) = &applied_catalog_ref {
        doc["model_catalog_json"] = value(catalog_ref.as_str());
    } else if let Some(original_catalog) = &journal.before_model_catalog_json {
        doc["model_catalog_json"] = value(original_catalog.as_str());
    } else {
        doc.remove("model_catalog_json");
    }

    if let Some(efforts) = &desired_desktop_efforts {
        write_desktop_enabled_efforts(&mut doc, efforts);
    }

    if !doc.contains_key("model_providers") {
        let mut providers = Table::new();
        providers.set_implicit(true);
        doc["model_providers"] = Item::Table(providers);
    }
    let providers_table = doc["model_providers"]
        .as_table_mut()
        .ok_or_else(|| Error::Config("model_providers in config.toml is not a table".into()))?;
    let mut crbyok = Table::new();
    crbyok["name"] = value("CR BYOK");
    crbyok["base_url"] = value(spec.base_url.as_str());
    crbyok["wire_api"] = value("responses");
    crbyok["requires_openai_auth"] = value(false);
    crbyok["experimental_bearer_token"] = value(spec.token.as_str());
    let mut headers = InlineTable::new();
    headers.insert(CODEX_TOKEN_HEADER, TomlValue::from(spec.token.as_str()));
    crbyok["http_headers"] = Item::Value(TomlValue::InlineTable(headers));
    providers_table.insert(CODEX_PROVIDER_KEY, Item::Table(crbyok));

    if let Some(json) = &spec.catalog_json {
        atomic_write_text(catalog, json)?;
    }
    write_journal(journal_file, &journal)?;
    let rendered = doc.to_string();
    atomic_write_text(config, &rendered)?;
    Ok(())
}

fn restore_paths(
    config: &Path,
    catalog: &Path,
    journal_file: &Path,
    token: Option<&str>,
) -> Result<()> {
    let Some(journal) = read_journal::<CodexJournal>(journal_file)? else {
        return Ok(());
    };
    let Some(current_text) = read_optional_text(config)? else {
        remove_if_exists(catalog)?;
        remove_if_exists(journal_file)?;
        return Ok(());
    };
    let mut doc = current_text.parse::<DocumentMut>().map_err(|error| {
        Error::Config(format!(
            "failed to parse {} during restore: {error}",
            config.display()
        ))
    })?;

    if doc.get("model_provider").and_then(Item::as_str) == Some(CODEX_PROVIDER_KEY) {
        if let Some(prev) = journal.before_model_provider {
            doc["model_provider"] = value(prev);
        } else {
            doc.remove("model_provider");
        }
    }
    if journal.applied_model.is_some()
        && doc.get("model").and_then(Item::as_str) == journal.applied_model.as_deref()
    {
        if let Some(prev) = journal.before_model {
            doc["model"] = value(prev);
        } else {
            doc.remove("model");
        }
    }
    if journal.applied_reasoning_effort.is_some()
        && doc.get("model_reasoning_effort").and_then(Item::as_str)
            == journal.applied_reasoning_effort.as_deref()
    {
        if let Some(prev) = journal.before_reasoning_effort {
            doc["model_reasoning_effort"] = value(prev);
        } else {
            doc.remove("model_reasoning_effort");
        }
    }
    if doc.get("model_catalog_json").and_then(Item::as_str)
        == journal.applied_model_catalog_json.as_deref()
    {
        if let Some(prev) = journal.before_model_catalog_json {
            doc["model_catalog_json"] = value(prev);
        } else {
            doc.remove("model_catalog_json");
        }
    }
    if let Some(applied_efforts) = journal.applied_desktop_enabled_efforts.as_ref() {
        if read_desktop_enabled_efforts(&doc).as_ref() == Some(applied_efforts) {
            if let Some(prev) = journal.before_desktop_enabled_efforts.as_ref() {
                write_desktop_enabled_efforts(&mut doc, prev);
            } else {
                let mut remove_desktop = false;
                if let Some(desktop) = doc.get_mut("desktop").and_then(Item::as_table_mut) {
                    desktop.remove("enabled-reasoning-efforts");
                    if !journal.before_desktop_table_existed && desktop.is_empty() {
                        remove_desktop = true;
                    }
                }
                if remove_desktop {
                    doc.remove("desktop");
                }
            }
        }
    }
    let original = journal
        .original_text
        .as_deref()
        .and_then(|text| text.parse::<DocumentMut>().ok());
    let previous = original
        .as_ref()
        .and_then(|original| original.get("model_providers")?.get(CODEX_PROVIDER_KEY));
    if let Some(current) = doc
        .get_mut("model_providers")
        .and_then(|v| v.get_mut(CODEX_PROVIDER_KEY))
        .and_then(Item::as_table_mut)
    {
        // Remove only values we published. Keep unrelated keys and user edits.
        let mut restored = previous
            .and_then(Item::as_table)
            .cloned()
            .unwrap_or_default();
        for (key, item) in current.iter() {
            let managed = match key {
                "name" => item.as_str() == Some("CR BYOK"),
                "wire_api" => item.as_str() == Some("responses"),
                "requires_openai_auth" => item.as_bool() == Some(false),
                "base_url" => item.as_str() == Some(&journal.applied_base_url),
                "experimental_bearer_token" => token.is_some() && item.as_str() == token,
                "http_headers" if token.is_some() => {
                    let mut headers = item.clone();
                    if let Some(table) = headers.as_table_like_mut() {
                        if table.get(CODEX_TOKEN_HEADER).and_then(Item::as_str) == token {
                            table.remove(CODEX_TOKEN_HEADER);
                            if !table.is_empty() {
                                restored.insert(key, headers);
                            }
                            continue;
                        }
                    }
                    false
                }
                _ => false,
            };
            if !managed {
                restored.insert(key, item.clone());
            }
        }
        if restored.is_empty() && previous.is_none() {
            remove_crbyok_provider_table(&mut doc);
        } else {
            *current = restored;
        }
    }

    // Always update config.toml BEFORE deleting crbyok-models.json so Codex
    // never fails to start on a missing model_catalog_json path.
    let rendered = doc.to_string();
    if !journal.file_existed && rendered.trim().is_empty() {
        remove_if_exists(config)?;
    } else {
        atomic_write_text(config, &rendered)?;
    }
    remove_if_exists(catalog)?;
    remove_if_exists(journal_file)?;
    Ok(())
}

fn read_desktop_enabled_efforts(doc: &DocumentMut) -> Option<Vec<String>> {
    let array = doc
        .get("desktop")
        .and_then(Item::as_table)
        .and_then(|table| table.get("enabled-reasoning-efforts"))
        .and_then(Item::as_value)
        .and_then(TomlValue::as_array)?;
    let mut values = Vec::with_capacity(array.len());
    for item in array.iter() {
        values.push(item.as_str()?.to_owned());
    }
    Some(values)
}

fn compute_desktop_enabled_efforts(
    current: Option<&[String]>,
    catalog_efforts: &[String],
    preferred_effort: Option<&str>,
) -> Option<Vec<String>> {
    let base: Vec<String> = match current {
        Some(existing) => existing.to_vec(),
        None => CODEX_APP_DEFAULT_EFFORTS
            .iter()
            .map(|effort| (*effort).to_owned())
            .collect(),
    };
    let mut merged = base.clone();
    let mut added = false;
    for effort in CODEX_APP_KNOWN_EFFORTS {
        if merged.iter().any(|item| item == effort) {
            continue;
        }
        let needed = catalog_efforts
            .iter()
            .any(|item| item.eq_ignore_ascii_case(effort))
            || preferred_effort.is_some_and(|item| item.eq_ignore_ascii_case(effort));
        if needed {
            merged.push(effort.to_owned());
            added = true;
        }
    }
    if added {
        Some(merged)
    } else {
        None
    }
}

fn write_desktop_enabled_efforts(doc: &mut DocumentMut, efforts: &[String]) {
    if !doc.contains_key("desktop") {
        doc["desktop"] = Item::Table(Table::new());
    }
    let Some(desktop) = doc.get_mut("desktop").and_then(Item::as_table_mut) else {
        return;
    };
    let mut array = Array::new();
    for effort in efforts {
        array.push(effort.as_str());
    }
    desktop["enabled-reasoning-efforts"] = Item::Value(TomlValue::Array(array));
}

fn remove_crbyok_provider_table(doc: &mut DocumentMut) {
    let mut remove_parent = false;
    if let Some(providers) = doc.get_mut("model_providers").and_then(Item::as_table_mut) {
        providers.remove(CODEX_PROVIDER_KEY);
        if providers.is_empty() {
            remove_parent = true;
        }
    }
    if remove_parent {
        doc.remove("model_providers");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_config_does_not_publish_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let catalog = dir.path().join("models.json");
        std::fs::write(&config, "invalid [").unwrap();
        let spec = CodexApplySpec {
            base_url: "http://127.0.0.1:1/harness/codex/v1".into(),
            token: "test".into(),
            model: None,
            reasoning_effort: None,
            catalog_json: Some("{}".into()),
            catalog_efforts: vec![],
        };
        assert!(apply_paths(&config, &catalog, &dir.path().join("journal"), &spec).is_err());
        assert!(!catalog.exists());
    }

    #[test]
    fn codex_apply_and_restore_preserves_comments_and_manages_catalog_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let catalog = dir.path().join("crbyok-models.json");
        let journal = dir.path().join("codex.json");
        let initial = "\
# Personal Codex config
model_provider = \"openai\"
model = \"gpt-5\"

[mcp_servers.context7]
command = \"npx\"
args = [\"-y\", \"@upstash/context7-mcp\"]
";
        std::fs::write(&config, initial).unwrap();

        let spec = CodexApplySpec {
            base_url: "http://127.0.0.1:52690/harness/codex/v1".into(),
            token: "crbyok-codex-secret".into(),
            model: Some("OpenAI/gpt-5.4".into()),
            reasoning_effort: Some("max".into()),
            catalog_json: Some("{\"models\":[]}\n".into()),
            catalog_efforts: vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into(),
            ],
        };
        apply_paths(&config, &catalog, &journal, &spec).unwrap();

        let applied = std::fs::read_to_string(&config).unwrap();
        assert!(catalog.is_file());
        assert!(applied.contains("# Personal Codex config"));
        assert!(applied.contains("[mcp_servers.context7]"));
        assert!(applied.contains("model_provider = \"crbyok\""));
        assert!(applied.contains("model = \"OpenAI/gpt-5.4\""));
        assert!(applied.contains("model_reasoning_effort = \"max\""));
        assert!(applied.contains("model_catalog_json = "));
        assert!(applied.contains("enabled-reasoning-efforts"));
        assert!(applied.contains("\"max\""));
        assert!(applied.contains("base_url = \"http://127.0.0.1:52690/harness/codex/v1\""));
        assert!(applied.contains("requires_openai_auth = false"));
        assert!(applied.contains("x-crbyok-harness-token"));

        let local = read_local_default_model_from(&config).unwrap();
        assert_eq!(local.model.as_deref(), Some("OpenAI/gpt-5.4"));
        assert_eq!(local.reasoning_effort.as_deref(), Some("max"));

        let external = applied.replace(
            "model_provider = \"crbyok\"",
            "model_provider = \"external\"",
        );
        std::fs::write(&config, &external).unwrap();
        assert!(refresh_paths(&config, &catalog, &journal, &spec, false).is_err());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), external);
        let selected = applied.replace("OpenAI/gpt-5.4", "personal-choice");
        std::fs::write(&config, &selected).unwrap();
        refresh_paths(&config, &catalog, &journal, &spec, false).unwrap();
        assert_eq!(std::fs::read_to_string(&config).unwrap(), selected);
        std::fs::write(&config, &applied).unwrap();
        let status = inspect_paths(&config, &catalog, &journal, &spec.base_url).unwrap();
        assert_eq!(status.state, HarnessConfigState::Applied);

        let mismatch = inspect_paths(
            &config,
            &catalog,
            &journal,
            "http://127.0.0.1:59999/harness/codex/v1",
        )
        .unwrap();
        assert_eq!(mismatch.state, HarnessConfigState::PortMismatch);

        restore_paths(&config, &catalog, &journal, Some(&spec.token)).unwrap();
        let restored = std::fs::read_to_string(&config).unwrap();
        assert!(restored.contains("# Personal Codex config"));
        assert!(restored.contains("model_provider = \"openai\""));
        assert!(restored.contains("model = \"gpt-5\""));
        assert!(restored.contains("[mcp_servers.context7]"));
        assert!(!restored.contains("model_reasoning_effort"));
        assert!(!restored.contains("model_catalog_json"));
        assert!(!restored.contains("enabled-reasoning-efforts"));
        assert!(!restored.contains("[desktop]"));
        assert!(!restored.contains("[model_providers.crbyok]"));
        assert!(!catalog.exists());
        assert!(!journal.exists());
        apply_paths(&config, &catalog, &journal, &spec).unwrap();
        let edited = std::fs::read_to_string(&config).unwrap().replace(
            "name = \"CR BYOK\"",
            "name = \"custom\"\nrequest_max_retries = 3",
        );
        std::fs::write(&config, edited).unwrap();
        restore_paths(&config, &catalog, &journal, Some(&spec.token)).unwrap();
        let restored = std::fs::read_to_string(&config).unwrap();
        assert!(restored.contains("request_max_retries = 3"));
        assert!(restored.contains("name = \"custom\""));
        assert!(!restored.contains(&spec.token));
    }

    #[test]
    fn codex_apply_creates_and_restore_deletes_absent_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let catalog = dir.path().join("crbyok-models.json");
        let journal = dir.path().join("codex.json");

        let spec = CodexApplySpec {
            base_url: "http://127.0.0.1:52690/harness/codex/v1".into(),
            token: "tok".into(),
            model: Some("OpenAI/gpt-5.4".into()),
            reasoning_effort: None,
            catalog_json: Some("{\"models\":[]}\n".into()),
            catalog_efforts: vec!["low".into(), "medium".into(), "high".into(), "max".into()],
        };
        apply_paths(&config, &catalog, &journal, &spec).unwrap();
        assert!(config.exists());
        assert!(catalog.exists());

        restore_paths(&config, &catalog, &journal, Some(&spec.token)).unwrap();
        assert!(!config.exists());
        assert!(!catalog.exists());
        assert!(!journal.exists());
    }
}
