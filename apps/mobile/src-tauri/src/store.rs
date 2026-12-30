//! Persists the mobile app's Ed25519 identity and paired desktop computers.
use std::{collections::BTreeMap, fs, path::PathBuf};

use remote_link::DeviceIdentity;
use remote_protocol::LinkStateSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedComputer {
    pub device_id: String,
    pub name: String,
    #[serde(default)]
    pub direct_only: bool,
    #[serde(default)]
    pub relays: Vec<String>,
    #[serde(default)]
    pub addrs: Vec<String>,
    pub paired_at_ms: i64,
    pub last_connected_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedMobileState {
    #[cfg(not(mobile))]
    secret_hex: Option<String>,
    #[serde(default)]
    cache_disabled: bool,
    #[serde(default)]
    computers: Vec<PairedComputer>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OfflineComputerCache {
    #[serde(default)]
    pub synced_ms: i64,
    #[serde(default)]
    pub recent: Vec<String>,
    pub state: Option<LinkStateSnapshot>,
    #[serde(default)]
    pub sessions: BTreeMap<String, Value>,
}

#[derive(Clone)]
pub struct MobileStore {
    dir: PathBuf,
    path: PathBuf,
    lock: std::sync::Arc<parking_lot::Mutex<()>>,
}

impl MobileStore {
    pub fn new(dir: PathBuf) -> Self {
        let path = dir.join("mobile_link.json");
        Self {
            dir,
            path,
            lock: Default::default(),
        }
    }

    fn cache_path(&self, device_id: &str) -> PathBuf {
        let safe: String = device_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(64)
            .collect();
        self.dir.join(format!("cache_{safe}.json"))
    }

    pub fn cache_enabled(&self) -> bool {
        !self.read_state().cache_disabled
    }

    pub fn configure_cache(&self, enabled: bool) -> Result<(), String> {
        let _guard = self.lock.lock();
        let mut state = self.read_state();
        state.cache_disabled = !enabled;
        self.write_state(&state)?;
        {
            for entry in fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("cache_")
                    && (name.ends_with(".json") || name.ends_with(".json.tmp"))
                {
                    fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    pub fn load_offline_cache(&self, device_id: &str) -> OfflineComputerCache {
        if !self.cache_enabled() {
            return OfflineComputerCache::default();
        }
        fs::read(self.cache_path(device_id))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_cached_state(&self, device_id: &str, state: &LinkStateSnapshot) {
        let _guard = self.lock.lock();
        if !self.cache_enabled()
            || !self
                .list_computers()
                .iter()
                .any(|c| c.device_id == device_id)
        {
            return;
        }
        let mut cache = self.load_offline_cache(device_id);
        cache.state = Some(state.clone());
        self.write_cache(device_id, cache);
    }

    pub fn save_cached_session(&self, device_id: &str, session_id: &str, mut view: Value) {
        if let Some(items) = view.get_mut("items").and_then(Value::as_array_mut) {
            if items.len() > 60 {
                let drain_count = items.len() - 60;
                items.drain(0..drain_count);
            }
            // Strip large inline base64 images from offline disk cache so cache_<id>.json stays
            // compact and never hits the 4 MiB write cap.
            for item in items.iter_mut() {
                if let Some(imgs) = item.get_mut("images").and_then(Value::as_array_mut) {
                    imgs.retain(|img| {
                        img.get("data_b64")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s.len() <= 64 * 1024)
                    });
                }
            }
        }
        let _guard = self.lock.lock();
        if !self.cache_enabled()
            || !self
                .list_computers()
                .iter()
                .any(|c| c.device_id == device_id)
        {
            return;
        }
        let mut cache = self.load_offline_cache(device_id);
        cache.recent.retain(|id| id != session_id);
        cache.recent.push(session_id.to_owned());
        view["synced_ms"] = serde_json::json!(now_ms());
        cache.sessions.insert(session_id.to_owned(), view);
        self.write_cache(device_id, cache);
    }

    fn write_cache(&self, device_id: &str, mut cache: OfflineComputerCache) {
        cache.synced_ms = now_ms();
        let _ = fs::create_dir_all(&self.dir);
        while let Ok(bytes) = serde_json::to_vec(&cache) {
            if cache.sessions.len() <= 25 && bytes.len() <= 4 * 1024 * 1024 {
                let path = self.cache_path(device_id);
                let tmp = path.with_extension("json.tmp");
                if fs::write(&tmp, bytes).is_ok() {
                    let _ = fs::rename(tmp, path);
                }
                return;
            }
            if cache.recent.is_empty() {
                let Some(snap) = cache.state.as_mut() else {
                    return;
                };
                if snap.sessions.is_empty() {
                    return;
                }
                snap.sessions.truncate(snap.sessions.len() / 2);
            } else {
                cache.sessions.remove(&cache.recent.remove(0));
            }
        }
    }

    #[cfg(mobile)]
    pub fn load_or_create_identity(&self) -> Result<DeviceIdentity, String> {
        #[cfg(target_os = "android")]
        use android_native_keyring_store::Store;
        #[cfg(target_os = "ios")]
        use apple_native_keyring_store::protected::Store;
        keyring_core::set_default_store(Store::new().map_err(|e| e.to_string())?);
        let entry = keyring_core::Entry::new("dev.crbyok.mobile", "remote-identity")
            .map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(secret) => DeviceIdentity::from_secret_hex(&secret).map_err(|e| e.to_string()),
            Err(keyring_core::Error::NoEntry) => {
                let id = DeviceIdentity::generate();
                entry
                    .set_password(&id.secret_hex())
                    .map_err(|e| e.to_string())?;
                self.configure_cache(false)?;
                self.write_state(&PersistedMobileState::default())?;
                Ok(id)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    #[cfg(not(mobile))]
    pub fn load_or_create_identity(&self) -> Result<DeviceIdentity, String> {
        let _guard = self.lock.lock();
        let mut state = self.read_state();
        if let Some(hex) = state.secret_hex.as_deref() {
            if let Ok(id) = DeviceIdentity::from_secret_hex(hex) {
                return Ok(id);
            }
        }
        let identity = DeviceIdentity::generate();
        state.secret_hex = Some(identity.secret_hex());
        self.write_state(&state)?;
        Ok(identity)
    }

    pub fn list_computers(&self) -> Vec<PairedComputer> {
        self.read_state().computers
    }

    pub fn upsert_computer(&self, computer: PairedComputer) -> Result<(), String> {
        let _guard = self.lock.lock();
        let mut state = self.read_state();
        if let Some(existing) = state
            .computers
            .iter_mut()
            .find(|c| c.device_id == computer.device_id)
        {
            *existing = computer;
        } else {
            state.computers.insert(0, computer);
        }
        self.write_state(&state)
    }

    pub fn remove_computer(&self, device_id: &str) -> Result<(), String> {
        let _guard = self.lock.lock();
        let mut state = self.read_state();
        state.computers.retain(|c| c.device_id != device_id);
        let path = self.cache_path(device_id);
        for file in [&path, &path.with_extension("json.tmp")] {
            if let Err(e) = fs::remove_file(file) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(e.to_string());
                }
            }
        }
        self.write_state(&state)
    }

    fn read_state(&self) -> PersistedMobileState {
        fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write_state(&self, state: &PersistedMobileState) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create mobile data dir: {e}"))?;
        }
        let encoded =
            serde_json::to_vec_pretty(state).map_err(|e| format!("serialize mobile state: {e}"))?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, encoded).map_err(|e| format!("write mobile state: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(tmp, &self.path).map_err(|e| e.to_string())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_evicts_least_recent_and_forgets_removed_computer() {
        let dir = std::env::temp_dir().join(DeviceIdentity::generate().device_id());
        let s = MobileStore::new(dir.clone());
        s.upsert_computer(PairedComputer {
            device_id: "pc".into(),
            name: "demo".into(),
            direct_only: true,
            relays: vec![],
            addrs: vec![],
            paired_at_ms: 0,
            last_connected_ms: None,
        })
        .unwrap();
        for i in (0..26).rev() {
            s.save_cached_session("pc", &i.to_string(), serde_json::json!({"items":[]}));
        }
        let c = s.load_offline_cache("pc");
        assert_eq!(c.sessions.len(), 25);
        assert!(!c.sessions.contains_key("25"));
        assert!(c.synced_ms > 0);
        s.configure_cache(false).unwrap();
        s.save_cached_session("pc", "a", serde_json::json!({}));
        assert!(!s.cache_path("pc").exists());
        s.configure_cache(true).unwrap();
        s.save_cached_session("pc", "a", serde_json::json!({}));
        let tmp = s.cache_path("pc").with_extension("json.tmp");
        fs::write(&tmp, b"partial").unwrap();
        s.remove_computer("pc").unwrap();
        assert!(!tmp.exists());
        assert!(!s.cache_path("pc").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
