//! Explicit list overrides never grant access to a model.
use super::Store;
use crate::{Error, Result};
use control_api::ModelDisplaySettings;
const KEY: &str = "model_display";
impl Store {
    pub async fn model_display(&self) -> Result<ModelDisplaySettings> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value_json FROM service_settings WHERE setting_key=?")
                .bind(KEY)
                .fetch_optional(&self.configuration_pool)
                .await?;
        Ok(value
            .map(|v| serde_json::from_str(&v))
            .transpose()?
            .unwrap_or_default())
    }
    pub async fn set_model_display(
        &self,
        mut input: ModelDisplaySettings,
    ) -> Result<ModelDisplaySettings> {
        let mut seen = std::collections::HashSet::new();
        if input.items.iter().any(|r| {
            r.model_id.is_empty()
                || r.model_id.len() > 2048
                || !seen.insert((&r.model_id, r.client))
        }) {
            return Err(Error::Config(
                "Invalid or duplicate model display rule".into(),
            ));
        }
        let _guard = self.writes.lock().await;
        if self.model_display().await?.revision != input.revision {
            return Err(Error::Config(
                "Model display settings changed. Refresh before saving.".into(),
            ));
        }
        input.revision = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO service_settings(setting_key,value_json,updated_at_ms) VALUES (?,?,?) ON CONFLICT(setting_key) DO UPDATE SET value_json=excluded.value_json,updated_at_ms=excluded.updated_at_ms").bind(KEY).bind(serde_json::to_string(&input)?).bind(super::now_ms()).execute(&self.configuration_pool).await?;
        Ok(input)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn per_client_display_rejects_stale_and_duplicate_rules() {
        let store = Store::connect_databases("sqlite::memory:", "sqlite::memory:")
            .await
            .unwrap();
        let mut rules = store.model_display().await.unwrap();
        rules.items.push(control_api::ModelDisplayItem {
            model_id: "plugin:p/chat/m".into(),
            client: control_api::HarnessClient::Cursor,
            shown: false,
        });
        let saved = store.set_model_display(rules.clone()).await.unwrap();
        assert!(store.set_model_display(rules).await.is_err());
        let mut duplicate = saved.clone();
        duplicate.items.push(duplicate.items[0].clone());
        assert!(store.set_model_display(duplicate).await.is_err());
        assert_eq!(store.model_display().await.unwrap(), saved);
    }
}
