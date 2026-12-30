//! Reversible Claude Desktop 3P profile management.
//!
//! Aligns with Claude Desktop's dual-config 3P architecture (matching `cc-switch`):
//! - Standard config (`Claude/claude_desktop_config.json`) AND 3P config
//!   (`Claude-3p/claude_desktop_config.json`) must both carry `"deploymentMode": "3p"`
//!   so Claude Desktop enters 3P gateway mode on startup.
//! - Managed profile lives under `Claude-3p/configLibrary/<PROFILE_ID>.json` and is
//!   registered in `Claude-3p/configLibrary/_meta.json` (`entries` + `appliedId`).
//! - Applying preserves unrelated user settings in both config files and non-gateway
//!   preferences in the profile; restoring reverts managed fields, removes our `_meta.json`
//!   entry, and strips gateway credentials.
#[cfg(any(target_os = "windows", target_os = "linux"))]
use std::env;
use std::path::{Path, PathBuf};

use control_api::HarnessConfigState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{Error, Result};

use super::journal::{
    atomic_write_text, journal_path, read_journal, read_optional_text, remove_if_exists,
    write_journal,
};

pub(crate) const PROFILE_ID: &str = "00000000-0000-4000-8000-000000157221";
const PROFILE_NAME: &str = "CR BYOK";
const JOURNAL_NAME: &str = "claude-desktop-profile";

const CONFIG_FILE: &str = "claude_desktop_config.json";
const CONFIG_LIBRARY_DIR: &str = "configLibrary";

/// Safe Claude Desktop role route IDs published via `inferenceModels` and `/v1/models`.
/// Aligned with `cc-switch` and Claude Desktop's `model-catalog/catalog.json` so effort
/// levels (including Haiku) work properly on current Claude Desktop releases.
pub(crate) const SONNET_ROUTE_ID: &str = "claude-sonnet-5";
pub(crate) const OPUS_ROUTE_ID: &str = "claude-opus-5";
pub(crate) const CURRENT_HAIKU_ROUTE_ID: &str = "claude-haiku-5-5";
pub(crate) const LEGACY_HAIKU_ROUTE_ID: &str = "claude-haiku-4-5-20251001";
pub(crate) const DEFAULT_CREATED_AT: &str = "2024-01-01T00:00:00Z";

/// Returns the Haiku route ID to publish for an upstream model.
/// Pre-5 Claude Haiku targets keep `claude-haiku-4-5-20251001`; all other models
/// publish `claude-haiku-5-5` so Claude Desktop unlocks full effort controls.
pub(crate) fn published_haiku_route_id(upstream_model: &str) -> &'static str {
    let id = upstream_model.to_ascii_lowercase();
    let is_pre_5_haiku = ["haiku-4", "haiku-3", "-3-haiku", "-3-5-haiku", "-3.5-haiku"]
        .iter()
        .any(|old| id.contains(old));
    if is_pre_5_haiku {
        LEGACY_HAIKU_ROUTE_ID
    } else {
        CURRENT_HAIKU_ROUTE_ID
    }
}

const CLAUDE_ROUTE_PREFIX: &str = "claude-";
const ANTHROPIC_CLAUDE_ROUTE_PREFIX: &str = "anthropic/claude-";
const ONE_M_CONTEXT_MARKER: &str = "[1m]";

/// Gateway fields exclusively managed by CR BYOK inside `<PROFILE_ID>.json`.
const PROFILE_FLOOR_KEYS: &[&str] = &[
    "inferenceProvider",
    "inferenceGatewayBaseUrl",
    "inferenceGatewayApiKey",
    "inferenceGatewayAuthScheme",
    "inferenceModels",
    "modelDiscoveryEnabled",
];

/// Policy fields seeded when missing, preserved if customized by the user.
const PROFILE_SEED_KEYS: &[&str] = &["disableDeploymentModeChooser", "coworkEgressAllowedHosts"];

/// Legacy gateway keys written by older tools into `enterpriseConfig`.
const LEGACY_ENTERPRISE_GATEWAY_KEYS: &[&str] = &[
    "disableDeploymentModeChooser",
    "inferenceGatewayApiKey",
    "inferenceGatewayAuthScheme",
    "inferenceGatewayBaseUrl",
    "inferenceProvider",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InferenceModelSpec {
    pub name: String,
    pub label_override: Option<String>,
    pub supports_1m: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ApplySpec {
    pub base_url: String,
    pub token: String,
    pub models: Vec<InferenceModelSpec>,
}

#[derive(Clone, Debug)]
pub(crate) struct Inspection {
    pub state: HarnessConfigState,
    pub detail: Option<String>,
    pub active_profile_id: Option<String>,
    pub active_profile_name: Option<String>,
    pub configured: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DesktopPaths {
    pub normal_config_path: PathBuf,
    pub threep_config_path: PathBuf,
    pub meta_path: PathBuf,
    pub profile_path: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Journal {
    #[serde(default)]
    normal_config_existed_before: bool,
    #[serde(default)]
    normal_deployment_mode_before: Option<Value>,
    #[serde(default)]
    config_existed_before: bool,
    #[serde(default)]
    deployment_mode_before: Option<Value>,
    #[serde(default)]
    meta_existed_before: bool,
    #[serde(default)]
    applied_id_before: Option<Value>,
    #[serde(default)]
    profile_before: Option<String>,
    #[serde(default)]
    applied_base_url: String,
    #[serde(default)]
    applied_profile: Option<Value>,
}

/// Validates that a model ID passes Claude Desktop's 3P fail-all route validator:
/// must start with `claude-` or `anthropic/claude-`, follow with a recognized
/// role (`sonnet-`, `opus-`, `haiku-`, `fable-`) and non-empty tail, and must
/// not carry a `[1m]` suffix (1M is declared via `supports1m`).
pub(crate) fn is_claude_safe_model_id(model: &str) -> bool {
    let normalized = model.trim().to_ascii_lowercase();
    if normalized.contains(ONE_M_CONTEXT_MARKER) {
        return false;
    }
    let Some(route_tail) = normalized
        .strip_prefix(ANTHROPIC_CLAUDE_ROUTE_PREFIX)
        .or_else(|| normalized.strip_prefix(CLAUDE_ROUTE_PREFIX))
    else {
        return false;
    };
    ["sonnet-", "opus-", "haiku-", "fable-"]
        .iter()
        .any(|prefix| {
            route_tail
                .strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty())
        })
}

pub(crate) fn claude_role_keyword(model: &str) -> Option<&'static str> {
    let normalized = model.to_ascii_lowercase();
    if normalized.contains("opus") {
        Some("opus")
    } else if normalized.contains("haiku") {
        Some("haiku")
    } else if normalized.contains("fable") {
        Some("fable")
    } else if normalized.contains("sonnet") {
        Some("sonnet")
    } else {
        None
    }
}

pub(crate) fn claude_role_rank(model: &str) -> usize {
    match claude_role_keyword(model) {
        Some("sonnet") => 0,
        Some("opus") => 1,
        Some("fable") => 2,
        Some("haiku") => 3,
        _ => 4,
    }
}

fn paths_from_dirs(normal_dir: PathBuf, threep_dir: PathBuf) -> DesktopPaths {
    let library = threep_dir.join(CONFIG_LIBRARY_DIR);
    DesktopPaths {
        normal_config_path: normal_dir.join(CONFIG_FILE),
        threep_config_path: threep_dir.join(CONFIG_FILE),
        meta_path: library.join("_meta.json"),
        profile_path: library.join(format!("{PROFILE_ID}.json")),
    }
}

#[cfg(any(target_os = "windows", test))]
fn pick_windows_claude_dir(local_app_data: &Path, threep: bool) -> Option<PathBuf> {
    let exact_name = if threep { "Claude-3p" } else { "Claude" };
    let exact = local_app_data.join(exact_name);
    if exact.exists() {
        return Some(exact);
    }
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(local_app_data)
        .ok()?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter(|path| {
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                return false;
            };
            name.starts_with("Claude") && name.contains("-3p") == threep
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

#[cfg(any(target_os = "linux", test))]
fn linux_config_dir_from_home(
    home: &Path,
    xdg_config_home: Option<&Path>,
    running_in_flatpak: bool,
) -> PathBuf {
    if running_in_flatpak {
        return home.join(".config");
    }
    xdg_config_home
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".config"))
}

pub(crate) fn current_paths() -> Result<DesktopPaths> {
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    #[cfg(target_os = "macos")]
    {
        let app_support = home.join("Library/Application Support");
        return Ok(paths_from_dirs(
            app_support.join("Claude"),
            app_support.join("Claude-3p"),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        let local_app_data = env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Local"));
        let normal_dir = pick_windows_claude_dir(&local_app_data, false)
            .unwrap_or_else(|| local_app_data.join("Claude"));
        let threep_dir = pick_windows_claude_dir(&local_app_data, true)
            .unwrap_or_else(|| local_app_data.join("Claude-3p"));
        return Ok(paths_from_dirs(normal_dir, threep_dir));
    }
    #[cfg(target_os = "linux")]
    {
        let xdg = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        let running_in_flatpak = Path::new("/.flatpak-info").is_file();
        let config_root = linux_config_dir_from_home(&home, xdg.as_deref(), running_in_flatpak);
        return Ok(paths_from_dirs(
            config_root.join("Claude"),
            config_root.join("Claude-3p"),
        ));
    }
    #[allow(unreachable_code)]
    Err(Error::Config(
        "Claude Desktop takeover is unsupported on this platform".into(),
    ))
}

pub(crate) fn inspect(expected_base_url: &str) -> Result<Inspection> {
    let paths = current_paths()?;
    let journal_file = journal_path(JOURNAL_NAME)?;
    inspect_at(&paths, &journal_file, expected_base_url)
}

fn inspect_at(
    paths: &DesktopPaths,
    journal_file: &Path,
    expected_base_url: &str,
) -> Result<Inspection> {
    let normal_cfg = read_json(&paths.normal_config_path)?.unwrap_or_else(|| json!({}));
    let threep_cfg = read_json(&paths.threep_config_path)?.unwrap_or_else(|| json!({}));
    let normal_mode = normal_cfg.get("deploymentMode").and_then(Value::as_str);
    let threep_mode = threep_cfg.get("deploymentMode").and_then(Value::as_str);

    let meta = read_json(&paths.meta_path)?.unwrap_or_else(|| json!({}));
    let active_id = meta
        .get("appliedId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let active_profile_name = active_id.as_deref().and_then(|id| {
        meta.get("entries")
            .and_then(Value::as_array)?
            .iter()
            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|entry| entry.get("name").and_then(Value::as_str))
            .map(str::to_owned)
    });
    let has_meta_entry = meta
        .get("entries")
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries
                .iter()
                .any(|entry| entry.get("id").and_then(Value::as_str) == Some(PROFILE_ID))
        });

    let profile = read_json(&paths.profile_path)?.unwrap_or_else(|| json!({}));
    let provider = profile.get("inferenceProvider").and_then(Value::as_str);
    let actual_base = profile
        .get("inferenceGatewayBaseUrl")
        .and_then(Value::as_str);
    let has_unsafe_models = profile
        .get("inferenceModels")
        .and_then(Value::as_array)
        .is_some_and(|models| {
            models.iter().any(|item| {
                item.as_str()
                    .or_else(|| item.get("name").and_then(Value::as_str))
                    .is_some_and(|name| !is_claude_safe_model_id(name))
            })
        });

    let configured = has_meta_entry || provider.is_some();
    let journal: Option<Journal> = read_journal(journal_file)?;
    let is_3p = normal_mode == Some("3p") && threep_mode == Some("3p");

    let (state, detail) = if active_id.as_deref() == Some(PROFILE_ID)
        && has_meta_entry
        && provider == Some("gateway")
        && actual_base.is_some()
    {
        if has_unsafe_models {
            (
                HarnessConfigState::Conflict,
                Some(
                    "Claude Desktop profile 中存在不兼容的非 Claude 角色模型名，请重新应用接管"
                        .into(),
                ),
            )
        } else if !is_3p {
            (
                HarnessConfigState::Conflict,
                Some(
                    "Claude Desktop 主配置未处于 3P 部署模式，请重新保存或切换接管以同步配置"
                        .into(),
                ),
            )
        } else if actual_base == Some(expected_base_url) {
            (HarnessConfigState::Applied, None)
        } else if actual_base.is_some_and(is_local_claude_desktop_gateway_url) {
            (
                HarnessConfigState::PortMismatch,
                Some("Claude Desktop profile 指向旧的本地网关地址".into()),
            )
        } else {
            (
                HarnessConfigState::Conflict,
                Some("Claude Desktop profile 指向外部网关地址，与 CR BYOK 配置不一致".into()),
            )
        }
    } else if journal.is_some() {
        (
            HarnessConfigState::Conflict,
            Some("Claude Desktop 当前活动 profile 与 CR BYOK 配置不一致".into()),
        )
    } else {
        (HarnessConfigState::NotTakenOver, None)
    };

    Ok(Inspection {
        state,
        detail,
        active_profile_id: active_id,
        active_profile_name,
        configured,
    })
}

pub(crate) fn apply(spec: &ApplySpec) -> Result<bool> {
    let paths = current_paths()?;
    let journal_file = journal_path(JOURNAL_NAME)?;
    apply_at(&paths, &journal_file, spec)
}

fn inference_model_json(spec: &InferenceModelSpec) -> Value {
    let label = spec
        .label_override
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if spec.supports_1m || label.is_some() {
        let mut item = json!({ "name": spec.name });
        if let Some(label) = label {
            item["labelOverride"] = json!(label);
        }
        if spec.supports_1m {
            item["supports1m"] = json!(true);
            // Pair `supports1m` with `prefer1m` so Claude Desktop lists a single
            // menu item instead of duplicating a "(1M context window)" entry.
            item["prefer1m"] = json!(true);
        }
        item
    } else {
        Value::String(spec.name.clone())
    }
}

fn update_models(profile_obj: &mut serde_json::Map<String, Value>, spec: &ApplySpec) {
    if !spec.models.is_empty() {
        let mut sorted = spec.models.clone();
        sorted.sort_by(|a, b| {
            claude_role_rank(&a.name)
                .cmp(&claude_role_rank(&b.name))
                .then_with(|| a.name.cmp(&b.name))
        });
        sorted.dedup_by(|a, b| a.name == b.name);
        profile_obj.insert(
            "inferenceModels".to_owned(),
            Value::Array(sorted.iter().map(inference_model_json).collect()),
        );
    }
}

pub(super) fn refresh(spec: &ApplySpec, startup: bool) -> Result<bool> {
    let paths = current_paths()?;
    let path = journal_path(JOURNAL_NAME)?;
    let conflict = || Error::Config("Claude Desktop profile changed externally".into());
    let mut journal = read_journal::<Journal>(&path)?.ok_or_else(conflict)?;
    if inspect_at(&paths, &path, &journal.applied_base_url)?.state != HarnessConfigState::Applied {
        return Err(conflict());
    }
    let mut profile = read_object_or_empty(&paths.profile_path)?;
    if profile["inferenceGatewayApiKey"].as_str() != Some(spec.token.as_str())
        || journal
            .applied_profile
            .as_ref()
            .is_some_and(|v| v["inferenceModels"] != profile["inferenceModels"])
    {
        return Err(conflict());
    }
    if startup {
        profile["inferenceGatewayBaseUrl"] = json!(spec.base_url);
        journal.applied_base_url = spec.base_url.clone();
    }
    update_models(profile.as_object_mut().ok_or_else(conflict)?, spec);
    journal.applied_profile = Some(profile.clone());
    write_journal(&path, &journal)?;
    write_json_if_changed(&paths.profile_path, &profile)
}

fn apply_at(paths: &DesktopPaths, journal_file: &Path, spec: &ApplySpec) -> Result<bool> {
    for model in &spec.models {
        if !is_claude_safe_model_id(&model.name) {
            return Err(Error::Config(format!(
                "invalid Claude Desktop route model ID: {}",
                model.name
            )));
        }
    }

    let mut journal = match read_journal::<Journal>(journal_file)? {
        Some(mut existing) => {
            // Preserve pre-takeover snapshots while tracking the latest gateway URL
            // across port reconciliations so restore never fails on stale URLs.
            existing.applied_base_url = spec.base_url.clone();
            existing
        }
        None => Journal {
            normal_config_existed_before: paths.normal_config_path.exists(),
            normal_deployment_mode_before: read_json(&paths.normal_config_path)?
                .and_then(|mut cfg| cfg.as_object_mut()?.remove("deploymentMode")),
            config_existed_before: paths.threep_config_path.exists(),
            deployment_mode_before: read_json(&paths.threep_config_path)?
                .and_then(|mut cfg| cfg.as_object_mut()?.remove("deploymentMode")),
            meta_existed_before: paths.meta_path.exists(),
            applied_id_before: read_json(&paths.meta_path)?
                .and_then(|mut meta| meta.as_object_mut()?.remove("appliedId")),
            profile_before: read_optional_text(&paths.profile_path)?,
            applied_base_url: spec.base_url.clone(),
            applied_profile: None,
        },
    };

    let mut normal_config = read_object_or_empty(&paths.normal_config_path)?;
    normal_config["deploymentMode"] = json!("3p");

    let mut threep_config = read_object_or_empty(&paths.threep_config_path)?;
    threep_config["deploymentMode"] = json!("3p");

    let mut meta = read_object_or_empty(&paths.meta_path)?;
    if !meta["entries"].is_array() {
        meta["entries"] = json!([]);
    }
    let entries = meta["entries"]
        .as_array_mut()
        .expect("entries initialized as array");
    if let Some(entry) = entries
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(PROFILE_ID))
    {
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("name".to_owned(), json!(PROFILE_NAME));
        } else {
            *entry = json!({ "id": PROFILE_ID, "name": PROFILE_NAME });
        }
    } else {
        entries.push(json!({ "id": PROFILE_ID, "name": PROFILE_NAME }));
    }
    meta["appliedId"] = json!(PROFILE_ID);

    // Preserve user-adjusted preferences inside our profile (such as auto mode),
    // replacing only managed gateway keys and seeding policy defaults when absent.
    let mut profile = read_object_or_empty(&paths.profile_path)?;
    let profile_obj = profile
        .as_object_mut()
        .expect("profile initialized as object");
    for key in PROFILE_FLOOR_KEYS {
        profile_obj.remove(*key);
    }
    profile_obj
        .entry("coworkEgressAllowedHosts".to_owned())
        .or_insert_with(|| json!(["*"]));
    profile_obj
        .entry("disableDeploymentModeChooser".to_owned())
        .or_insert_with(|| json!(true));
    profile_obj.insert("inferenceProvider".to_owned(), json!("gateway"));
    profile_obj.insert("inferenceGatewayBaseUrl".to_owned(), json!(spec.base_url));
    profile_obj.insert("inferenceGatewayAuthScheme".to_owned(), json!("bearer"));
    profile_obj.insert("inferenceGatewayApiKey".to_owned(), json!(spec.token));
    update_models(profile_obj, spec);
    // Enable discovery so Claude Desktop enriches `inferenceModels` entries with
    // descriptions from our local `/v1/models` endpoint while keeping the menu
    // constrained to `inferenceModels`.
    profile_obj.insert("modelDiscoveryEnabled".to_owned(), json!(true));

    journal.applied_profile = Some(profile.clone());
    write_journal(journal_file, &journal)?;
    let mut changed = false;
    changed |= write_json_if_changed(&paths.normal_config_path, &normal_config)?;
    changed |= write_json_if_changed(&paths.threep_config_path, &threep_config)?;
    changed |= write_json_if_changed(&paths.profile_path, &profile)?;
    changed |= write_json_if_changed(&paths.meta_path, &meta)?;
    Ok(changed)
}

pub(crate) fn restore() -> Result<bool> {
    let paths = current_paths()?;
    let journal_file = journal_path(JOURNAL_NAME)?;
    restore_at(&paths, &journal_file)
}

fn restore_at(paths: &DesktopPaths, journal_file: &Path) -> Result<bool> {
    let Some(journal): Option<Journal> = read_journal(journal_file)? else {
        return Ok(false);
    };

    let current_meta = read_json(&paths.meta_path)?.unwrap_or_else(|| json!({}));
    let active_is_ours = current_meta.get("appliedId").and_then(Value::as_str) == Some(PROFILE_ID);
    let current_profile = read_json(&paths.profile_path)?.unwrap_or_else(|| json!({}));
    if active_is_ours {
        if let Some(actual_base) = current_profile
            .get("inferenceGatewayBaseUrl")
            .and_then(Value::as_str)
        {
            if actual_base != journal.applied_base_url
                && !is_local_claude_desktop_gateway_url(actual_base)
            {
                return Err(Error::Config(
                    "Claude Desktop profile changed after CR BYOK takeover. Restore it manually or reapply takeover."
                        .into(),
                ));
            }
        }
    }

    let mut changed = false;
    if active_is_ours {
        changed |= restore_deployment_mode(
            &paths.normal_config_path,
            journal.normal_deployment_mode_before,
            journal.normal_config_existed_before,
            false,
        )?;
        changed |= restore_deployment_mode(
            &paths.threep_config_path,
            journal.deployment_mode_before,
            journal.config_existed_before,
            true,
        )?;
    }
    changed |= restore_meta(
        &paths.meta_path,
        journal.applied_id_before,
        journal.meta_existed_before,
    )?;
    changed |= restore_profile(
        &paths.profile_path,
        journal.profile_before,
        journal.applied_profile,
    )?;
    remove_if_exists(journal_file)?;
    Ok(changed)
}

fn is_local_claude_desktop_gateway_url(url: &str) -> bool {
    let trimmed = url.trim().trim_end_matches('/');
    (trimmed.starts_with("http://127.0.0.1:") || trimmed.starts_with("http://localhost:"))
        && trimmed.ends_with("/harness/claude-desktop")
}

fn restore_deployment_mode(
    path: &Path,
    before: Option<Value>,
    existed_before: bool,
    clean_legacy_enterprise: bool,
) -> Result<bool> {
    let Some(mut object) = read_json(path)? else {
        return Ok(false);
    };
    let Some(fields) = object.as_object_mut() else {
        return Err(Error::Config(format!(
            "invalid Claude Desktop object {}",
            path.display()
        )));
    };
    match before {
        Some(value) => {
            fields.insert("deploymentMode".to_owned(), value);
        }
        None => {
            if existed_before {
                // Explicitly return to 1P when the config file already existed so
                // Claude Desktop never remains stuck in 3P mode after restart.
                fields.insert("deploymentMode".to_owned(), json!("1p"));
            } else {
                fields.remove("deploymentMode");
            }
        }
    }
    if clean_legacy_enterprise {
        if let Some(enterprise) = fields
            .get_mut("enterpriseConfig")
            .and_then(Value::as_object_mut)
        {
            for key in LEGACY_ENTERPRISE_GATEWAY_KEYS {
                enterprise.remove(*key);
            }
            if enterprise.is_empty() {
                fields.remove("enterpriseConfig");
            }
        }
    }
    if !existed_before && fields.is_empty() {
        return remove_if_exists_changed(path);
    }
    write_json_if_changed(path, &object)
}

fn restore_meta(
    path: &Path,
    applied_id_before: Option<Value>,
    existed_before: bool,
) -> Result<bool> {
    let Some(mut object) = read_json(path)? else {
        return Ok(false);
    };
    let Some(fields) = object.as_object_mut() else {
        return Err(Error::Config(format!(
            "invalid Claude Desktop object {}",
            path.display()
        )));
    };
    let mut first_remaining_id: Option<String> = None;
    let mut entries_empty = true;
    if let Some(entries) = fields.get_mut("entries").and_then(Value::as_array_mut) {
        entries.retain(|entry| entry.get("id").and_then(Value::as_str) != Some(PROFILE_ID));
        entries_empty = entries.is_empty();
        first_remaining_id = entries
            .iter()
            .find_map(|entry| entry.get("id").and_then(Value::as_str))
            .map(str::to_owned);
    }

    let current_applied = fields
        .get("appliedId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if current_applied.as_deref() == Some(PROFILE_ID) {
        match applied_id_before {
            Some(prev) => {
                fields.insert("appliedId".to_owned(), prev);
            }
            None => match first_remaining_id {
                Some(next_id) => {
                    fields.insert("appliedId".to_owned(), json!(next_id));
                }
                None => {
                    fields.remove("appliedId");
                }
            },
        }
    }

    let only_empty_entries = entries_empty
        && fields.get("appliedId").is_none()
        && fields.keys().all(|key| key == "entries");
    if !existed_before && only_empty_entries {
        return remove_if_exists_changed(path);
    }
    write_json_if_changed(path, &object)
}

fn restore_profile(path: &Path, before: Option<String>, applied: Option<Value>) -> Result<bool> {
    let Some(mut current) = read_json(path)? else {
        return Ok(false);
    };
    let Some(fields) = current.as_object_mut() else {
        return Ok(false);
    };
    let previous = before
        .as_deref()
        .map(serde_json::from_str::<Value>)
        .transpose()?;
    for &key in PROFILE_FLOOR_KEYS.iter().chain(PROFILE_SEED_KEYS) {
        if applied
            .as_ref()
            .is_some_and(|v| v.get(key) != fields.get(key))
        {
            continue;
        }
        if let Some(v) = previous.as_ref().and_then(|v| v.get(key)) {
            fields.insert(key.into(), v.clone());
        } else if PROFILE_FLOOR_KEYS.contains(&key) || applied.is_some() {
            fields.remove(key);
        }
    }
    if fields.is_empty() && before.is_none() {
        return remove_if_exists_changed(path);
    }
    if previous.as_ref() == Some(&current) {
        if let Some(raw) = before {
            atomic_write_text(path, &raw)?;
            return Ok(true);
        }
    }
    write_json_if_changed(path, &current)
}

fn read_json(path: &Path) -> Result<Option<Value>> {
    read_optional_text(path)?
        .map(|raw| {
            serde_json::from_str(&raw).map_err(|e| {
                Error::Config(format!(
                    "invalid Claude Desktop JSON {}: {e}",
                    path.display()
                ))
            })
        })
        .transpose()
}

fn read_object_or_empty(path: &Path) -> Result<Value> {
    match read_json(path)? {
        Some(value) if value.is_object() => Ok(value),
        Some(_) => Err(Error::Config(format!(
            "invalid Claude Desktop JSON object {}",
            path.display()
        ))),
        None => Ok(json!({})),
    }
}

fn write_json_if_changed(path: &Path, value: &Value) -> Result<bool> {
    let rendered = serde_json::to_string_pretty(value)?;
    if read_optional_text(path)?.as_deref() == Some(rendered.as_str()) {
        return Ok(false);
    }
    atomic_write_text(path, &rendered)?;
    Ok(true)
}

fn remove_if_exists_changed(path: &Path) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    remove_if_exists(path)?;
    Ok(true)
}

/// Returns the PIDs of currently running Claude Desktop main processes, or
/// `None` if process inspection is unavailable on this host.
pub(crate) fn running_pids() -> Option<Vec<u32>> {
    if cfg!(test) {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        return pgrep_exact_pids(&["Claude"]);
    }
    #[cfg(target_os = "linux")]
    {
        return pgrep_exact_pids(&["claude-desktop", "Claude"]);
    }
    #[cfg(target_os = "windows")]
    {
        return windows_claude_pids();
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn pgrep_exact_pids(names: &[&str]) -> Option<Vec<u32>> {
    let mut pids = Vec::new();
    let mut ran_any = false;
    for name in names {
        let output = std::process::Command::new("pgrep")
            .args(["-x", name])
            .output()
            .ok()?;
        ran_any = true;
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    if !pids.contains(&pid) {
                        pids.push(pid);
                    }
                }
            }
        } else if output.status.code() != Some(1) {
            return None;
        }
    }
    ran_any.then_some(pids)
}

#[cfg(target_os = "windows")]
fn windows_claude_pids() -> Option<Vec<u32>> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = r#"
$session = (Get-Process -Id $PID).SessionId
@(Get-Process -Name 'Claude' -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session } | Select-Object -ExpandProperty Id) -join "`n"
"#;
    let output = std::process::Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let pids = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect();
    Some(pids)
}

/// Returns true iff at least one PID observed when the config was written is
/// still alive in the current process list.
pub(crate) fn pids_still_running(recorded: &[u32], current: &[u32]) -> bool {
    !recorded.is_empty() && recorded.iter().any(|pid| current.contains(pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_env(root: &Path) -> (DesktopPaths, PathBuf) {
        let paths = paths_from_dirs(root.join("Claude"), root.join("Claude-3p"));
        let journal = root.join("journal.json");
        (paths, journal)
    }

    fn sample_spec(base_url: &str) -> ApplySpec {
        ApplySpec {
            base_url: base_url.into(),
            token: "secret-token".into(),
            models: vec![
                InferenceModelSpec {
                    name: SONNET_ROUTE_ID.into(),
                    label_override: Some("Model A (Provider)".into()),
                    supports_1m: true,
                },
                InferenceModelSpec {
                    name: OPUS_ROUTE_ID.into(),
                    label_override: Some("Model B (Provider)".into()),
                    supports_1m: false,
                },
                InferenceModelSpec {
                    name: CURRENT_HAIKU_ROUTE_ID.into(),
                    label_override: Some("Model C (Provider)".into()),
                    supports_1m: false,
                },
            ],
        }
    }

    #[test]
    fn validates_claude_safe_model_ids() {
        assert!(is_claude_safe_model_id("claude-sonnet-4-6"));
        assert!(is_claude_safe_model_id("claude-opus-5"));
        assert!(is_claude_safe_model_id("claude-haiku-4-5"));
        assert!(is_claude_safe_model_id("claude-fable-5"));
        assert!(is_claude_safe_model_id("anthropic/claude-sonnet-4-6"));

        assert!(!is_claude_safe_model_id("claude-sonnet-4-6[1m]"));
        assert!(!is_claude_safe_model_id("claude-sonnet-"));
        assert!(!is_claude_safe_model_id("deepseek-chat"));
        assert!(!is_claude_safe_model_id("claude-3-5-sonnet-20241022"));

        assert_eq!(
            published_haiku_route_id("claude-haiku-4-5-20251001"),
            LEGACY_HAIKU_ROUTE_ID
        );
        assert_eq!(
            published_haiku_route_id("claude-3-5-haiku"),
            LEGACY_HAIKU_ROUTE_ID
        );
        assert_eq!(published_haiku_route_id("gpt-5.4"), CURRENT_HAIKU_ROUTE_ID);
        assert_eq!(
            published_haiku_route_id("deepseek-chat"),
            CURRENT_HAIKU_ROUTE_ID
        );
    }

    #[test]
    fn apply_writes_both_normal_and_threep_configs_and_preserves_user_keys() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, journal) = test_env(dir.path());
        write_json_if_changed(
            &paths.normal_config_path,
            &json!({"mcpServers": {"fs": {"command": "npx"}}}),
        )
        .unwrap();
        write_json_if_changed(
            &paths.meta_path,
            &json!({"appliedId": "user-profile", "entries": [{"id": "user-profile", "name": "Mine"}]}),
        )
        .unwrap();

        let base = "http://127.0.0.1:15721/harness/claude-desktop";
        apply_at(&paths, &journal, &sample_spec(base)).unwrap();

        let normal = read_json(&paths.normal_config_path).unwrap().unwrap();
        assert_eq!(normal["deploymentMode"], "3p");
        assert_eq!(normal["mcpServers"]["fs"]["command"], "npx");

        let threep = read_json(&paths.threep_config_path).unwrap().unwrap();
        assert_eq!(threep["deploymentMode"], "3p");

        let profile = read_json(&paths.profile_path).unwrap().unwrap();
        assert_eq!(profile["inferenceProvider"], "gateway");
        assert_eq!(profile["inferenceGatewayBaseUrl"], base);
        assert_eq!(profile["inferenceGatewayAuthScheme"], "bearer");
        assert_eq!(profile["inferenceGatewayApiKey"], "secret-token");
        assert_eq!(profile["disableDeploymentModeChooser"], true);
        assert_eq!(profile["coworkEgressAllowedHosts"], json!(["*"]));
        assert_eq!(profile["modelDiscoveryEnabled"], true);
        assert_eq!(profile["inferenceModels"][0]["name"], SONNET_ROUTE_ID);
        assert_eq!(profile["inferenceModels"][0]["supports1m"], true);
        assert_eq!(profile["inferenceModels"][0]["prefer1m"], true);
        assert!(profile["inferenceModels"][1].get("supports1m").is_none());

        let inspection = inspect_at(&paths, &journal, base).unwrap();
        assert_eq!(inspection.state, HarnessConfigState::Applied);
        assert!(inspection.configured);
        assert_eq!(inspection.active_profile_id.as_deref(), Some(PROFILE_ID));

        // Detect port mismatch when service port changes, and verify re-apply + restore works.
        let new_base = "http://127.0.0.1:18888/harness/claude-desktop";
        let mismatch = inspect_at(&paths, &journal, new_base).unwrap();
        assert_eq!(mismatch.state, HarnessConfigState::PortMismatch);

        // Simulate user tweaking a custom setting in profile and tightening egress hosts.
        let mut edited_profile = read_json(&paths.profile_path).unwrap().unwrap();
        edited_profile["autoModeEnabled"] = json!(true);
        edited_profile["coworkEgressAllowedHosts"] = json!(["api.example.com"]);
        write_json_if_changed(&paths.profile_path, &edited_profile).unwrap();

        apply_at(&paths, &journal, &sample_spec(new_base)).unwrap();
        let updated_profile = read_json(&paths.profile_path).unwrap().unwrap();
        assert_eq!(updated_profile["autoModeEnabled"], true);
        assert_eq!(
            updated_profile["coworkEgressAllowedHosts"],
            json!(["api.example.com"])
        );
        assert_eq!(
            inspect_at(&paths, &journal, new_base).unwrap().state,
            HarnessConfigState::Applied
        );

        // Restore must revert normal config to 1p, clean up threep config, remove CR BYOK
        // from _meta.json entries, restore prior appliedId, and strip gateway secrets.
        restore_at(&paths, &journal).unwrap();

        let restored_normal = read_json(&paths.normal_config_path).unwrap().unwrap();
        assert_eq!(restored_normal["deploymentMode"], "1p");
        assert_eq!(restored_normal["mcpServers"]["fs"]["command"], "npx");
        assert!(!paths.threep_config_path.exists());

        let restored_meta = read_json(&paths.meta_path).unwrap().unwrap();
        assert_eq!(restored_meta["appliedId"], "user-profile");
        assert_eq!(
            restored_meta["entries"],
            json!([{"id": "user-profile", "name": "Mine"}])
        );

        // User-added custom key survives while all gateway secrets/fields are stripped.
        let restored_profile = read_json(&paths.profile_path).unwrap().unwrap();
        assert_eq!(restored_profile["autoModeEnabled"], true);
        assert!(restored_profile.get("inferenceGatewayApiKey").is_none());
        assert!(restored_profile.get("inferenceProvider").is_none());
        assert!(!journal.exists());
    }

    #[test]
    fn inspect_reports_conflict_when_normal_config_is_not_3p() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, journal) = test_env(dir.path());
        let base = "http://127.0.0.1:15721/harness/claude-desktop";
        apply_at(&paths, &journal, &sample_spec(base)).unwrap();

        write_json_if_changed(&paths.normal_config_path, &json!({"deploymentMode": "1p"})).unwrap();
        let inspection = inspect_at(&paths, &journal, base).unwrap();
        assert_eq!(inspection.state, HarnessConfigState::Conflict);
    }

    #[test]
    fn restore_removes_files_created_solely_by_takeover() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, journal) = test_env(dir.path());
        let base = "http://127.0.0.1:15721/harness/claude-desktop";
        apply_at(&paths, &journal, &sample_spec(base)).unwrap();
        restore_at(&paths, &journal).unwrap();

        assert!(!paths.normal_config_path.exists());
        assert!(!paths.threep_config_path.exists());
        assert!(!paths.meta_path.exists());
        assert!(!paths.profile_path.exists());
        assert!(!journal.exists());
    }

    #[test]
    fn linux_config_dir_handles_xdg_and_flatpak() {
        let home = Path::new("/home/tester");
        assert_eq!(
            linux_config_dir_from_home(home, Some(Path::new("/mnt/cfg")), false),
            PathBuf::from("/mnt/cfg")
        );
        assert_eq!(
            linux_config_dir_from_home(home, Some(Path::new("relative")), false),
            PathBuf::from("/home/tester/.config")
        );
        assert_eq!(
            linux_config_dir_from_home(home, Some(Path::new("/var/app/sandbox")), true),
            PathBuf::from("/home/tester/.config")
        );
    }

    #[test]
    fn pick_windows_claude_dir_prefers_exact_then_variant() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("ClaudeBeta")).unwrap();
        std::fs::create_dir_all(dir.path().join("ClaudeBeta-3p")).unwrap();
        assert_eq!(
            pick_windows_claude_dir(dir.path(), false),
            Some(dir.path().join("ClaudeBeta"))
        );
        assert_eq!(
            pick_windows_claude_dir(dir.path(), true),
            Some(dir.path().join("ClaudeBeta-3p"))
        );

        std::fs::create_dir_all(dir.path().join("Claude")).unwrap();
        assert_eq!(
            pick_windows_claude_dir(dir.path(), false),
            Some(dir.path().join("Claude"))
        );
    }

    #[test]
    fn apply_and_restore_report_whether_files_changed() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, journal) = test_env(dir.path());
        let base = "http://127.0.0.1:15721/harness/claude-desktop";

        assert!(apply_at(&paths, &journal, &sample_spec(base)).unwrap());
        // Re-applying identical config is a no-op and must not mark restart required.
        assert!(!apply_at(&paths, &journal, &sample_spec(base)).unwrap());

        // Changing gateway URL or models marks config changed again.
        let base2 = "http://127.0.0.1:18888/harness/claude-desktop";
        assert!(apply_at(&paths, &journal, &sample_spec(base2)).unwrap());
        assert!(!apply_at(&paths, &journal, &sample_spec(base2)).unwrap());

        // First restore reverts files; second restore is a no-op.
        assert!(restore_at(&paths, &journal).unwrap());
        assert!(!restore_at(&paths, &journal).unwrap());
    }

    #[test]
    fn pids_still_running_clears_after_process_exit_or_restart() {
        assert!(!pids_still_running(&[], &[100]));
        assert!(pids_still_running(&[100, 101], &[101, 200]));
        assert!(!pids_still_running(&[100, 101], &[200, 201]));
        assert!(!pids_still_running(&[100], &[]));
    }
}
