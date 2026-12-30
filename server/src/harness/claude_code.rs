//! Lossless, reversible JSONC configuration management for Claude Code (`~/.claude/settings.json` and `~/.claude.json`).
use std::{
    collections::BTreeMap,
    env,
    path::{Path, PathBuf},
};

use control_api::HarnessConfigState;
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result};

use super::journal::{
    atomic_write_text, journal_path, read_journal, read_optional_text, remove_if_exists,
    write_journal,
};

const CLAUDE_SETTINGS_JOURNAL_NAME: &str = "claude-code-settings";
const CLAUDE_ONBOARDING_JOURNAL_NAME: &str = "claude-code-onboarding";

/// `env` keys actively managed by CR BYOK while Claude Code takeover is active.
const ENV_MANAGED_KEYS: [&str; 17] = [
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL_NAME",
    "ANTHROPIC_DEFAULT_OPUS_MODEL_DESCRIPTION",
    "ANTHROPIC_DEFAULT_OPUS_MODEL_SUPPORTED_CAPABILITIES",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL_NAME",
    "ANTHROPIC_DEFAULT_SONNET_MODEL_DESCRIPTION",
    "ANTHROPIC_DEFAULT_SONNET_MODEL_SUPPORTED_CAPABILITIES",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL_DESCRIPTION",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL_SUPPORTED_CAPABILITIES",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "CLAUDE_CODE_MODEL_CAPABILITIES",
    "ANTHROPIC_MODEL",
];

/// `env` keys that conflict with CR BYOK takeover (auth conflict, `/model` lock-out,
/// or cloud-provider routing bypass). Cleared while taken over and restored from
/// journal on untakeover.
const ENV_CLEARED_KEYS: [&str; 5] = [
    "ANTHROPIC_MODEL",
    "ANTHROPIC_API_KEY",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
];

fn all_journaled_env_keys() -> impl Iterator<Item = &'static str> {
    ENV_MANAGED_KEYS
        .into_iter()
        .chain(ENV_CLEARED_KEYS)
        .filter(|key| *key != "ANTHROPIC_MODEL")
        .chain(std::iter::once("ANTHROPIC_MODEL"))
}

static CLAUDE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ClaudeModelPickerOption {
    pub(crate) model: String,
    pub(crate) label: String,
    pub(crate) description: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ClaudeCodeApplySpec {
    pub(crate) base_url: String,
    pub(crate) token: String,
    pub(crate) default_model: Option<String>,
    pub(crate) opus_model: Option<String>,
    pub(crate) opus_label: Option<String>,
    pub(crate) opus_capabilities: Option<String>,
    pub(crate) sonnet_model: Option<String>,
    pub(crate) sonnet_label: Option<String>,
    pub(crate) sonnet_capabilities: Option<String>,
    pub(crate) haiku_model: Option<String>,
    pub(crate) haiku_label: Option<String>,
    pub(crate) haiku_capabilities: Option<String>,
    pub(crate) model_capabilities: Option<String>,
    pub(crate) model_picker_options: Vec<ClaudeModelPickerOption>,
    pub(crate) skip_onboarding: bool,
}

impl ClaudeCodeApplySpec {
    fn env_map(&self) -> BTreeMap<String, Option<String>> {
        let mut map = BTreeMap::new();
        map.insert("ANTHROPIC_BASE_URL".into(), Some(self.base_url.clone()));
        map.insert("ANTHROPIC_AUTH_TOKEN".into(), Some(self.token.clone()));
        // Intentionally clear `env.ANTHROPIC_MODEL`: it outranks top-level `model`
        // in settings.json and prevents `/model` switching from persisting.
        map.insert("ANTHROPIC_MODEL".into(), None);
        insert_tier_env(
            &mut map,
            "OPUS",
            self.opus_model.as_deref(),
            self.opus_label.as_deref(),
            self.opus_capabilities.as_deref(),
        );
        insert_tier_env(
            &mut map,
            "SONNET",
            self.sonnet_model.as_deref(),
            self.sonnet_label.as_deref(),
            self.sonnet_capabilities.as_deref(),
        );
        insert_tier_env(
            &mut map,
            "HAIKU",
            self.haiku_model.as_deref(),
            self.haiku_label.as_deref(),
            self.haiku_capabilities.as_deref(),
        );
        map.insert(
            "ANTHROPIC_SMALL_FAST_MODEL".into(),
            self.haiku_model.clone(),
        );
        map.insert(
            "CLAUDE_CODE_MODEL_CAPABILITIES".into(),
            self.model_capabilities.clone(),
        );
        for key in ENV_CLEARED_KEYS {
            map.entry(key.to_owned()).or_insert(None);
        }
        map
    }

    fn model_picker_value(&self) -> Option<Value> {
        if self.model_picker_options.is_empty() {
            return None;
        }
        let options = self
            .model_picker_options
            .iter()
            .map(|opt| {
                serde_json::json!({
                    "model": opt.model,
                    "label": opt.label,
                    "description": opt.description,
                })
            })
            .collect::<Vec<_>>();
        Some(serde_json::json!({
            "options": options,
            "replaceBuiltInOptions": true,
        }))
    }
}

fn insert_tier_env(
    map: &mut BTreeMap<String, Option<String>>,
    tier: &str,
    model: Option<&str>,
    label: Option<&str>,
    capabilities: Option<&str>,
) {
    let base = format!("ANTHROPIC_DEFAULT_{tier}_MODEL");
    match model {
        Some(model_id) => {
            map.insert(base.clone(), Some(model_id.to_owned()));
            map.insert(
                format!("{base}_NAME"),
                Some(label.unwrap_or(model_id).to_owned()),
            );
            map.insert(format!("{base}_DESCRIPTION"), Some("via CR BYOK".into()));
            map.insert(
                format!("{base}_SUPPORTED_CAPABILITIES"),
                capabilities
                    .map(str::trim)
                    .filter(|caps| !caps.is_empty())
                    .map(str::to_owned),
            );
        }
        None => {
            map.insert(base.clone(), None);
            map.insert(format!("{base}_NAME"), None);
            map.insert(format!("{base}_DESCRIPTION"), None);
            map.insert(format!("{base}_SUPPORTED_CAPABILITIES"), None);
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ClaudeCodeInspection {
    pub(crate) state: HarnessConfigState,
    pub(crate) conflict_detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ClaudeSettingsJournal {
    file_existed: bool,
    env_existed: bool,
    before_env: BTreeMap<String, Option<Value>>,
    applied_env: BTreeMap<String, Option<String>>,
    #[serde(default)]
    before_model: Option<Value>,
    #[serde(default)]
    applied_model: Option<String>,
    #[serde(default)]
    before_model_picker: Option<Value>,
    #[serde(default)]
    applied_model_picker: bool,
    #[serde(default)]
    last_picker: Option<Value>,
    #[serde(default)]
    applied_picker_models: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ClaudeOnboardingJournal {
    file_existed: bool,
    before_value: Option<Value>,
}

pub(crate) fn settings_path() -> Result<PathBuf> {
    if let Some(config_dir) = env::var_os("CLAUDE_CONFIG_DIR") {
        let dir = PathBuf::from(config_dir);
        if !dir.as_os_str().is_empty() {
            return Ok(dir.join("settings.json"));
        }
    }
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    Ok(home.join(".claude").join("settings.json"))
}

pub(crate) fn onboarding_path() -> Result<PathBuf> {
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    Ok(home.join(".claude.json"))
}

/// Reads the active default model configured in local `$CLAUDE_CONFIG_DIR/settings.json`
/// following Claude Code's precedence (`env.ANTHROPIC_MODEL` -> top-level `model` -> tier envs).
pub(crate) fn read_local_default_model() -> Result<Option<String>> {
    let _guard = CLAUDE_LOCK.lock();
    read_local_default_model_from(&settings_path()?)
}

fn read_local_default_model_from(settings: &Path) -> Result<Option<String>> {
    let Some(raw) = read_optional_text(settings)? else {
        return Ok(None);
    };
    let Ok(root) = CstRootNode::parse(&raw, &Default::default()) else {
        return Ok(None);
    };
    let Some(Value::Object(map)) = root.object_value().and_then(|obj| obj.to_serde_value()) else {
        return Ok(None);
    };
    let env_map = map.get("env").and_then(Value::as_object);
    let env_str = |key: &str| -> Option<String> {
        env_map
            .and_then(|env| env.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    if let Some(model) = env_str("ANTHROPIC_MODEL") {
        return Ok(Some(model));
    }
    if let Some(top_model) = map
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let resolved = match top_model.to_ascii_lowercase().as_str() {
            "opus" => {
                env_str("ANTHROPIC_DEFAULT_OPUS_MODEL").unwrap_or_else(|| top_model.to_owned())
            }
            "sonnet" => {
                env_str("ANTHROPIC_DEFAULT_SONNET_MODEL").unwrap_or_else(|| top_model.to_owned())
            }
            "haiku" => {
                env_str("ANTHROPIC_DEFAULT_HAIKU_MODEL").unwrap_or_else(|| top_model.to_owned())
            }
            _ => top_model.to_owned(),
        };
        return Ok(Some(resolved));
    }
    Ok(env_str("ANTHROPIC_DEFAULT_SONNET_MODEL")
        .or_else(|| env_str("ANTHROPIC_DEFAULT_OPUS_MODEL"))
        .or_else(|| env_str("ANTHROPIC_DEFAULT_HAIKU_MODEL")))
}

pub(crate) fn inspect(expected_base_url: &str) -> Result<ClaudeCodeInspection> {
    let _guard = CLAUDE_LOCK.lock();
    inspect_paths(
        &settings_path()?,
        &journal_path(CLAUDE_SETTINGS_JOURNAL_NAME)?,
        expected_base_url,
    )
}

pub(crate) fn apply(spec: &ClaudeCodeApplySpec) -> Result<()> {
    let _guard = CLAUDE_LOCK.lock();
    apply_paths(
        &settings_path()?,
        &journal_path(CLAUDE_SETTINGS_JOURNAL_NAME)?,
        &onboarding_path()?,
        &journal_path(CLAUDE_ONBOARDING_JOURNAL_NAME)?,
        spec,
    )
}

pub(crate) fn restore() -> Result<()> {
    let _guard = CLAUDE_LOCK.lock();
    restore_paths(
        &settings_path()?,
        &journal_path(CLAUDE_SETTINGS_JOURNAL_NAME)?,
        &onboarding_path()?,
        &journal_path(CLAUDE_ONBOARDING_JOURNAL_NAME)?,
    )
}

fn inspect_paths(
    settings: &Path,
    journal_file: &Path,
    expected_base_url: &str,
) -> Result<ClaudeCodeInspection> {
    let journal: Option<ClaudeSettingsJournal> = read_journal(journal_file)?;
    let Some(raw) = read_optional_text(settings)? else {
        return Ok(ClaudeCodeInspection {
            state: HarnessConfigState::NotTakenOver,
            conflict_detail: None,
        });
    };
    let parsed = match CstRootNode::parse(&raw, &Default::default()) {
        Ok(root) => match root.object_value().and_then(|obj| obj.to_serde_value()) {
            Some(Value::Object(map)) => map,
            _ if raw.trim().is_empty() => serde_json::Map::new(),
            _ => {
                return Ok(ClaudeCodeInspection {
                    state: if journal.is_some() {
                        HarnessConfigState::Conflict
                    } else {
                        HarnessConfigState::NotTakenOver
                    },
                    conflict_detail: journal
                        .is_some()
                        .then(|| "settings.json root is not a JSON object".into()),
                });
            }
        },
        Err(error) => {
            return Ok(ClaudeCodeInspection {
                state: if journal.is_some() {
                    HarnessConfigState::Conflict
                } else {
                    HarnessConfigState::NotTakenOver
                },
                conflict_detail: journal
                    .is_some()
                    .then(|| format!("settings.json syntax error: {error}")),
            });
        }
    };

    let current_base = parsed
        .get("env")
        .and_then(Value::as_object)
        .and_then(|env| env.get("ANTHROPIC_BASE_URL"))
        .and_then(Value::as_str);

    match current_base {
        Some(url) if url == expected_base_url => Ok(ClaudeCodeInspection {
            state: HarnessConfigState::Applied,
            conflict_detail: None,
        }),
        Some(url)
            if url.starts_with("http://127.0.0.1:") && url.ends_with("/harness/claude-code") =>
        {
            Ok(ClaudeCodeInspection {
                state: HarnessConfigState::PortMismatch,
                conflict_detail: Some(format!(
                    "ANTHROPIC_BASE_URL points to {url}, expected {expected_base_url}"
                )),
            })
        }
        other if journal.is_some() => Ok(ClaudeCodeInspection {
            state: HarnessConfigState::Conflict,
            conflict_detail: Some(format!(
                "ANTHROPIC_BASE_URL in settings.json was changed externally to {}",
                other.unwrap_or("<unset>")
            )),
        }),
        _ => Ok(ClaudeCodeInspection {
            state: HarnessConfigState::NotTakenOver,
            conflict_detail: None,
        }),
    }
}

pub(super) fn refresh(spec: &ClaudeCodeApplySpec, startup: bool) -> Result<()> {
    let _guard = CLAUDE_LOCK.lock();
    let settings = settings_path()?;
    let path = journal_path(CLAUDE_SETTINGS_JOURNAL_NAME)?;
    let conflict = || Error::Config("Claude Code settings changed externally".into());
    let mut journal = read_journal::<ClaudeSettingsJournal>(&path)?.ok_or_else(conflict)?;
    let raw = read_optional_text(&settings)?.ok_or_else(conflict)?;
    let root = parse_jsonc_object(Some(&raw), &settings)?;
    let object = root.object_value().ok_or_else(conflict)?;
    let env = object.object_value("env").ok_or_else(conflict)?;
    let current = env.to_serde_value().ok_or_else(conflict)?;
    if current.get("ANTHROPIC_AUTH_TOKEN").and_then(Value::as_str) != Some(&spec.token) {
        return Err(conflict());
    }
    let mut dirty = false;
    for key in [
        "ANTHROPIC_BASE_URL",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_MODEL_CAPABILITIES",
    ] {
        let previous = journal.applied_env.get(key).and_then(Option::as_deref);
        if current.get(key).and_then(Value::as_str) != previous {
            return Err(conflict());
        }
        if key == "ANTHROPIC_AUTH_TOKEN" || (key == "ANTHROPIC_BASE_URL" && !startup) {
            continue;
        }
        let next = spec.env_map().remove(key).flatten();
        if previous != next.as_deref() {
            if let Some(v) = &next {
                set_object_value(&env, key, &Value::String(v.clone()))
            } else {
                remove_object_property(&env, key)
            }
            journal.applied_env.insert(key.to_owned(), next);
            dirty = true;
        }
    }
    let old = object
        .get("modelPicker")
        .and_then(|p| p.value())
        .and_then(|v| v.to_serde_value());
    if journal.last_picker.is_some() && old != journal.last_picker {
        return Err(conflict());
    }
    let picker = spec.model_picker_value();
    let next = picker.as_ref().or(journal.before_model_picker.as_ref());
    if old.as_ref() != next {
        if let Some(v) = next {
            set_object_value(&object, "modelPicker", v)
        } else {
            remove_object_property(&object, "modelPicker")
        }
        dirty = true;
    }
    journal.applied_model_picker = picker.is_some();
    journal.last_picker = picker;
    journal.applied_picker_models = spec
        .model_picker_options
        .iter()
        .map(|v| v.model.clone())
        .collect();
    write_journal(&path, &journal)?;
    if dirty {
        atomic_write_text(&settings, &ensure_trailing_newline(root.to_string()))?;
    }
    Ok(())
}

fn apply_paths(
    settings: &Path,
    settings_journal_file: &Path,
    onboarding: &Path,
    onboarding_journal_file: &Path,
    spec: &ClaudeCodeApplySpec,
) -> Result<()> {
    let desired_env = spec.env_map();
    let desired_picker = spec.model_picker_value();
    let picker_models: Vec<String> = spec
        .model_picker_options
        .iter()
        .map(|opt| opt.model.clone())
        .collect();
    let current_text = read_optional_text(settings)?;
    let root = parse_jsonc_object(current_text.as_deref(), settings)?;
    let root_obj = root.object_value().ok_or_else(|| {
        Error::Config(format!("{} must contain a JSON object", settings.display()))
    })?;

    let env_obj_existing = root_obj.object_value("env");
    let existing_journal: Option<ClaudeSettingsJournal> = read_journal(settings_journal_file)?;
    let journal = match existing_journal {
        Some(mut prev) => {
            // Backfill newly managed keys when upgrading from an older journal.
            for key in all_journaled_env_keys() {
                if !prev.before_env.contains_key(key) {
                    let before = env_obj_existing
                        .as_ref()
                        .and_then(|obj| obj.get(key))
                        .and_then(|prop| prop.value())
                        .and_then(|val| val.to_serde_value());
                    prev.before_env.insert(key.to_owned(), before);
                }
            }
            if prev.applied_model.is_none() && prev.before_model.is_none() {
                prev.before_model = root_obj
                    .get("model")
                    .and_then(|prop| prop.value())
                    .and_then(|val| val.to_serde_value());
            }
            if !prev.applied_model_picker && prev.before_model_picker.is_none() {
                prev.before_model_picker = root_obj
                    .get("modelPicker")
                    .and_then(|prop| prop.value())
                    .and_then(|val| val.to_serde_value());
            }
            prev.applied_env = desired_env.clone();
            prev.applied_model = spec.default_model.clone();
            prev.applied_model_picker = desired_picker.is_some();
            prev.last_picker = desired_picker.clone();
            prev.applied_picker_models = picker_models;
            prev
        }
        None => {
            let mut before_env = BTreeMap::new();
            for key in all_journaled_env_keys() {
                let before = env_obj_existing
                    .as_ref()
                    .and_then(|obj| obj.get(key))
                    .and_then(|prop| prop.value())
                    .and_then(|val| val.to_serde_value());
                before_env.insert(key.to_owned(), before);
            }
            let before_model = root_obj
                .get("model")
                .and_then(|prop| prop.value())
                .and_then(|val| val.to_serde_value());
            let before_model_picker = root_obj
                .get("modelPicker")
                .and_then(|prop| prop.value())
                .and_then(|val| val.to_serde_value());
            ClaudeSettingsJournal {
                file_existed: current_text.is_some(),
                env_existed: env_obj_existing.is_some(),
                before_env,
                applied_env: desired_env.clone(),
                before_model,
                applied_model: spec.default_model.clone(),
                before_model_picker,
                applied_model_picker: desired_picker.is_some(),
                last_picker: desired_picker.clone(),
                applied_picker_models: picker_models,
            }
        }
    };
    write_journal(settings_journal_file, &journal)?;

    let env_obj = ensure_env_object(&root_obj)?;
    for key in all_journaled_env_keys() {
        match desired_env.get(key).and_then(|value| value.as_deref()) {
            Some(val) => set_object_value(&env_obj, key, &Value::String(val.to_owned())),
            None => remove_object_property(&env_obj, key),
        }
    }
    if let Some(model) = spec.default_model.as_deref() {
        set_object_value(&root_obj, "model", &Value::String(model.to_owned()));
    } else {
        match &journal.before_model {
            Some(prev) => set_object_value(&root_obj, "model", prev),
            None => remove_object_property(&root_obj, "model"),
        }
    }
    if let Some(picker) = desired_picker.as_ref() {
        set_object_value(&root_obj, "modelPicker", picker);
    } else {
        match &journal.before_model_picker {
            Some(prev) => set_object_value(&root_obj, "modelPicker", prev),
            None => remove_object_property(&root_obj, "modelPicker"),
        }
    }
    atomic_write_text(settings, &ensure_trailing_newline(root.to_string()))?;

    if spec.skip_onboarding {
        apply_onboarding_flag(onboarding, onboarding_journal_file)?;
    } else {
        restore_onboarding_flag(onboarding, onboarding_journal_file)?;
    }
    Ok(())
}

fn restore_paths(
    settings: &Path,
    settings_journal_file: &Path,
    onboarding: &Path,
    onboarding_journal_file: &Path,
) -> Result<()> {
    restore_onboarding_flag(onboarding, onboarding_journal_file)?;

    let journal: Option<ClaudeSettingsJournal> = read_journal(settings_journal_file)?;
    let Some(current_text) = read_optional_text(settings)? else {
        remove_if_exists(settings_journal_file)?;
        return Ok(());
    };
    let root = parse_jsonc_object(Some(&current_text), settings)?;
    let root_obj = root.object_value().ok_or_else(|| {
        Error::Config(format!("{} must contain a JSON object", settings.display()))
    })?;

    if let Some(journal) = journal {
        if let Some(env_obj) = root_obj.object_value("env") {
            for key in all_journaled_env_keys() {
                let prop = env_obj.get(key);
                let current_val = prop
                    .as_ref()
                    .and_then(|p| p.value())
                    .and_then(|val| val.as_string_lit().and_then(|lit| lit.decoded_value().ok()));
                let was_applied = journal.applied_env.get(key).and_then(|v| v.as_deref());
                let should_restore = match was_applied {
                    Some(applied) => current_val.as_deref() == Some(applied),
                    None => {
                        prop.is_none() && journal.before_env.get(key).is_some_and(Option::is_some)
                    }
                };
                if should_restore {
                    match journal.before_env.get(key).and_then(|v| v.as_ref()) {
                        Some(prev) => set_object_value(&env_obj, key, prev),
                        None => remove_object_property(&env_obj, key),
                    }
                }
            }
            if !journal.env_existed && env_obj.properties().is_empty() {
                remove_object_property(&root_obj, "env");
            }
        }
        if let Some(applied_model) = journal.applied_model.as_deref() {
            let current_model = root_obj
                .get("model")
                .and_then(|prop| prop.value())
                .and_then(|val| val.as_string_lit().and_then(|lit| lit.decoded_value().ok()));
            if current_model.as_deref() == Some(applied_model) {
                match journal.before_model.as_ref() {
                    Some(prev) => set_object_value(&root_obj, "model", prev),
                    None => remove_object_property(&root_obj, "model"),
                }
            }
        }
        if journal.applied_model_picker
            && journal.last_picker.as_ref().is_none_or(|prev| {
                root_obj
                    .get("modelPicker")
                    .and_then(|p| p.value())
                    .and_then(|v| v.to_serde_value())
                    .as_ref()
                    == Some(prev)
            })
        {
            match journal.before_model_picker.as_ref() {
                Some(prev) => set_object_value(&root_obj, "modelPicker", prev),
                None => remove_object_property(&root_obj, "modelPicker"),
            }
        }
        if !journal.file_existed && root_obj.properties().is_empty() {
            remove_if_exists(settings)?;
        } else {
            atomic_write_text(settings, &ensure_trailing_newline(root.to_string()))?;
        }
        remove_if_exists(settings_journal_file)?;
    } else if let Some(env_obj) = root_obj.object_value("env") {
        let is_ours = env_obj
            .get("ANTHROPIC_BASE_URL")
            .and_then(|prop| prop.value())
            .and_then(|val| val.as_string_lit().and_then(|lit| lit.decoded_value().ok()))
            .is_some_and(|url| url.contains("/harness/claude-code"));
        if is_ours {
            for key in ENV_MANAGED_KEYS {
                remove_object_property(&env_obj, key);
            }
            if env_obj.properties().is_empty() {
                remove_object_property(&root_obj, "env");
            }
            let picker_is_ours = root_obj
                .get("modelPicker")
                .and_then(|prop| prop.value())
                .and_then(|val| val.to_serde_value())
                .and_then(|val| val.get("options").cloned())
                .and_then(|opts| opts.as_array().cloned())
                .is_some_and(|opts| {
                    !opts.is_empty()
                        && opts.iter().all(|row| {
                            row.get("description")
                                .and_then(Value::as_str)
                                .is_some_and(|desc| desc.contains("CR BYOK"))
                        })
                });
            if picker_is_ours {
                remove_object_property(&root_obj, "modelPicker");
            }
            atomic_write_text(settings, &ensure_trailing_newline(root.to_string()))?;
        }
    }
    Ok(())
}

fn apply_onboarding_flag(path: &Path, journal_file: &Path) -> Result<()> {
    let current_text = read_optional_text(path)?;
    let root = parse_jsonc_object(current_text.as_deref(), path)?;
    let root_obj = root
        .object_value()
        .ok_or_else(|| Error::Config(format!("{} must contain a JSON object", path.display())))?;

    if read_journal::<ClaudeOnboardingJournal>(journal_file)?.is_none() {
        let before_value = root_obj
            .get("hasCompletedOnboarding")
            .and_then(|prop| prop.value())
            .and_then(|val| val.to_serde_value());
        write_journal(
            journal_file,
            &ClaudeOnboardingJournal {
                file_existed: current_text.is_some(),
                before_value,
            },
        )?;
    }
    set_object_value(&root_obj, "hasCompletedOnboarding", &Value::Bool(true));
    atomic_write_text(path, &ensure_trailing_newline(root.to_string()))
}

fn restore_onboarding_flag(path: &Path, journal_file: &Path) -> Result<()> {
    let Some(journal) = read_journal::<ClaudeOnboardingJournal>(journal_file)? else {
        return Ok(());
    };
    let Some(current_text) = read_optional_text(path)? else {
        remove_if_exists(journal_file)?;
        return Ok(());
    };
    let root = parse_jsonc_object(Some(&current_text), path)?;
    let root_obj = root
        .object_value()
        .ok_or_else(|| Error::Config(format!("{} must contain a JSON object", path.display())))?;
    if root_obj
        .get("hasCompletedOnboarding")
        .and_then(|v| v.value())
        .and_then(|v| v.to_serde_value())
        != Some(Value::Bool(true))
    {
        return remove_if_exists(journal_file);
    }
    match journal.before_value {
        Some(prev) => set_object_value(&root_obj, "hasCompletedOnboarding", &prev),
        None => remove_object_property(&root_obj, "hasCompletedOnboarding"),
    }
    if !journal.file_existed && root_obj.properties().is_empty() {
        remove_if_exists(path)?;
    } else {
        atomic_write_text(path, &ensure_trailing_newline(root.to_string()))?;
    }
    remove_if_exists(journal_file)
}

fn parse_jsonc_object(text: Option<&str>, path: &Path) -> Result<CstRootNode> {
    let source = match text {
        Some(raw) if !raw.trim().is_empty() => raw,
        _ => "{}\n",
    };
    CstRootNode::parse(source, &Default::default())
        .map_err(|error| Error::Config(format!("failed to parse {}: {error}", path.display())))
}

fn ensure_env_object(root_obj: &CstObject) -> Result<CstObject> {
    if let Some(env_obj) = root_obj.object_value("env") {
        return Ok(env_obj);
    }
    if root_obj.get("env").is_some() {
        return Err(Error::Config(
            "existing \"env\" in Claude settings.json is not a JSON object".into(),
        ));
    }
    root_obj.append("env", CstInputValue::Object(Vec::new()));
    root_obj
        .object_value("env")
        .ok_or_else(|| Error::Config("failed to create env object in Claude settings.json".into()))
}

fn set_object_value(object: &CstObject, key: &str, value: &Value) {
    let input = serde_to_cst(value);
    if let Some(prop) = object.get(key) {
        prop.set_value(input);
    } else {
        object.append(key, input);
    }
}

fn remove_object_property(object: &CstObject, key: &str) {
    if let Some(prop) = object.get(key) {
        prop.remove();
    }
}

fn serde_to_cst(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(b) => CstInputValue::Bool(*b),
        Value::Number(n) => CstInputValue::Number(n.to_string()),
        Value::String(s) => CstInputValue::String(s.clone()),
        Value::Array(items) => CstInputValue::Array(items.iter().map(serde_to_cst).collect()),
        Value::Object(map) => CstInputValue::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), serde_to_cst(v)))
                .collect(),
        ),
    }
}

fn ensure_trailing_newline(mut text: String) -> String {
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_code_apply_and_restore_preserves_comments_and_user_env() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        let settings_journal = dir.path().join("settings-journal.json");
        let onboarding = dir.path().join(".claude.json");
        let onboarding_journal = dir.path().join("onboarding-journal.json");

        let initial = r#"{
  // User custom permissions
  "model": "claude-sonnet-4-5",
  "permissions": {
    "allow": ["Bash(git status)"]
  },
  "env": {
    "CUSTOM_FLAG": "1",
    "ANTHROPIC_BASE_URL": "https://old.example.com",
    "ANTHROPIC_API_KEY": "sk-ant-user-key",
    "ANTHROPIC_MODEL": "claude-opus-4-5",
    "CLAUDE_CODE_USE_BEDROCK": "1"
  }
}
"#;
        std::fs::write(&settings, initial).unwrap();

        let spec = ClaudeCodeApplySpec {
            base_url: "http://127.0.0.1:52690/harness/claude-code".into(),
            token: "crbyok-cc-secret".into(),
            default_model: Some("Anthropic/claude-sonnet-4-5".into()),
            opus_model: Some("Anthropic/claude-opus-4-6".into()),
            opus_label: Some("Claude Opus 4.6 (Anthropic)".into()),
            opus_capabilities: Some("effort,xhigh_effort,max_effort".into()),
            sonnet_model: Some("Anthropic/claude-sonnet-4-5".into()),
            sonnet_label: Some("Claude Sonnet 4.5 (Anthropic)".into()),
            sonnet_capabilities: None,
            haiku_model: Some("Anthropic/claude-haiku-4-5".into()),
            haiku_label: Some("Claude Haiku 4.5 (Anthropic)".into()),
            haiku_capabilities: None,
            model_capabilities: Some(
                "anthropic/claude-opus-4-6=effort,xhigh_effort,max_effort;openai/gpt-5.4=effort,xhigh_effort,max_effort".into(),
            ),
            model_picker_options: vec![
                ClaudeModelPickerOption {
                    model: "Anthropic/claude-sonnet-4-5".into(),
                    label: "Claude Sonnet 4.5 (Anthropic)".into(),
                    description: "Anthropic · via CR BYOK".into(),
                },
                ClaudeModelPickerOption {
                    model: "OpenAI/gpt-5.4".into(),
                    label: "GPT-5.4 (OpenAI)".into(),
                    description: "OpenAI · via CR BYOK".into(),
                },
            ],
            skip_onboarding: true,
        };
        apply_paths(
            &settings,
            &settings_journal,
            &onboarding,
            &onboarding_journal,
            &spec,
        )
        .unwrap();

        let applied = std::fs::read_to_string(&settings).unwrap();
        assert!(applied.contains("// User custom permissions"));
        assert!(applied.contains("\"CUSTOM_FLAG\": \"1\""));
        assert!(applied.contains("http://127.0.0.1:52690/harness/claude-code"));
        assert!(applied.contains("\"model\": \"Anthropic/claude-sonnet-4-5\""));
        assert!(applied.contains("\"modelPicker\""));
        assert!(applied.contains("\"replaceBuiltInOptions\": true"));
        assert!(applied.contains("OpenAI/gpt-5.4"));
        assert!(applied.contains("ANTHROPIC_DEFAULT_OPUS_MODEL"));
        assert!(applied.contains("ANTHROPIC_DEFAULT_OPUS_MODEL_NAME"));
        assert!(applied.contains("ANTHROPIC_DEFAULT_OPUS_MODEL_SUPPORTED_CAPABILITIES"));
        assert!(applied.contains("CLAUDE_CODE_MODEL_CAPABILITIES"));
        assert!(applied.contains("max_effort"));
        assert!(applied.contains("ANTHROPIC_SMALL_FAST_MODEL"));
        // Conflicting keys must be removed while taken over.
        assert!(!applied.contains("\"ANTHROPIC_MODEL\""));
        assert!(!applied.contains("ANTHROPIC_API_KEY"));
        assert!(!applied.contains("CLAUDE_CODE_USE_BEDROCK"));
        assert!(std::fs::read_to_string(&onboarding)
            .unwrap()
            .contains("\"hasCompletedOnboarding\": true"));

        // Simulate user switching model via `/model` to another CR BYOK model.
        let switched = applied.replacen(
            "\"model\": \"Anthropic/claude-sonnet-4-5\"",
            "\"model\": \"OpenAI/gpt-5.4\"",
            1,
        );
        std::fs::write(&settings, switched).unwrap();
        assert_eq!(
            read_local_default_model_from(&settings).unwrap().as_deref(),
            Some("OpenAI/gpt-5.4")
        );

        let inspection = inspect_paths(&settings, &settings_journal, &spec.base_url).unwrap();
        assert_eq!(inspection.state, HarnessConfigState::Applied);

        restore_paths(
            &settings,
            &settings_journal,
            &onboarding,
            &onboarding_journal,
        )
        .unwrap();
        let restored = std::fs::read_to_string(&settings).unwrap();
        assert!(restored.contains("// User custom permissions"));
        assert!(restored.contains("\"CUSTOM_FLAG\": \"1\""));
        assert!(restored.contains("https://old.example.com"));
        assert!(restored.contains("\"model\": \"OpenAI/gpt-5.4\""));
        assert!(restored.contains("sk-ant-user-key"));
        assert!(restored.contains("\"ANTHROPIC_MODEL\": \"claude-opus-4-5\""));
        assert!(restored.contains("\"CLAUDE_CODE_USE_BEDROCK\": \"1\""));
        assert!(!restored.contains("ANTHROPIC_AUTH_TOKEN"));
        assert!(!restored.contains("ANTHROPIC_DEFAULT_OPUS_MODEL"));
        assert!(!restored.contains("CLAUDE_CODE_MODEL_CAPABILITIES"));
        assert!(!restored.contains("modelPicker"));
        assert_eq!(restored.matches("OpenAI/gpt-5.4").count(), 1);
        assert!(!onboarding.exists());
    }
}
