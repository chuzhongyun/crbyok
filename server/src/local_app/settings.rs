//! Reversibly applies Cursor's flat JSONC settings, with a durable write-ahead journal.
#[cfg(any(windows, test))]
pub(super) mod local_loop;

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{config, Error, Result};

const LEGACY_KERBEROS_SPN_KEY: &str = "http.proxyKerberosServicePrincipal";
const SSE_DISABLED: &str = "cursor.general.disableHttp1SSE";
const KEYS: [&str; 7] = [
    "http.proxy",
    LEGACY_KERBEROS_SPN_KEY,
    SSE_DISABLED,
    "http.proxySupport",
    "cursor.general.disableHttp2",
    "http.experimental.systemCertificatesV2",
    "cursorAgentHost.remoteInferenceRoute",
];
const APPLIED_KEYS: [&str; 5] = [
    "http.proxy",
    "http.proxySupport",
    "cursor.general.disableHttp2",
    "http.experimental.systemCertificatesV2",
    "cursorAgentHost.remoteInferenceRoute",
];
const UPDATE_MODE_KEY: &str = "update.mode";
const CONFLICT_PREFIX: &str = "Cursor proxy settings conflict: ";

// The journal and settings form one transaction even when different harness
// instances call this module. Reads take the same lock to avoid partial state.
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

/// Lets the harness pause takeover without depending on the error's full text.
pub(crate) fn is_conflict(error: &Error) -> bool {
    matches!(error, Error::Config(message) if message.starts_with(CONFLICT_PREFIX))
}

fn conflict(detail: impl std::fmt::Display) -> Error {
    Error::Config(format!(
        "{CONFLICT_PREFIX}{detail}. Disable takeover to restore untouched settings before enabling it again"
    ))
}

// http.noProxy belongs entirely to the user. Cursor is the only target, so no
// additional bypass entries are needed or added.
// http.proxyKerberosServicePrincipal is no longer written (kept in KEYS only
// for lossless cleanup/restore of legacy takeover journals).
fn managed_values(proxy_url: &str, native: bool) -> BTreeMap<String, Value> {
    let mut values = BTreeMap::from([
        (APPLIED_KEYS[0].into(), Value::String(proxy_url.into())),
        (APPLIED_KEYS[1].into(), Value::String("on".into())),
        (APPLIED_KEYS[2].into(), Value::Bool(true)),
        (APPLIED_KEYS[3].into(), Value::Bool(true)),
        // Force Remote-SSH / WSL / DevContainer agent-host-daemon to relay inference
        // back through the local Cursor window's http.proxy (CR BYOK) instead of
        // dialing api2.cursor.sh directly from the remote host.
        (APPLIED_KEYS[4].into(), Value::String("always".into())),
    ]);
    if native {
        values.remove(APPLIED_KEYS[2]);
    } else {
        // disableHttp2 alone can select long polling when SSE was disabled.
        values.insert(SSE_DISABLED.into(), Value::Bool(false));
    }
    values
}

fn path() -> Result<PathBuf> {
    let home = dirs::home_dir()
        .ok_or_else(|| Error::Config("cannot resolve user home directory".into()))?;
    match std::env::consts::OS {
        "macos" => Ok(home.join("Library/Application Support/Cursor/User/settings.json")),
        "windows" => Ok(std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
            .join("Cursor/User/settings.json")),
        "linux" => Ok(std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
            .join("Cursor/User/settings.json")),
        platform => Err(Error::Config(format!(
            "Cursor settings are unsupported on {platform}"
        ))),
    }
}

#[derive(Clone)]
struct SettingsFiles {
    settings: PathBuf,
    journal: PathBuf,
}

impl SettingsFiles {
    fn managed() -> Result<Self> {
        Ok(Self {
            settings: path()?,
            journal: config::managed_data_dir()?.join("settings-journal.json"),
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct AppliedSettings {
    text: String,
    values: BTreeMap<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct SettingsJournal {
    // None is an absent file; Some("") is an existing empty file.
    original_text: Option<String>,
    // A missing map entry is an absent property, distinct from Value::Null.
    before: BTreeMap<String, Value>,
    applied: Option<AppliedSettings>,
    // Written and synced before settings are replaced. Until the commit is
    // journaled, recovery accepts either the previous or pending application.
    pending: Option<AppliedSettings>,
    // Once reapplication incorporates unrelated user edits, even an exact match
    // with our latest text must restore selectively to retain those edits.
    restore_original: bool,
}

impl SettingsJournal {
    fn snapshots(&self) -> impl Iterator<Item = &AppliedSettings> {
        self.pending.iter().chain(self.applied.iter())
    }
}

fn read_text(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn read_journal(files: &SettingsFiles) -> Result<Option<SettingsJournal>> {
    let Some(text) = read_text(&files.journal)? else {
        return Ok(None);
    };
    let journal: SettingsJournal = serde_json::from_str(&text)
        .map_err(|error| Error::Config(format!("parse Cursor settings journal: {error}")))?;
    if journal.snapshots().next().is_none()
        || journal.snapshots().any(|snapshot| {
            snapshot.values.is_empty()
                || snapshot
                    .values
                    .keys()
                    .any(|key| !KEYS.contains(&key.as_str()))
        })
    {
        return Err(Error::Config("invalid Cursor settings journal".into()));
    }
    Ok(Some(journal))
}

fn write_journal(files: &SettingsFiles, journal: &SettingsJournal) -> Result<()> {
    atomic_write(&files.journal, &serde_json::to_vec(journal)?, None, || {
        Ok(())
    })
}

fn remove_journal(files: &SettingsFiles) -> Result<()> {
    match fs::remove_file(&files.journal) {
        Ok(()) => sync_parent(&files.journal),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        match fs::File::open(parent) {
            Ok(directory) => directory.sync_all()?,
            // Recovery may find that the user deleted the whole settings dir.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn create_parent(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::Config("settings path has no parent directory".into()))?;
    let missing: Vec<_> = parent.ancestors().take_while(|dir| !dir.exists()).collect();
    fs::create_dir_all(parent)?;
    for directory in missing.into_iter().rev() {
        sync_parent(directory)?;
    }
    // The managed data directory may have just been created by config.
    sync_parent(parent)
}

/// The temporary file is private from creation, unique, and on the destination
/// filesystem. Syncing data and the rename makes the journal durable before a
/// settings write starts. Validation runs after the slow write/sync work.
fn atomic_write(
    path: &Path,
    data: &[u8],
    permissions: Option<fs::Permissions>,
    validate: impl FnOnce() -> Result<()>,
) -> Result<()> {
    create_parent(path)?;
    let mut name = path
        .file_name()
        .ok_or_else(|| Error::Config("settings path has no file name".into()))?
        .to_os_string();
    name.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let temporary = path.with_file_name(name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // Only clean up after open succeeds: a create_new collision is not our file.
    let mut file = options.open(&temporary)?;
    let result = (|| {
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        validate()?;
        fs::rename(&temporary, path)?;
        sync_parent(path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn ensure_current(path: &Path, expected: Option<&str>) -> Result<()> {
    if read_text(path)?.as_deref() != expected {
        return Err(conflict("the settings file changed during the update"));
    }
    Ok(())
}

fn write_document(path: &Path, expected: Option<&str>, text: &str) -> Result<()> {
    let permissions = match fs::metadata(path) {
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    atomic_write(path, text.as_bytes(), permissions, || {
        ensure_current(path, expected)
    })
}

fn parse_root(text: &str) -> Result<CstRootNode> {
    let root = CstRootNode::parse(text, &jsonc_parser::ParseOptions::default())
        .map_err(|error| Error::Config(format!("parse Cursor settings JSONC: {error}")))?;
    if let Some(object) = root.object_value() {
        let properties = object.properties();
        for key in KEYS {
            if properties
                .iter()
                .filter(|property| property.decoded_name().as_deref() == Some(key))
                .count()
                > 1
            {
                return Err(Error::Config(format!(
                    "Cursor settings contains duplicate managed key {key}"
                )));
            }
        }
    }
    Ok(root)
}

// Cursor settings names are literal properties, including every dot.
fn property_value(object: &CstObject, key: &str) -> Option<Value> {
    object.get(key)?.value()?.to_serde_value()
}

fn set_property(object: &CstObject, key: &str, value: &Value) {
    if property_value(object, key).as_ref() == Some(value) {
        return;
    }
    match object.get(key) {
        Some(property) => property.set_value(to_input(value)),
        None => {
            object.append(key, to_input(value));
        }
    }
}

fn to_input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(flag) => CstInputValue::Bool(*flag),
        Value::Number(number) => CstInputValue::Number(number.to_string()),
        Value::String(text) => CstInputValue::String(text.clone()),
        Value::Array(items) => CstInputValue::Array(items.iter().map(to_input).collect()),
        Value::Object(entries) => CstInputValue::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), to_input(value)))
                .collect(),
        ),
    }
}

pub fn write_proxy_settings(proxy_url: &str, http2_preferred: bool) -> Result<()> {
    apply_settings(&SettingsFiles::managed()?, proxy_url, http2_preferred)
}

#[cfg(test)]
fn write_proxy_settings_in(files: &SettingsFiles, proxy_url: &str) -> Result<()> {
    apply_settings(files, proxy_url, false)
}

fn apply_settings(files: &SettingsFiles, proxy_url: &str, native: bool) -> Result<()> {
    let values = managed_values(proxy_url, native);
    let _lock = SETTINGS_LOCK.lock();
    let current = read_text(&files.settings)?;
    let existing = read_journal(files)?;
    let root = parse_root(current.as_deref().unwrap_or_default()).map_err(|error| {
        if existing.is_some() {
            conflict(error)
        } else {
            error
        }
    })?;
    let mut journal = if let Some(mut journal) = existing {
        let matched = root.object_value().and_then(|object| {
            journal
                .snapshots()
                .find(|snapshot| {
                    snapshot.values.iter().all(|(key, value)| {
                        (native && (key == APPLIED_KEYS[2] || key == SSE_DISABLED))
                            || property_value(&object, key).as_ref() == Some(value)
                    })
                })
                .cloned()
        });
        // A pending first write can fail/crash before settings are replaced.
        let never_applied = journal.applied.is_none() && current == journal.original_text;
        if matched.is_none() && !never_applied {
            let expected = journal
                .applied
                .as_ref()
                .or(journal.pending.as_ref())
                .unwrap();
            let changed: Vec<_> = expected
                .values
                .iter()
                .filter(|(key, value)| {
                    root.object_value()
                        .and_then(|object| property_value(&object, key))
                        .as_ref()
                        != Some(*value)
                })
                .map(|(key, _)| key.as_str())
                .collect();
            return Err(conflict(format!(
                "managed keys changed outside takeover ({})",
                changed.join(", ")
            )));
        }
        if let Some(snapshot) = &matched {
            if current.as_deref() != Some(snapshot.text.as_str()) {
                journal.restore_original = false;
            }
        }
        // A fully committed, unchanged application needs no journal/file writes.
        if journal.pending.is_none()
            && matched
                .as_ref()
                .is_some_and(|snapshot| snapshot.values == values)
        {
            return Ok(());
        }
        if let (Some(snapshot), Some(object)) = (&matched, root.object_value()) {
            // When upgrading an existing takeover journal to a newer managed key set,
            // capture any pre-existing user value for newly managed keys so restore is lossless.
            for key in KEYS {
                if !snapshot.values.contains_key(key) && values.contains_key(key) {
                    journal.before.remove(key);
                    if let Some(value) = property_value(&object, key) {
                        journal.before.insert(key.into(), value);
                    }
                }
            }
        }
        journal.applied = matched;
        journal.pending = None;
        journal
    } else {
        let before = root
            .object_value()
            .map(|object| {
                KEYS.iter()
                    .filter_map(|key| {
                        property_value(&object, key).map(|value| ((*key).into(), value))
                    })
                    .collect()
            })
            .unwrap_or_default();
        SettingsJournal {
            original_text: current.clone(),
            before,
            applied: None,
            pending: None,
            restore_original: true,
        }
    };
    let object = root
        .object_value_or_create()
        .ok_or_else(|| Error::Config("Cursor settings JSONC root is not an object".into()))?;

    // Clean up any retired managed keys (e.g. legacy Kerberos SPN) if they still
    // hold our previously applied value, restoring any pre-existing user value.
    if let Some(previous) = journal.applied.as_ref() {
        for (old_key, old_value) in &previous.values {
            if !values.contains_key(old_key)
                && property_value(&object, old_key).as_ref() == Some(old_value)
            {
                match journal.before.get(old_key) {
                    Some(original) => set_property(&object, old_key, original),
                    None => {
                        if let Some(property) = object.get(old_key) {
                            property.remove();
                        }
                    }
                }
            }
        }
    }
    for (key, value) in &values {
        set_property(&object, key, value);
    }
    let text = root.to_string();
    journal.pending = Some(AppliedSettings {
        text: text.clone(),
        values,
    });
    write_journal(files, &journal)?;
    if current.as_deref() != Some(text.as_str()) {
        write_document(&files.settings, current.as_deref(), &text)?;
    } else {
        ensure_current(&files.settings, current.as_deref())?;
    }
    journal.applied = journal.pending.take();
    write_journal(files, &journal)
}

/// Restores exact original bytes only when no user edits have been incorporated.
/// Otherwise, restores only flat properties still holding an applied value.
/// A failed restore leaves the journal available for a later recovery attempt.
pub fn clear_proxy_settings() -> Result<()> {
    #[cfg(windows)]
    local_loop::configure(false);
    clear_proxy_settings_in(&SettingsFiles::managed()?)
}

fn clear_proxy_settings_in(files: &SettingsFiles) -> Result<()> {
    let _lock = SETTINGS_LOCK.lock();
    let Some(journal) = read_journal(files)? else {
        return Ok(());
    };
    let current = read_text(&files.settings)?;
    if current != journal.original_text {
        if let Some(text) = current.as_deref() {
            if journal.restore_original && journal.snapshots().any(|snapshot| text == snapshot.text)
            {
                match journal.original_text.as_deref() {
                    Some(original) => write_document(&files.settings, Some(text), original)?,
                    None => {
                        ensure_current(&files.settings, Some(text))?;
                        fs::remove_file(&files.settings)?;
                    }
                }
            } else {
                let restored = restore_untouched_keys(text, &journal)?;
                if restored != text {
                    write_document(&files.settings, Some(text), &restored)?;
                }
            }
        }
    }
    // Also retries a directory sync if a previous restore renamed/deleted the
    // settings but failed before removing its journal. Missing files stay absent.
    sync_parent(&files.settings)?;
    remove_journal(files)
}

fn restore_untouched_keys(current: &str, journal: &SettingsJournal) -> Result<String> {
    let root = parse_root(current)?;
    let Some(object) = root.object_value() else {
        return Ok(current.into());
    };
    let mut kept_edits = Vec::new();
    for key in KEYS {
        if !journal
            .snapshots()
            .any(|snapshot| snapshot.values.contains_key(key))
        {
            continue;
        }
        let value = property_value(&object, key);
        if !journal
            .snapshots()
            .any(|snapshot| value.as_ref() == snapshot.values.get(key))
        {
            kept_edits.push(key);
            continue;
        }
        match journal.before.get(key) {
            Some(original) => set_property(&object, key, original),
            None => {
                if let Some(property) = object.get(key) {
                    property.remove();
                }
            }
        }
    }
    if !kept_edits.is_empty() {
        tracing::info!(
            keys = ?kept_edits,
            "kept user edits to Cursor settings keys changed during takeover"
        );
    }
    Ok(root.to_string())
}

pub fn settings_match(proxy_url: &str, http2_preferred: bool) -> Result<bool> {
    settings_match_at(&path()?, proxy_url, http2_preferred)
}

fn settings_match_at(settings_path: &Path, proxy_url: &str, http2_preferred: bool) -> Result<bool> {
    let _lock = SETTINGS_LOCK.lock();
    let Some(text) = read_text(settings_path)? else {
        return Ok(false);
    };
    let root = parse_root(&text)?;
    let Some(object) = root.object_value() else {
        return Ok(false);
    };
    Ok(managed_values(proxy_url, http2_preferred)
        .iter()
        .all(|(key, expected)| property_value(&object, key).as_ref() == Some(expected)))
}

/// Startup recovery uses the same transactional restore as an explicit stop.
pub fn clear_stale_managed_settings() -> Result<()> {
    clear_proxy_settings()
}

fn parse_raw_root(text: &str) -> Result<CstRootNode> {
    CstRootNode::parse(text, &jsonc_parser::ParseOptions::default())
        .map_err(|error| Error::Config(format!("parse Cursor settings JSONC: {error}")))
}

fn is_disabled_update_mode(value: Option<&Value>) -> bool {
    matches!(
        value,
        Some(Value::String(mode))
            if mode.eq_ignore_ascii_case("none") || mode.eq_ignore_ascii_case("manual")
    )
}

fn last_property_value(object: &CstObject, key: &str) -> Option<Value> {
    object
        .properties()
        .into_iter()
        .rev()
        .find(|property| property.decoded_name().as_deref() == Some(key))
        .and_then(|property| property.value()?.to_serde_value())
}

pub fn read_auto_update_enabled() -> Result<bool> {
    read_auto_update_enabled_at(&path()?)
}

fn read_auto_update_enabled_at(settings_path: &Path) -> Result<bool> {
    let _lock = SETTINGS_LOCK.lock();
    let Some(text) = read_text(settings_path)? else {
        return Ok(true);
    };
    let root = parse_raw_root(&text)?;
    let Some(object) = root.object_value() else {
        return Ok(true);
    };
    Ok(!is_disabled_update_mode(
        last_property_value(&object, UPDATE_MODE_KEY).as_ref(),
    ))
}

pub fn write_auto_update_enabled(enabled: bool) -> Result<()> {
    write_auto_update_enabled_in(&SettingsFiles::managed()?, enabled)
}

fn write_auto_update_enabled_in(files: &SettingsFiles, enabled: bool) -> Result<()> {
    let _lock = SETTINGS_LOCK.lock();
    let current = read_text(&files.settings)?;
    if enabled && current.is_none() {
        return Ok(());
    }
    let root = parse_raw_root(current.as_deref().unwrap_or_default())?;
    let changed = if enabled {
        let Some(object) = root.object_value() else {
            return Ok(());
        };
        let effective = last_property_value(&object, UPDATE_MODE_KEY);
        if is_disabled_update_mode(effective.as_ref()) {
            let matching: Vec<_> = object
                .properties()
                .into_iter()
                .filter(|property| property.decoded_name().as_deref() == Some(UPDATE_MODE_KEY))
                .collect();
            for property in matching {
                property.remove();
            }
            true
        } else {
            false
        }
    } else {
        let object = root
            .object_value_or_create()
            .ok_or_else(|| Error::Config("Cursor settings JSONC root is not an object".into()))?;
        let mut matching: Vec<_> = object
            .properties()
            .into_iter()
            .filter(|property| property.decoded_name().as_deref() == Some(UPDATE_MODE_KEY))
            .collect();
        if let Some(last) = matching.pop() {
            let mut mutated = false;
            for duplicate in matching {
                duplicate.remove();
                mutated = true;
            }
            let current_value = last.value().and_then(|value| value.to_serde_value());
            if current_value != Some(Value::String("none".into())) {
                last.set_value(CstInputValue::String("none".into()));
                mutated = true;
            }
            mutated
        } else {
            object.append(UPDATE_MODE_KEY, CstInputValue::String("none".into()));
            true
        }
    };
    if !changed {
        return Ok(());
    }
    let text = root.to_string();
    if current.as_deref() != Some(text.as_str()) {
        write_document(&files.settings, current.as_deref(), &text)?;
        // Never let a later proxy takeover restore overwrite this independent
        // auto-update edit by rolling back to original_text.
        if let Some(mut journal) = read_journal(files)? {
            if journal.restore_original {
                journal.restore_original = false;
                write_journal(files, &journal)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use serde_json::json;

    use super::*;

    const PROXY: &str = "http://127.0.0.1:58160";
    const NEW_PROXY: &str = "http://127.0.0.1:58161";
    const USER_SETTINGS: &str = r#"{
  // Editor basics
  "editor.fontSize": 13,
  "workbench.colorTheme": "Default Dark",

  /* Corporate proxy, set by IT */
  "http.proxy": "http://proxy.corp:3128",
  "http.noProxy" : [ "*.corp", /* keep bypass formatting */ "10.0.0.0/8", ]
}
"#;

    struct TempSettings {
        _dir: tempfile::TempDir,
        files: SettingsFiles,
    }

    impl TempSettings {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let files = SettingsFiles {
                settings: dir.path().join("Cursor/User/settings.json"),
                journal: dir.path().join("data/settings-journal.json"),
            };
            Self { _dir: dir, files }
        }

        fn write(&self, text: &str) {
            fs::create_dir_all(self.files.settings.parent().unwrap()).unwrap();
            fs::write(&self.files.settings, text).unwrap();
        }

        fn read(&self) -> String {
            fs::read_to_string(&self.files.settings).unwrap()
        }

        fn value(&self) -> Value {
            // Independent parser and flat serde lookup: CST helper mistakes
            // must not let a nested "http" object pass as Cursor settings.
            json5::from_str(&self.read()).unwrap()
        }

        fn journal(&self) -> SettingsJournal {
            read_journal(&self.files).unwrap().unwrap()
        }
    }

    fn assert_applied(value: &Value, proxy: &str) {
        assert_eq!(value.get("http.proxy"), Some(&json!(proxy)));
        assert_eq!(value.get(LEGACY_KERBEROS_SPN_KEY), None);
        assert_eq!(value.get("http.proxySupport"), Some(&json!("on")));
        assert_eq!(value.get("cursor.general.disableHttp2"), Some(&json!(true)));
        assert_eq!(
            value.get("http.experimental.systemCertificatesV2"),
            Some(&json!(true))
        );
        assert_eq!(
            value.get("cursorAgentHost.remoteInferenceRoute"),
            Some(&json!("always"))
        );
    }

    #[test]
    fn switching_protocol_preserves_external_edits_and_comments() {
        let settings = TempSettings::new();
        settings.write(
            r#"{// original
            "cursor.general.disableHttp2":true, "editor.fontSize": 16}"#,
        );
        apply_settings(&settings.files, PROXY, true).unwrap();
        settings.write(
            &settings
                .read()
                .replace("disableHttp2\":true", "disableHttp2\":false"),
        );
        assert_eq!(settings.value()[APPLIED_KEYS[2]], false);
        apply_settings(&settings.files, PROXY, false).unwrap();
        assert_eq!(settings.value()[APPLIED_KEYS[2]], true);
        apply_settings(&settings.files, PROXY, true).unwrap();
        assert_eq!(settings.value()[APPLIED_KEYS[2]], false);
        assert!(settings_match_at(&settings.files.settings, PROXY, true).unwrap());
        clear_proxy_settings_in(&settings.files).unwrap();
        assert_eq!(settings.value()[APPLIED_KEYS[2]], false);
        assert!(settings.read().contains("// original"));
    }

    #[test]
    fn native_run_releases_only_owned_protocol_value() {
        for original in [
            r#"{}"#,
            r#"{"cursor.general.disableHttp2":false}"#,
            r#"{"cursor.general.disableHttp1SSE":true}"#,
            r#"{"cursor.general.disableHttp2":true}"#,
        ] {
            let settings = TempSettings::new();
            settings.write(original);
            apply_settings(&settings.files, PROXY, false).unwrap();
            assert_eq!(settings.value()[SSE_DISABLED], false);
            apply_settings(&settings.files, PROXY, true).unwrap();
            let expected: Value = serde_json::from_str(original).unwrap();
            assert_eq!(
                settings.value().get(SSE_DISABLED),
                expected.get(SSE_DISABLED)
            );
            assert_eq!(
                settings.value().get(APPLIED_KEYS[2]),
                expected.get(APPLIED_KEYS[2])
            );
            clear_proxy_settings_in(&settings.files).unwrap();
            assert_eq!(settings.value(), expected);
        }
    }

    #[test]
    fn takeover_writes_literal_flat_keys_and_restores_original_bytes() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();

        let value = fixture.value();
        assert_applied(&value, PROXY);
        assert!(value.get("http").is_none());
        assert!(value.get("cursor").is_none());
        assert!(settings_match_at(&fixture.files.settings, PROXY, false).unwrap());
        assert!(!settings_match_at(&fixture.files.settings, NEW_PROXY, false).unwrap());
        assert_eq!(value["editor.fontSize"], 13);
        assert_eq!(value["http.noProxy"], json!(["*.corp", "10.0.0.0/8"]));
        let applied = fixture.read();
        assert!(applied.contains("// Editor basics"));
        assert!(applied.contains("/* Corporate proxy, set by IT */"));
        assert!(applied.contains(
            r#""http.noProxy" : [ "*.corp", /* keep bypass formatting */ "10.0.0.0/8", ]"#
        ));

        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
        assert!(!fixture.files.journal.exists());
    }

    #[test]
    fn nested_objects_are_not_cursor_setting_paths() {
        let fixture = TempSettings::new();
        fixture.write(
            r#"{"http.proxy":"user-proxy", "http":{"proxy":"http://127.0.0.1:58160"}, "cursor":{"general":{"disableHttp2":false}}}"#,
        );
        assert!(!settings_match_at(&fixture.files.settings, PROXY, false).unwrap());
        let original = fixture.value();
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        let value = fixture.value();
        assert_applied(&value, PROXY);
        assert_eq!(value["http"], original["http"]);
        assert_eq!(value["cursor"], original["cursor"]);
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.value(), original);
    }

    #[test]
    fn no_proxy_is_neither_created_nor_normalized() {
        for original in [
            "{}",
            r#"{"http.noProxy": null}"#,
            r#"{"http.noProxy": []}"#,
            r#"{"http.noProxy": "custom-user-value"}"#,
            r#"{"http.noProxy": ["*.corp", "localhost", "::1"]}"#,
        ] {
            let fixture = TempSettings::new();
            fixture.write(original);
            let before = fixture.value();
            write_proxy_settings_in(&fixture.files, PROXY).unwrap();
            assert_eq!(
                fixture.value().get("http.noProxy"),
                before.get("http.noProxy")
            );
            assert!(!fixture.journal().before.contains_key("http.noProxy"));
            assert!(!fixture
                .journal()
                .applied
                .unwrap()
                .values
                .contains_key("http.noProxy"));
            clear_proxy_settings_in(&fixture.files).unwrap();
            assert_eq!(fixture.read(), original);
        }
    }

    #[test]
    fn absent_and_empty_files_restore_differently() {
        for original in [None, Some(""), Some(" \r\n// empty settings\r\n")] {
            let fixture = TempSettings::new();
            if let Some(text) = original {
                fixture.write(text);
            }
            write_proxy_settings_in(&fixture.files, PROXY).unwrap();
            assert_eq!(fixture.journal().original_text.as_deref(), original);
            assert_applied(&fixture.value(), PROXY);
            clear_proxy_settings_in(&fixture.files).unwrap();
            assert_eq!(
                read_text(&fixture.files.settings).unwrap().as_deref(),
                original
            );
        }
    }

    #[test]
    fn selective_restore_distinguishes_absent_empty_string_and_null_properties() {
        let fixture = TempSettings::new();
        fixture.write(r#"{"http.proxy":null,"http.proxySupport":"","editor.fontSize":13}"#);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        fixture.write(
            &fixture
                .read()
                .replace("\"editor.fontSize\":13", "\"editor.fontSize\":16"),
        );
        clear_proxy_settings_in(&fixture.files).unwrap();
        let value = fixture.value();
        assert_eq!(value.get("http.proxy"), Some(&Value::Null));
        assert_eq!(value.get("http.proxySupport"), Some(&json!("")));
        assert!(value.get("http.proxyKerberosServicePrincipal").is_none());
        assert!(value.get("cursor.general.disableHttp2").is_none());
        assert!(value
            .get("http.experimental.systemCertificatesV2")
            .is_none());
        assert_eq!(value["editor.fontSize"], 16);
    }

    #[test]
    fn unrelated_edits_and_bypass_edits_survive_selective_restore() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        fixture.write(
            &fixture
                .read()
                .replace("\"editor.fontSize\": 13", "\"editor.fontSize\": 16")
                .replace("*.corp", "*.new-corp"),
        );
        clear_proxy_settings_in(&fixture.files).unwrap();
        let value = fixture.value();
        assert_eq!(value["editor.fontSize"], 16);
        assert_eq!(value["http.proxy"], "http://proxy.corp:3128");
        assert_eq!(value["http.noProxy"], json!(["*.new-corp", "10.0.0.0/8"]));
        assert!(value.get("http.proxySupport").is_none());
        assert!(fixture.read().contains("/* Corporate proxy, set by IT */"));
    }

    #[test]
    fn managed_external_edits_block_reapply_and_survive_restore() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        let root = parse_root(&fixture.read()).unwrap();
        root.object_value()
            .unwrap()
            .get("http.proxy")
            .unwrap()
            .set_value(CstInputValue::String("http://new-user-proxy:8080".into()));
        fixture.write(&root.to_string());
        let edited = fixture.read();
        let journal = fs::read(&fixture.files.journal).unwrap();
        for proxy in [PROXY, NEW_PROXY] {
            let error = write_proxy_settings_in(&fixture.files, proxy).unwrap_err();
            assert!(is_conflict(&error));
            assert!(error.to_string().contains("http.proxy"));
            assert_eq!(fixture.read(), edited);
            assert_eq!(fs::read(&fixture.files.journal).unwrap(), journal);
        }
        assert!(!settings_match_at(&fixture.files.settings, PROXY, false).unwrap());
        clear_proxy_settings_in(&fixture.files).unwrap();
        let value = fixture.value();
        assert_eq!(value["http.proxy"], "http://new-user-proxy:8080");
        assert!(value.get("http.proxySupport").is_none());
        assert!(value.get("http.proxyKerberosServicePrincipal").is_none());
        assert!(!fixture.files.journal.exists());
        assert!(!is_conflict(&Error::Config("other config error".into())));
    }

    #[test]
    fn deleting_a_managed_property_is_also_an_external_edit() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        let root = parse_root(&fixture.read()).unwrap();
        root.object_value()
            .unwrap()
            .get("http.proxy")
            .unwrap()
            .remove();
        fixture.write(&root.to_string());
        assert!(is_conflict(
            &write_proxy_settings_in(&fixture.files, PROXY).unwrap_err()
        ));
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert!(fixture.value().get("http.proxy").is_none());
    }

    #[test]
    fn repeated_apply_preserves_original_and_updates_the_port_snapshot() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        let first_journal = fs::read(&fixture.files.journal).unwrap();
        for _ in 0..3 {
            write_proxy_settings_in(&fixture.files, PROXY).unwrap();
            assert_eq!(fs::read(&fixture.files.journal).unwrap(), first_journal);
        }
        write_proxy_settings_in(&fixture.files, NEW_PROXY).unwrap();
        assert_applied(&fixture.value(), NEW_PROXY);
        let journal = fixture.journal();
        assert_eq!(journal.original_text.as_deref(), Some(USER_SETTINGS));
        assert_eq!(
            journal.before.get("http.proxy"),
            Some(&json!("http://proxy.corp:3128"))
        );
        assert!(journal.pending.is_none());
        let applied = journal.applied.unwrap();
        assert_eq!(applied.text, fixture.read());
        assert_eq!(applied.values["http.proxy"], NEW_PROXY);
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
    }

    #[test]
    fn reapplying_a_new_port_does_not_make_unrelated_edits_disappear_on_restore() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        fixture.write(
            &fixture
                .read()
                .replace("\"editor.fontSize\": 13", "\"editor.fontSize\": 16"),
        );
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        write_proxy_settings_in(&fixture.files, NEW_PROXY).unwrap();
        assert_applied(&fixture.value(), NEW_PROXY);
        assert!(!fixture.journal().restore_original);
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.value()["editor.fontSize"], 16);
        assert_eq!(fixture.value()["http.proxy"], "http://proxy.corp:3128");
    }

    #[test]
    fn stale_committed_journal_restores_the_original() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        // Startup calls the same fixture-capable restore path.
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
        assert!(!fixture.files.journal.exists());
        clear_proxy_settings_in(&fixture.files).unwrap();
    }

    #[test]
    fn pending_first_write_recovers_before_or_after_settings_replacement() {
        for original in [None, Some(""), Some(USER_SETTINGS)] {
            for replaced in [false, true] {
                let fixture = TempSettings::new();
                if let Some(text) = original {
                    fixture.write(text);
                }
                write_proxy_settings_in(&fixture.files, PROXY).unwrap();
                let mut journal = fixture.journal();
                journal.pending = journal.applied.take();
                write_journal(&fixture.files, &journal).unwrap();
                if !replaced {
                    match original {
                        Some(text) => fixture.write(text),
                        None => fs::remove_file(&fixture.files.settings).unwrap(),
                    }
                }
                clear_proxy_settings_in(&fixture.files).unwrap();
                assert_eq!(
                    read_text(&fixture.files.settings).unwrap().as_deref(),
                    original
                );
                assert!(!fixture.files.journal.exists());
            }
        }
    }

    #[test]
    fn pending_port_change_recovers_both_versions_and_preserves_later_edits() {
        for replaced in [false, true] {
            for edited in [false, true] {
                let fixture = TempSettings::new();
                fixture.write(USER_SETTINGS);
                write_proxy_settings_in(&fixture.files, PROXY).unwrap();
                let previous = fixture.journal().applied.unwrap();
                write_proxy_settings_in(&fixture.files, NEW_PROXY).unwrap();
                let mut journal = fixture.journal();
                journal.pending = journal.applied.take();
                let text = if replaced {
                    journal.pending.as_ref().unwrap().text.clone()
                } else {
                    previous.text.clone()
                };
                journal.applied = Some(previous);
                write_journal(&fixture.files, &journal).unwrap();
                fixture.write(&if edited {
                    text.replace("\"editor.fontSize\": 13", "\"editor.fontSize\": 16")
                } else {
                    text
                });
                clear_proxy_settings_in(&fixture.files).unwrap();
                if edited {
                    assert_eq!(fixture.value()["editor.fontSize"], 16);
                    assert_eq!(fixture.value()["http.proxy"], "http://proxy.corp:3128");
                } else {
                    assert_eq!(fixture.read(), USER_SETTINGS);
                }
                assert!(!fixture.files.journal.exists());
            }
        }
    }

    #[test]
    fn interrupted_first_apply_can_be_retried() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        let mut journal = fixture.journal();
        journal.pending = journal.applied.take();
        write_journal(&fixture.files, &journal).unwrap();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, NEW_PROXY).unwrap();
        assert_applied(&fixture.value(), NEW_PROXY);
        assert_eq!(
            fixture.journal().original_text.as_deref(),
            Some(USER_SETTINGS)
        );
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
    }

    #[test]
    fn invalid_settings_keep_the_journal_until_recovery_succeeds() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        let applied = fixture.read();
        fixture.write("{ invalid JSONC");
        assert!(is_conflict(
            &write_proxy_settings_in(&fixture.files, PROXY).unwrap_err()
        ));
        assert!(clear_proxy_settings_in(&fixture.files).is_err());
        assert!(fixture.files.journal.exists());
        assert_eq!(fixture.read(), "{ invalid JSONC");
        fixture.write(&applied);
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
    }

    #[test]
    fn deleted_settings_stay_deleted_during_recovery() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        fs::remove_file(&fixture.files.settings).unwrap();
        assert!(is_conflict(
            &write_proxy_settings_in(&fixture.files, PROXY).unwrap_err()
        ));
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert!(!fixture.files.settings.exists());
        assert!(!fixture.files.journal.exists());
    }

    #[test]
    fn duplicate_managed_keys_are_rejected_instead_of_hiding_effective_values() {
        let fixture = TempSettings::new();
        let original = r#"{"http.proxy":"one","http.proxy":"two"}"#;
        fixture.write(original);
        assert!(write_proxy_settings_in(&fixture.files, PROXY).is_err());
        assert_eq!(fixture.read(), original);
        assert!(!fixture.files.journal.exists());
    }

    #[test]
    fn an_external_edit_before_atomic_rename_aborts_without_overwriting_it() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        let edited = USER_SETTINGS.replace("13", "16");
        let result = atomic_write(&fixture.files.settings, b"replacement", None, || {
            fixture.write(&edited);
            ensure_current(&fixture.files.settings, Some(USER_SETTINGS))
        });
        assert!(is_conflict(&result.unwrap_err()));
        assert_eq!(fixture.read(), edited);
        assert_eq!(
            fs::read_dir(fixture.files.settings.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn atomic_writes_leave_preexisting_temp_files_untouched() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        let old_temp = fixture.files.settings.with_extension("json.tmp");
        fs::write(&old_temp, "unrelated temporary file").unwrap();
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        assert_eq!(
            fs::read_to_string(&old_temp).unwrap(),
            "unrelated temporary file"
        );
        assert_eq!(
            fs::read_dir(fixture.files.journal.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        clear_proxy_settings_in(&fixture.files).unwrap();
    }

    #[test]
    fn concurrent_applications_keep_one_original_snapshot() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        let files = Arc::new(fixture.files.clone());
        let barrier = Arc::new(Barrier::new(6));
        let threads: Vec<_> = (0..6)
            .map(|index| {
                let files = files.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    write_proxy_settings_in(&files, &format!("http://127.0.0.1:{}", 58160 + index))
                        .unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let journal = fixture.journal();
        assert_eq!(journal.original_text.as_deref(), Some(USER_SETTINGS));
        let proxy = fixture.value()["http.proxy"].as_str().unwrap().to_string();
        assert!(settings_match_at(&fixture.files.settings, &proxy, false).unwrap());
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
    }

    #[test]
    fn matching_is_read_only() {
        let fixture = TempSettings::new();
        assert!(!settings_match_at(&fixture.files.settings, PROXY, false).unwrap());
        assert!(!fixture.files.settings.exists());
        assert!(!fixture.files.journal.exists());
        fixture.write(USER_SETTINGS);
        assert!(!settings_match_at(&fixture.files.settings, PROXY, false).unwrap());
        assert_eq!(fixture.read(), USER_SETTINGS);
        assert!(!fixture.files.journal.exists());
    }

    #[cfg(unix)]
    struct ReadOnlyDirectory {
        path: PathBuf,
        permissions: fs::Permissions,
    }

    #[cfg(unix)]
    impl ReadOnlyDirectory {
        fn new(path: &Path) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let permissions = fs::metadata(path).unwrap().permissions();
            fs::set_permissions(path, fs::Permissions::from_mode(0o500)).unwrap();
            Self {
                path: path.into(),
                permissions,
            }
        }
    }

    #[cfg(unix)]
    impl Drop for ReadOnlyDirectory {
        fn drop(&mut self) {
            fs::set_permissions(&self.path, self.permissions.clone()).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn failed_settings_write_retains_a_retryable_pending_journal() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        let readonly = ReadOnlyDirectory::new(fixture.files.settings.parent().unwrap());
        assert!(write_proxy_settings_in(&fixture.files, PROXY).is_err());
        assert_eq!(fixture.read(), USER_SETTINGS);
        let journal = fixture.journal();
        assert!(journal.applied.is_none());
        assert!(journal.pending.is_some());
        assert_eq!(journal.original_text.as_deref(), Some(USER_SETTINGS));
        drop(readonly);
        write_proxy_settings_in(&fixture.files, NEW_PROXY).unwrap();
        assert_applied(&fixture.value(), NEW_PROXY);
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
    }

    #[cfg(unix)]
    #[test]
    fn failed_port_change_recovers_the_previously_applied_settings() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        let readonly = ReadOnlyDirectory::new(fixture.files.settings.parent().unwrap());
        assert!(write_proxy_settings_in(&fixture.files, NEW_PROXY).is_err());
        assert_applied(&fixture.value(), PROXY);
        let journal = fixture.journal();
        assert_eq!(journal.applied.unwrap().values["http.proxy"], PROXY);
        assert_eq!(journal.pending.unwrap().values["http.proxy"], NEW_PROXY);
        drop(readonly);
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
    }

    #[cfg(unix)]
    #[test]
    fn failed_restore_retains_the_journal_for_existing_and_created_files() {
        for original in [None, Some(USER_SETTINGS)] {
            let fixture = TempSettings::new();
            if let Some(text) = original {
                fixture.write(text);
            }
            write_proxy_settings_in(&fixture.files, PROXY).unwrap();
            let journal = fs::read(&fixture.files.journal).unwrap();
            let readonly = ReadOnlyDirectory::new(fixture.files.settings.parent().unwrap());
            assert!(clear_proxy_settings_in(&fixture.files).is_err());
            assert_eq!(fs::read(&fixture.files.journal).unwrap(), journal);
            assert_applied(&fixture.value(), PROXY);
            drop(readonly);
            clear_proxy_settings_in(&fixture.files).unwrap();
            assert_eq!(
                read_text(&fixture.files.settings).unwrap().as_deref(),
                original
            );
            assert!(!fixture.files.journal.exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn failed_journal_write_does_not_mutate_settings() {
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        fs::create_dir_all(fixture.files.journal.parent().unwrap()).unwrap();
        let readonly = ReadOnlyDirectory::new(fixture.files.journal.parent().unwrap());
        assert!(write_proxy_settings_in(&fixture.files, PROXY).is_err());
        assert_eq!(fixture.read(), USER_SETTINGS);
        assert!(!fixture.files.journal.exists());
        drop(readonly);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), USER_SETTINGS);
    }

    #[cfg(unix)]
    #[test]
    fn journals_are_private_and_existing_settings_permissions_are_preserved() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        fs::set_permissions(&fixture.files.settings, fs::Permissions::from_mode(0o640)).unwrap();
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        assert_eq!(
            fs::metadata(&fixture.files.journal)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(&fixture.files.settings)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(
            fs::metadata(&fixture.files.settings)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
    }

    #[test]
    fn auto_update_defaults_to_enabled_and_preserves_comments_and_other_settings() {
        let fixture = TempSettings::new();
        assert!(read_auto_update_enabled_at(&fixture.files.settings).unwrap());

        // Enabling when settings.json does not exist should not create a file.
        write_auto_update_enabled_in(&fixture.files, true).unwrap();
        assert!(!fixture.files.settings.exists());

        fixture.write(USER_SETTINGS);
        assert!(read_auto_update_enabled_at(&fixture.files.settings).unwrap());

        write_auto_update_enabled_in(&fixture.files, false).unwrap();
        assert!(!read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        let disabled_text = fixture.read();
        assert!(disabled_text.contains("// Editor basics"));
        assert!(disabled_text.contains("/* Corporate proxy, set by IT */"));
        assert!(disabled_text.contains(
            r#""http.noProxy" : [ "*.corp", /* keep bypass formatting */ "10.0.0.0/8", ]"#
        ));
        let value = fixture.value();
        assert_eq!(value["update.mode"], "none");
        assert_eq!(value["editor.fontSize"], 13);

        write_auto_update_enabled_in(&fixture.files, true).unwrap();
        assert!(read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        let enabled_text = fixture.read();
        assert!(enabled_text.contains("// Editor basics"));
        assert!(enabled_text.contains("/* Corporate proxy, set by IT */"));
        let value = fixture.value();
        assert!(value.get("update.mode").is_none());
        assert_eq!(value["editor.fontSize"], 13);
    }

    #[test]
    fn auto_update_reflects_external_edits_and_preserves_explicit_enabled_modes() {
        let fixture = TempSettings::new();
        fixture.write(r#"{"update.mode": "manual", "editor.fontSize": 14}"#);
        assert!(!read_auto_update_enabled_at(&fixture.files.settings).unwrap());

        write_auto_update_enabled_in(&fixture.files, true).unwrap();
        assert!(read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        assert!(fixture.value().get("update.mode").is_none());

        fixture.write(r#"{"update.mode": "start", "editor.fontSize": 14}"#);
        assert!(read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        write_auto_update_enabled_in(&fixture.files, true).unwrap();
        assert_eq!(fixture.value()["update.mode"], "start");

        // Duplicate keys follow JSON last-key-wins semantics on read and collapse on write.
        fixture.write(r#"{"update.mode": "default", "update.mode": "none"}"#);
        assert!(!read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        write_auto_update_enabled_in(&fixture.files, false).unwrap();
        assert_eq!(fixture.read().matches("update.mode").count(), 1);
        assert_eq!(fixture.value()["update.mode"], "none");
    }

    #[test]
    fn auto_update_is_independent_of_proxy_takeover_lifecycle() {
        // Case A: disable auto-update before enabling and disabling takeover.
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_auto_update_enabled_in(&fixture.files, false).unwrap();
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        assert!(!read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert!(!read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        assert_eq!(fixture.value()["update.mode"], "none");

        // Case B: enable takeover, then disable auto-update, re-apply port, then disable takeover.
        let fixture = TempSettings::new();
        fixture.write(USER_SETTINGS);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        write_auto_update_enabled_in(&fixture.files, false).unwrap();
        assert!(!fixture.journal().restore_original);
        write_proxy_settings_in(&fixture.files, NEW_PROXY).unwrap();
        assert_applied(&fixture.value(), NEW_PROXY);
        assert_eq!(fixture.value()["update.mode"], "none");
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.value()["update.mode"], "none");
        assert_eq!(fixture.value()["http.proxy"], "http://proxy.corp:3128");
        assert!(fixture.read().contains("// Editor basics"));

        // Case C: start with auto-update disabled, enable takeover, re-enable auto-update, disable takeover.
        let fixture = TempSettings::new();
        fixture.write(r#"{"update.mode": "none", "editor.fontSize": 13}"#);
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        write_auto_update_enabled_in(&fixture.files, true).unwrap();
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert!(read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        assert!(fixture.value().get("update.mode").is_none());
        assert_eq!(fixture.value()["editor.fontSize"], 13);

        // Case D: absent settings.json -> enable takeover -> disable auto-update -> disable takeover.
        let fixture = TempSettings::new();
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        write_auto_update_enabled_in(&fixture.files, false).unwrap();
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert!(fixture.files.settings.exists());
        assert!(!read_auto_update_enabled_at(&fixture.files.settings).unwrap());
        assert_eq!(fixture.value()["update.mode"], "none");
        assert!(fixture.value().get("http.proxy").is_none());
    }

    #[test]
    fn upgrades_legacy_five_key_journal_with_remote_inference_route_and_restores_cleanly() {
        let fixture = TempSettings::new();
        let original =
            r#"{"editor.fontSize": 13, "cursorAgentHost.remoteInferenceRoute": "never"}"#;
        fixture.write(original);

        // Simulate an existing 5-key journal written by an older CR BYOK release.
        let mut legacy_values = managed_values(PROXY, false);
        legacy_values.remove("cursorAgentHost.remoteInferenceRoute");
        let root = parse_root(original).unwrap();
        let object = root.object_value().unwrap();
        for (k, v) in &legacy_values {
            set_property(&object, k, v);
        }
        let legacy_text = root.to_string();
        fixture.write(&legacy_text);
        let legacy_journal = SettingsJournal {
            original_text: Some(original.into()),
            before: BTreeMap::new(),
            applied: Some(AppliedSettings {
                text: legacy_text,
                values: legacy_values,
            }),
            pending: None,
            restore_original: true,
        };
        write_journal(&fixture.files, &legacy_journal).unwrap();

        // Re-applying adds cursorAgentHost.remoteInferenceRoute = "always" without conflict.
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        assert_applied(&fixture.value(), PROXY);
        assert_eq!(
            fixture
                .journal()
                .before
                .get("cursorAgentHost.remoteInferenceRoute"),
            Some(&json!("never"))
        );

        // Disabling restores the user's pre-existing value cleanly.
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), original);
    }

    #[test]
    fn upgrades_legacy_journal_retiring_kerberos_spn_and_restores_cleanly() {
        let fixture = TempSettings::new();
        let original = r#"{"editor.fontSize": 13}"#;
        fixture.write(original);

        // Simulate a legacy journal that still managed http.proxyKerberosServicePrincipal.
        let mut legacy_values = managed_values(PROXY, false);
        legacy_values.insert("http.proxyKerberosServicePrincipal".into(), json!(""));
        let root = parse_root(original).unwrap();
        let object = root.object_value().unwrap();
        for (k, v) in &legacy_values {
            set_property(&object, k, v);
        }
        let legacy_text = root.to_string();
        fixture.write(&legacy_text);
        let legacy_journal = SettingsJournal {
            original_text: Some(original.into()),
            before: BTreeMap::new(),
            applied: Some(AppliedSettings {
                text: legacy_text,
                values: legacy_values,
            }),
            pending: None,
            restore_original: true,
        };
        write_journal(&fixture.files, &legacy_journal).unwrap();

        // Re-applying removes the retired Kerberos key without conflict.
        write_proxy_settings_in(&fixture.files, PROXY).unwrap();
        assert_applied(&fixture.value(), PROXY);
        assert!(fixture
            .value()
            .get("http.proxyKerberosServicePrincipal")
            .is_none());

        // Disabling restores the original file cleanly.
        clear_proxy_settings_in(&fixture.files).unwrap();
        assert_eq!(fixture.read(), original);
    }
}
