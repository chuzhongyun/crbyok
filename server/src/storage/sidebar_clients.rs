//! Per-installation desktop navigation. Visibility never changes harness configuration.
use control_api::{HarnessClient, SidebarClientItem, SidebarClientsSettings};
use sqlx::SqlitePool;

use super::{now_ms, Store};
use crate::{Error, Result};

const KEY: &str = "desktop_sidebar_clients";

const SIDEBAR_CLIENTS: [HarnessClient; 4] = [
    HarnessClient::Cursor,
    HarnessClient::Codex,
    HarnessClient::ClaudeCode,
    HarnessClient::ClaudeDesktop,
];

fn defaults(pending: bool) -> SidebarClientsSettings {
    SidebarClientsSettings {
        pending,
        items: SIDEBAR_CLIENTS
            .into_iter()
            .map(|client| SidebarClientItem {
                client,
                visible: true,
            })
            .collect(),
    }
}

pub(super) async fn initialize(pool: &SqlitePool) -> Result<()> {
    sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO NOTHING")
        .bind(KEY).bind(serde_json::to_string(&defaults(true))?).bind(now_ms())
        .execute(pool).await?;
    Ok(())
}

fn validate(items: &[SidebarClientItem]) -> Result<()> {
    if items.len() != SIDEBAR_CLIENTS.len()
        || !SIDEBAR_CLIENTS
            .iter()
            .all(|id| items.iter().any(|item| item.client == *id))
    {
        return Err(Error::Config(
            "expected each sidebar client exactly once".into(),
        ));
    }
    Ok(())
}

impl Store {
    pub async fn sidebar_clients(&self) -> Result<SidebarClientsSettings> {
        let value = sqlx::query_scalar::<_, String>(
            "SELECT value_json FROM service_settings WHERE setting_key = ?",
        )
        .bind(KEY)
        .fetch_optional(&self.configuration_pool)
        .await?;
        let mut settings = match value {
            Some(value) => serde_json::from_str::<SidebarClientsSettings>(&value)?,
            None => defaults(false),
        };
        settings
            .items
            .retain(|item| SIDEBAR_CLIENTS.contains(&item.client));
        if settings.items.is_empty() {
            return Err(Error::Store("empty sidebar layout".into()));
        }
        for client in SIDEBAR_CLIENTS {
            if !settings.items.iter().any(|item| item.client == client) {
                settings.items.push(SidebarClientItem {
                    client,
                    visible: false,
                });
            }
        }
        validate(&settings.items)?;
        Ok(settings)
    }

    pub async fn set_sidebar_clients(
        &self,
        mut items: Vec<SidebarClientItem>,
    ) -> Result<SidebarClientsSettings> {
        items.retain(|item| SIDEBAR_CLIENTS.contains(&item.client));
        validate(&items)?;
        let settings = SidebarClientsSettings {
            pending: false,
            items,
        };
        let _write = self.writes.lock().await;
        sqlx::query("INSERT INTO service_settings(setting_key, value_json, updated_at_ms) VALUES (?, ?, ?) ON CONFLICT(setting_key) DO UPDATE SET value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms")
            .bind(KEY).bind(serde_json::to_string(&settings)?).bind(now_ms())
            .execute(&self.configuration_pool).await?;
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sidebar_clients_persist_order_and_empty_selection_across_runtime_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}/config.db", dir.path().display());
        let open = || Store::connect_databases(&url, "sqlite::memory:");
        let store = open().await.unwrap();
        let mut settings = store.sidebar_clients().await.unwrap();
        assert!(settings.pending);
        assert_eq!(settings.items.len(), SIDEBAR_CLIENTS.len());
        settings.items.reverse();
        for item in &mut settings.items {
            item.visible = false;
        }
        settings.pending = false;
        store
            .set_sidebar_clients(settings.items.clone())
            .await
            .unwrap();
        drop(store);
        let store = open().await.unwrap();
        assert_eq!(store.sidebar_clients().await.unwrap(), settings);
        assert!(store
            .set_sidebar_clients(vec![settings.items[0].clone(); 3])
            .await
            .is_err());
        assert_eq!(store.sidebar_clients().await.unwrap(), settings);
        sqlx::query("DELETE FROM service_settings WHERE setting_key = ?")
            .bind(KEY)
            .execute(store.configuration_pool())
            .await
            .unwrap();
        drop(store);
        let existing = open().await.unwrap();
        assert_eq!(existing.sidebar_clients().await.unwrap(), defaults(false));
        assert!(defaults(true).items.iter().all(|item| item.visible));
        assert!(defaults(false).items.iter().all(|item| item.visible));
        // Desktop is managed independently.
        let legacy_four = serde_json::json!({
            "pending": false,
            "items": [
                {"client": "cursor", "visible": true},
                {"client": "codex", "visible": true},
                {"client": "claude_code", "visible": true},
                {"client": "claude_desktop", "visible": true}
            ]
        })
        .to_string();
        sqlx::query("INSERT INTO service_settings VALUES (?, ?, 1)")
            .bind(KEY)
            .bind(legacy_four)
            .execute(existing.configuration_pool())
            .await
            .unwrap();
        let normalized = existing.sidebar_clients().await.unwrap();
        assert_eq!(normalized.items.len(), 4);
        assert!(normalized
            .items
            .iter()
            .any(|item| item.client == HarnessClient::ClaudeDesktop));
        sqlx::query("UPDATE service_settings SET value_json = 'invalid' WHERE setting_key = ?")
            .bind(KEY)
            .execute(existing.configuration_pool())
            .await
            .unwrap();
        assert!(existing.sidebar_clients().await.is_err());
    }
}
