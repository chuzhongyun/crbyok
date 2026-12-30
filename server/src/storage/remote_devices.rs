//! Persists mobile remote-control settings, notification channels, desktop Ed25519 identity,
//! and paired mobile devices in `config.sqlite3` + `vault.enc`.
use control_api::HarnessClient;
use remote_link::{DeviceIdentity, RelayModeConfig, DEFAULT_DIRECT_UDP_PORT};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::{Error, Result};

use super::{now_ms, Store};

const REMOTE_CONTROL_SETTINGS_KEY: &str = "remote_control";
const REMOTE_NOTIFY_SETTINGS_KEY: &str = "remote_notify";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteRelayMode {
    #[default]
    Auto,
    Custom,
    DirectOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteControlSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub lan_discovery: bool,
    #[serde(default = "default_device_name")]
    pub device_name: String,
    #[serde(default)]
    pub relay_mode: RemoteRelayMode,
    #[serde(default)]
    pub custom_relay_url: String,
    #[serde(default = "default_direct_udp_port")]
    pub direct_udp_port: u16,
    #[serde(default)]
    pub public_address: String,
    #[serde(default = "default_exposed_clients")]
    pub exposed_clients: Vec<HarnessClient>,
}

fn default_true() -> bool {
    true
}

fn default_exposed_clients() -> Vec<HarnessClient> {
    vec![HarnessClient::Cursor]
}

fn default_direct_udp_port() -> u16 {
    DEFAULT_DIRECT_UDP_PORT
}

fn default_device_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(unix)]
        fn read(program: &str, args: &[&str]) -> Option<String> {
            let result = std::process::Command::new(program)
                .args(args)
                .output()
                .ok()?;
            result
                .status
                .success()
                .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
                .filter(|s| !s.is_empty())
        }
        #[cfg(target_os = "macos")]
        let name = read("/usr/sbin/scutil", &["--get", "ComputerName"])
            .or_else(|| read("/bin/hostname", &["-s"]));
        #[cfg(all(unix, not(target_os = "macos")))]
        let name = std::fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .or_else(|| read("hostname", &[]));
        #[cfg(not(unix))]
        let name = std::env::var("COMPUTERNAME").ok();
        name.filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| std::env::consts::OS.to_owned())
            .trim()
            .chars()
            .take(48)
            .collect()
    })
    .clone()
}

impl RemoteControlSettings {
    fn resolved(mut self) -> Self {
        if matches!(self.device_name.trim(), "" | "CR BYOK Desktop") {
            self.device_name = default_device_name();
        }
        self
    }
}

impl Default for RemoteControlSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            lan_discovery: true,
            device_name: default_device_name(),
            relay_mode: RemoteRelayMode::Auto,
            custom_relay_url: String::new(),
            direct_udp_port: DEFAULT_DIRECT_UDP_PORT,
            public_address: String::new(),
            exposed_clients: default_exposed_clients(),
        }
    }
}

impl RemoteControlSettings {
    pub fn to_relay_mode_config(&self) -> RelayModeConfig {
        match self.relay_mode {
            RemoteRelayMode::Auto => RelayModeConfig::Auto,
            RemoteRelayMode::Custom => RelayModeConfig::Custom {
                url: self.custom_relay_url.clone(),
            },
            RemoteRelayMode::DirectOnly => RelayModeConfig::DirectOnly {
                udp_port: self.direct_udp_port,
                public_address: (!self.public_address.trim().is_empty())
                    .then(|| self.public_address.trim().to_owned()),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteNotifyProvider {
    #[default]
    None,
    Bark,
    Ntfy,
    Webhook,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteNotifySettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub provider: RemoteNotifyProvider,
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default = "default_true")]
    pub notify_needs_input: bool,
    #[serde(default = "default_true")]
    pub notify_turn_done: bool,
    #[serde(default)]
    pub device_endpoints: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub show_title: bool,
    #[serde(default)]
    pub has_secret: bool,
}

impl Default for RemoteNotifySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: RemoteNotifyProvider::None,
            endpoint_url: String::new(),
            notify_needs_input: true,
            notify_turn_done: true,
            device_endpoints: Default::default(),
            show_title: false,
            has_secret: false,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RemoteNotifySettingsInput {
    pub enabled: bool,
    pub provider: RemoteNotifyProvider,
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default = "default_true")]
    pub notify_needs_input: bool,
    #[serde(default = "default_true")]
    pub notify_turn_done: bool,
    #[serde(default)]
    pub device_endpoints: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub show_title: bool,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub clear_secret: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteDeviceRecord {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub paired_at_ms: i64,
    pub last_seen_ms: Option<i64>,
}

impl Store {
    pub async fn remote_control_settings(&self) -> Result<RemoteControlSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(REMOTE_CONTROL_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        Ok(value
            .as_deref()
            .map(serde_json::from_str::<RemoteControlSettings>)
            .transpose()?
            .unwrap_or_default()
            .resolved())
    }

    pub async fn set_remote_control_settings(
        &self,
        mut input: RemoteControlSettings,
    ) -> Result<RemoteControlSettings> {
        input.device_name = input.device_name.trim().chars().take(48).collect();
        if input.device_name == default_device_name() {
            input.device_name.clear();
        }
        input.custom_relay_url = input
            .custom_relay_url
            .trim()
            .trim_end_matches('/')
            .to_owned();
        input.public_address = input.public_address.trim().to_owned();
        input.exposed_clients = HarnessClient::normalize(&input.exposed_clients)
            .into_iter()
            .filter(|c| matches!(c, HarnessClient::Cursor))
            .collect();

        if input.relay_mode == RemoteRelayMode::Custom {
            let parsed = url::Url::parse(&input.custom_relay_url)
                .map_err(|error| Error::Config(format!("invalid custom relay URL: {error}")))?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(Error::Config(
                    "custom relay URL must be an http:// or https:// base URL".into(),
                ));
            }
        }
        if input.relay_mode == RemoteRelayMode::DirectOnly
            && input.direct_udp_port != 0
            && input.direct_udp_port < 1024
        {
            return Err(Error::Config(
                "direct UDP port must be between 1024 and 65535".into(),
            ));
        }

        let value_json = serde_json::to_string(&input)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) \
             VALUES (?, ?, ?) \
             ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(REMOTE_CONTROL_SETTINGS_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        Ok(input.resolved())
    }

    pub async fn remote_notify_settings(&self) -> Result<RemoteNotifySettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(REMOTE_NOTIFY_SETTINGS_KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        let mut settings: RemoteNotifySettings = value
            .map(|raw| serde_json::from_str(&raw).map_err(Error::from))
            .transpose()?
            .unwrap_or_default();
        let has_secret = crate::secrets::get_blocking(
            self.secrets(),
            crate::secrets::REMOTE_NOTIFY_SECRET_ACCOUNT.to_owned(),
        )
        .await?
        .is_some_and(|v| !v.is_empty());
        settings.has_secret = has_secret;
        Ok(settings)
    }

    pub async fn remote_notify_secret(&self) -> Result<Option<String>> {
        crate::secrets::get_blocking(
            self.secrets(),
            crate::secrets::REMOTE_NOTIFY_SECRET_ACCOUNT.to_owned(),
        )
        .await
    }

    pub async fn set_remote_notify_settings(
        &self,
        input: RemoteNotifySettingsInput,
    ) -> Result<RemoteNotifySettings> {
        let endpoint_url = input.endpoint_url.trim().trim_end_matches('/').to_owned();
        for (id, url) in &input.device_endpoints {
            if self.get_remote_device(id).await?.is_none()
                || !url::Url::parse(url)
                    .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
            {
                return Err(Error::Config("invalid device notification target".into()));
            }
        }
        if input.enabled
            && input.provider != RemoteNotifyProvider::None
            && (input.device_endpoints.is_empty() || !endpoint_url.is_empty())
        {
            let parsed = url::Url::parse(&endpoint_url).map_err(|error| {
                Error::Config(format!("invalid notification endpoint URL: {error}"))
            })?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(Error::Config(
                    "notification endpoint URL must use http:// or https://".into(),
                ));
            }
        }
        if input.clear_secret {
            crate::secrets::delete_blocking(
                self.secrets(),
                crate::secrets::REMOTE_NOTIFY_SECRET_ACCOUNT.to_owned(),
            )
            .await?;
        } else if let Some(secret) = input.secret.filter(|s| !s.trim().is_empty()) {
            crate::secrets::set_blocking(
                self.secrets(),
                crate::secrets::REMOTE_NOTIFY_SECRET_ACCOUNT.to_owned(),
                secret.trim().to_owned(),
            )
            .await?;
        }

        let persisted = RemoteNotifySettings {
            enabled: input.enabled,
            provider: input.provider,
            endpoint_url,
            notify_needs_input: input.notify_needs_input,
            notify_turn_done: input.notify_turn_done,
            device_endpoints: input.device_endpoints,
            show_title: input.show_title,
            has_secret: false,
        };
        let value_json = serde_json::to_string(&persisted)?;
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO service_settings(setting_key, value_json, updated_at_ms) \
             VALUES (?, ?, ?) \
             ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms",
        )
        .bind(REMOTE_NOTIFY_SETTINGS_KEY)
        .bind(value_json)
        .bind(now_ms())
        .execute(&self.configuration_pool)
        .await?;
        self.remote_notify_settings().await
    }

    /// Loads or lazily generates and persists the desktop's long-lived Ed25519 identity
    /// in the encrypted master-key secret vault.
    pub async fn ensure_remote_identity(&self) -> Result<DeviceIdentity> {
        if let Some(existing) = crate::secrets::get_blocking(
            self.secrets(),
            crate::secrets::REMOTE_IDENTITY_KEY_ACCOUNT.to_owned(),
        )
        .await?
        {
            if let Ok(identity) = DeviceIdentity::from_secret_hex(&existing) {
                return Ok(identity);
            }
        }
        let generated = DeviceIdentity::generate();
        crate::secrets::set_blocking(
            self.secrets(),
            crate::secrets::REMOTE_IDENTITY_KEY_ACCOUNT.to_owned(),
            generated.secret_hex(),
        )
        .await?;
        Ok(generated)
    }

    pub async fn list_remote_devices(&self) -> Result<Vec<RemoteDeviceRecord>> {
        let rows = sqlx::query(
            "SELECT device_id, name, platform, paired_at_ms, last_seen_ms \
             FROM remote_devices \
             ORDER BY paired_at_ms DESC, device_id ASC",
        )
        .fetch_all(&self.configuration_pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| RemoteDeviceRecord {
                device_id: row.get("device_id"),
                name: row.get("name"),
                platform: row.get("platform"),
                paired_at_ms: row.get("paired_at_ms"),
                last_seen_ms: row.get("last_seen_ms"),
            })
            .collect())
    }

    pub async fn get_remote_device(&self, device_id: &str) -> Result<Option<RemoteDeviceRecord>> {
        let row = sqlx::query(
            "SELECT device_id, name, platform, paired_at_ms, last_seen_ms \
             FROM remote_devices \
             WHERE device_id = ?",
        )
        .bind(device_id)
        .fetch_optional(&self.configuration_pool)
        .await?;
        Ok(row.map(|row| RemoteDeviceRecord {
            device_id: row.get("device_id"),
            name: row.get("name"),
            platform: row.get("platform"),
            paired_at_ms: row.get("paired_at_ms"),
            last_seen_ms: row.get("last_seen_ms"),
        }))
    }

    pub async fn upsert_remote_device(
        &self,
        device_id: &str,
        name: &str,
        platform: &str,
    ) -> Result<RemoteDeviceRecord> {
        let now = now_ms();
        let clean_name: String = name.trim().chars().take(48).collect();
        let clean_name = if clean_name.is_empty() {
            "Mobile Device".to_owned()
        } else {
            clean_name
        };
        let normalized_platform = match platform.trim().to_ascii_lowercase().as_str() {
            "ios" => "ios",
            "android" => "android",
            "desktop" => "desktop",
            _ => "other",
        };
        let _write = self.writes.lock().await;
        sqlx::query(
            "INSERT INTO remote_devices(device_id, name, platform, paired_at_ms, last_seen_ms, created_at_ms, updated_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(device_id) DO UPDATE SET \
               name = excluded.name, \
               platform = excluded.platform, \
               last_seen_ms = excluded.last_seen_ms, \
               updated_at_ms = excluded.updated_at_ms",
        )
        .bind(device_id)
        .bind(&clean_name)
        .bind(normalized_platform)
        .bind(now)
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&self.configuration_pool)
        .await?;
        self.get_remote_device(device_id)
            .await?
            .ok_or_else(|| Error::Store("inserted remote device missing".into()))
    }

    pub async fn touch_remote_device(&self, device_id: &str, name: &str) -> Result<()> {
        let now = now_ms();
        let _write = self.writes.lock().await;
        sqlx::query(
            "UPDATE remote_devices SET name = ?, last_seen_ms = ?, updated_at_ms = ? WHERE device_id = ?",
        )
        .bind(name)
        .bind(now)
        .bind(now)
        .bind(device_id)
        .execute(&self.configuration_pool)
        .await?;
        Ok(())
    }

    pub async fn remove_remote_device(&self, device_id: &str) -> Result<bool> {
        let _write = self.writes.lock().await;
        let mut tx = self.configuration_pool.begin().await?;
        let raw = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(REMOTE_NOTIFY_SETTINGS_KEY)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(raw) = raw {
            let mut settings: RemoteNotifySettings = serde_json::from_str(&raw)?;
            if settings.device_endpoints.remove(device_id).is_some() {
                if settings.device_endpoints.is_empty() {
                    settings.enabled = false;
                }
                sqlx::query("UPDATE service_settings SET value_json = ?, updated_at_ms = ? WHERE setting_key = ?").bind(serde_json::to_string(&settings)?).bind(now_ms()).bind(REMOTE_NOTIFY_SETTINGS_KEY).execute(&mut *tx).await?;
            }
        }
        let result = sqlx::query("DELETE FROM remote_devices WHERE device_id = ?")
            .bind(device_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(result.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryVault;
    use std::sync::Arc;

    #[tokio::test]
    async fn remote_settings_identity_and_devices_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let db = format!("sqlite://{}", dir.path().join("test.db").display());
        let store = Store::connect_with_vault(&db, Arc::new(MemoryVault::default()))
            .await
            .unwrap();

        let id1 = store.ensure_remote_identity().await.unwrap();
        let id2 = store.ensure_remote_identity().await.unwrap();
        assert_eq!(id1.device_id(), id2.device_id());

        let saved = store
            .set_remote_control_settings(RemoteControlSettings {
                enabled: true,
                lan_discovery: true,
                device_name: "My Mac".into(),
                relay_mode: RemoteRelayMode::DirectOnly,
                custom_relay_url: String::new(),
                direct_udp_port: 47201,
                public_address: "home.example.com".into(),
                exposed_clients: vec![
                    HarnessClient::Codex,
                    HarnessClient::Cursor,
                    HarnessClient::Cursor,
                ],
            })
            .await
            .unwrap();
        assert_eq!(saved.exposed_clients, vec![HarnessClient::Cursor]);
        assert_eq!(store.remote_control_settings().await.unwrap(), saved);

        for old in ["", "  ", "CR BYOK Desktop"] {
            let automatic = store
                .set_remote_control_settings(RemoteControlSettings {
                    device_name: old.into(),
                    ..saved.clone()
                })
                .await
                .unwrap();
            assert_eq!(automatic.device_name, default_device_name());
            assert_eq!(store.remote_control_settings().await.unwrap(), automatic);
        }
        // Allowing empty exposed_clients pauses client exposure while keeping host/pairing intact.
        let paused = store
            .set_remote_control_settings(RemoteControlSettings {
                exposed_clients: Vec::new(),
                ..saved.clone()
            })
            .await
            .unwrap();
        assert!(paused.exposed_clients.is_empty());
        assert_eq!(store.remote_control_settings().await.unwrap(), paused);

        let notify = store
            .set_remote_notify_settings(RemoteNotifySettingsInput {
                enabled: true,
                provider: RemoteNotifyProvider::Bark,
                endpoint_url: "https://api.day.app/demo".into(),
                notify_needs_input: true,
                notify_turn_done: false,
                device_endpoints: Default::default(),
                show_title: false,
                secret: Some("tok-123".into()),
                clear_secret: false,
            })
            .await
            .unwrap();
        assert!(notify.has_secret);
        assert_eq!(
            store.remote_notify_secret().await.unwrap().as_deref(),
            Some("tok-123")
        );

        let dev = store
            .upsert_remote_device("aabbcc", "iPhone 16", "ios")
            .await
            .unwrap();
        assert_eq!(dev.device_id, "aabbcc");
        assert_eq!(store.list_remote_devices().await.unwrap().len(), 1);
        store
            .set_remote_notify_settings(RemoteNotifySettingsInput {
                enabled: true,
                provider: RemoteNotifyProvider::Ntfy,
                device_endpoints: [("aabbcc".into(), "https://example.com/phone".into())].into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(store.remove_remote_device("aabbcc").await.unwrap());
        let settings = store.remote_notify_settings().await.unwrap();
        assert!(!settings.enabled && settings.device_endpoints.is_empty());
        assert!(store.list_remote_devices().await.unwrap().is_empty());
    }
}
