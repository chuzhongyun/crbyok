//! Persists two-layer provider and enabled-model configuration.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    str::FromStr,
    sync::Arc,
};

use control_api::HarnessClient;
use sqlx::{Row, Sqlite, Transaction};

use crate::{
    model::{
        new_model_id, new_provider_id, new_secret_ref, normalize_model_input,
        normalize_provider_input, normalize_provider_model_input, normalize_provider_model_update,
        ModelConfig, ModelConfigInput, ModelType, ProviderConfig, ProviderConfigInput,
        ProviderModelConfig, ProviderModelInput, ProviderModelUpdateInput,
    },
    secrets::{self, provider_account, SecretVault},
    Error, Result,
};

use super::{now_ms, Store};

const PROVIDER_COLUMNS: &str = r#"
    id, sort_order, name, icon, enabled, enabled_clients_json, model_type, base_url, use_full_url, has_secret,
    openai_endpoint, openai_extra_params_enabled, openai_extra_params_json,
    custom_headers_enabled, custom_headers_json,
    anthropic_extra_params_enabled, anthropic_extra_params_json,
    discovered_models_json, discovered_at_ms, created_at_ms, updated_at_ms
"#;

const PROVIDER_MODEL_COLUMNS: &str = r#"
    id, provider_id, sort_order, image_generation, model_id, display_name, tooltip_data, visible_clients_json,
    reasoning_effort, supported_reasoning_levels_json, context_window_tokens, max_completion_tokens,
    anthropic_max_tokens, anthropic_thinking_effort, thinking_budget_tokens,
    preset_context, preset_effort, preset_fast,
    created_at_ms, updated_at_ms
"#;

const JOINED_MODEL_COLUMNS: &str = r#"
    pm.id AS id,
    pm.provider_id AS provider_id,
    pm.sort_order AS sort_order,
    pm.display_name AS display_name,
    p.name AS provider_name,
    p.icon AS provider_icon,
    p.enabled_clients_json AS provider_enabled_clients_json,
    pm.visible_clients_json AS model_visible_clients_json,
    p.model_type AS model_type,
    p.base_url AS base_url,
    p.use_full_url AS use_full_url,
    p.has_secret AS has_secret,
    pm.tooltip_data AS tooltip_data,
    pm.model_id AS model_id,
    pm.reasoning_effort AS reasoning_effort,
    p.openai_endpoint AS openai_endpoint,
    p.openai_extra_params_enabled AS openai_extra_params_enabled,
    p.openai_extra_params_json AS openai_extra_params_json,
    p.custom_headers_enabled AS custom_headers_enabled,
    p.custom_headers_json AS custom_headers_json,
    p.anthropic_extra_params_enabled AS anthropic_extra_params_enabled,
    p.anthropic_extra_params_json AS anthropic_extra_params_json,
    pm.context_window_tokens AS context_window_tokens,
    pm.max_completion_tokens AS max_completion_tokens,
    pm.anthropic_max_tokens AS anthropic_max_tokens,
    pm.anthropic_thinking_effort AS anthropic_thinking_effort,
    pm.thinking_budget_tokens AS thinking_budget_tokens,
    pm.preset_context AS preset_context,
    pm.preset_effort AS preset_effort,
    pm.preset_fast AS preset_fast,
    pm.created_at_ms AS created_at_ms,
    pm.updated_at_ms AS updated_at_ms
"#;

impl Store {
    /// The credential backend this store writes secrets to.
    pub(crate) fn secrets(&self) -> Arc<dyn SecretVault> {
        self.secrets.clone()
    }

    /// Reads the API key owned by a provider from the credential store.
    pub async fn provider_api_key(&self, provider_id: &str) -> Result<String> {
        let Some((secret_ref, has_secret)) = self.provider_secret_info(provider_id).await? else {
            return Err(Error::RunNotFound(format!("provider {provider_id}")));
        };
        if !has_secret {
            return Ok(String::new());
        }
        Ok(
            secrets::get_blocking(self.secrets(), provider_account(&secret_ref))
                .await?
                .unwrap_or_default(),
        )
    }

    /// Reads the API key for a saved model via its parent provider.
    pub async fn model_api_key(&self, model: &ModelConfig) -> Result<String> {
        if !model.has_secret {
            return Ok(String::new());
        }
        self.provider_api_key(&model.provider_id).await
    }

    /// Every stored provider credential, for log redaction.
    ///
    /// Diagnostics fail closed when this errors: a secret that is not loaded
    /// cannot be scrubbed from the exported log excerpt.
    pub async fn model_api_keys(&self) -> Result<Vec<String>> {
        let rows: Vec<(String, bool)> = sqlx::query_as(
            "SELECT secret_ref, has_secret FROM providers ORDER BY sort_order, name",
        )
        .fetch_all(&self.configuration_pool)
        .await?;
        let mut keys = Vec::new();
        for (secret_ref, has_secret) in rows {
            if !has_secret {
                continue;
            }
            let key = secrets::get_blocking(self.secrets(), provider_account(&secret_ref))
                .await?
                .filter(|key| !key.is_empty())
                .ok_or_else(|| {
                    crate::Error::Store("configured provider credential is missing".into())
                })?;
            keys.push(key);
        }
        Ok(keys)
    }

    async fn provider_secret_info(&self, id: &str) -> Result<Option<(String, bool)>> {
        Ok(
            sqlx::query_as("SELECT secret_ref, has_secret FROM providers WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.configuration_pool)
                .await?,
        )
    }

    // -------------------------------------------------------------------------
    // Provider-first CRUD
    // -------------------------------------------------------------------------

    pub async fn providers(&self) -> Result<Vec<ProviderConfig>> {
        let provider_query =
            format!("SELECT {PROVIDER_COLUMNS} FROM providers ORDER BY sort_order, name");
        let provider_rows = sqlx::query(&provider_query)
            .fetch_all(&self.configuration_pool)
            .await?;

        let model_query = format!(
            "SELECT {PROVIDER_MODEL_COLUMNS} FROM provider_models WHERE enabled = 1 ORDER BY sort_order, display_name"
        );
        let model_rows = sqlx::query(&model_query)
            .fetch_all(&self.configuration_pool)
            .await?;

        let mut models_by_provider: HashMap<String, Vec<ProviderModelConfig>> = HashMap::new();
        for row in model_rows {
            let model = provider_model_from_row(row)?;
            models_by_provider
                .entry(model.provider_id.clone())
                .or_default()
                .push(model);
        }

        let mut providers = Vec::with_capacity(provider_rows.len());
        for row in provider_rows {
            let mut provider = provider_from_row(row)?;
            provider.models = models_by_provider.remove(&provider.id).unwrap_or_default();
            providers.push(provider);
        }
        Ok(providers)
    }

    pub async fn provider(&self, id: &str) -> Result<Option<ProviderConfig>> {
        let query = format!("SELECT {PROVIDER_COLUMNS} FROM providers WHERE id = ?");
        let Some(row) = sqlx::query(&query)
            .bind(id)
            .fetch_optional(&self.configuration_pool)
            .await?
        else {
            return Ok(None);
        };
        let mut provider = provider_from_row(row)?;
        let model_query = format!(
            "SELECT {PROVIDER_MODEL_COLUMNS} FROM provider_models WHERE provider_id = ? AND enabled = 1 ORDER BY sort_order, display_name"
        );
        provider.models = sqlx::query(&model_query)
            .bind(id)
            .fetch_all(&self.configuration_pool)
            .await?
            .into_iter()
            .map(provider_model_from_row)
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(provider))
    }

    pub async fn create_provider(&self, input: &ProviderConfigInput) -> Result<ProviderConfig> {
        let input = normalize_provider_input(input)?;
        let local_chat = input.model_type == ModelType::OpenAi
            && input.openai_endpoint == "/v1/chat/completions"
            && url::Url::parse(&input.base_url).is_ok_and(|u| {
                u.scheme() == "http"
                    && u.port() == Some(11434)
                    && matches!(u.host_str(), Some("127.0.0.1" | "localhost"))
            });
        if input.api_key.is_none() && !local_chat {
            return Err(Error::Config("provider API key is required".into()));
        };
        let id = new_provider_id();
        let secret_ref = new_secret_ref();
        if let Some(api_key) = input.api_key.clone() {
            secrets::set_blocking(self.secrets(), provider_account(&secret_ref), api_key).await?;
        }

        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        let next_sort = if input.sort_order > 0 {
            input.sort_order
        } else {
            next_provider_sort_order(&mut transaction).await?
        };
        insert_provider(&mut transaction, &id, &secret_ref, &input, next_sort, now).await?;
        let mut seen = HashSet::new();
        for (index, model) in input.models.iter().enumerate() {
            if !seen.insert(model.model_id.clone()) {
                continue;
            }
            let model_row_id = new_model_id();
            insert_provider_model(
                &mut transaction,
                &model_row_id,
                &id,
                i64::try_from(index + 1).expect("model index fits i64"),
                model,
                now,
            )
            .await?;
        }
        transaction.commit().await?;
        self.provider(&id)
            .await?
            .ok_or_else(|| Error::Store(format!("created provider {id} vanished")))
    }

    pub async fn update_provider(
        &self,
        id: &str,
        input: &ProviderConfigInput,
    ) -> Result<ProviderConfig> {
        let current = self
            .provider(id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {id}")))?;
        let input = normalize_provider_input(input)?;
        if input.model_type != current.model_type
            && current.models.iter().any(|m| m.image_generation)
        {
            return Err(Error::Config(
                "Switch image models to chat before changing the provider protocol".into(),
            ));
        }

        let changed_origin = url::Url::parse(&current.base_url)
            .ok()
            .map(|url| url.origin())
            != url::Url::parse(&input.base_url)
                .ok()
                .map(|url| url.origin());
        if changed_origin
            && ((current.has_secret && input.credential_mutation().is_none())
                || (current.custom_headers_enabled
                    && input.custom_headers_enabled
                    && input.custom_headers == current.custom_headers
                    && input
                        .custom_headers
                        .as_object()
                        .is_some_and(|h| !h.is_empty())))
        {
            return Err(Error::Config(
                "changing provider origin requires new credentials and headers".into(),
            ));
        }
        let has_secret = match input.credential_mutation() {
            Some("") => {
                let (secret_ref, _) = self
                    .provider_secret_info(id)
                    .await?
                    .ok_or_else(|| Error::Store(format!("provider {id} has no secret ref")))?;
                secrets::delete_blocking(self.secrets(), provider_account(&secret_ref)).await?;
                false
            }
            Some(api_key) => {
                let (secret_ref, _) = self
                    .provider_secret_info(id)
                    .await?
                    .ok_or_else(|| Error::Store(format!("provider {id} has no secret ref")))?;
                secrets::set_blocking(
                    self.secrets(),
                    provider_account(&secret_ref),
                    api_key.to_owned(),
                )
                .await?;
                true
            }
            None => current.has_secret,
        };

        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        let sort_order = if input.sort_order > 0 {
            input.sort_order
        } else {
            current.sort_order
        };
        let discovered_json = if input.discovered_models.is_empty() {
            serde_json::to_string(&current.discovered_models)?
        } else {
            serde_json::to_string(&input.discovered_models)?
        };
        let result = sqlx::query(
            r#"UPDATE providers SET
                sort_order = ?, name = ?, icon = ?, enabled = ?, enabled_clients_json = ?, model_type = ?, base_url = ?, use_full_url = ?,
                has_secret = ?, openai_endpoint = ?,
                openai_extra_params_enabled = ?, openai_extra_params_json = ?,
                custom_headers_enabled = ?, custom_headers_json = ?,
                anthropic_extra_params_enabled = ?, anthropic_extra_params_json = ?,
                discovered_models_json = ?, updated_at_ms = ?
            WHERE id = ?"#,
        )
        .bind(sort_order)
        .bind(&input.name)
        .bind(&input.icon)
        .bind(input.enabled)
        .bind(serde_json::to_string(&input.enabled_clients)?)
        .bind(input.model_type.as_str())
        .bind(&input.base_url)
        .bind(input.use_full_url)
        .bind(has_secret)
        .bind(&input.openai_endpoint)
        .bind(input.openai_extra_params_enabled)
        .bind(serde_json::to_string(&input.openai_extra_params)?)
        .bind(input.custom_headers_enabled)
        .bind(serde_json::to_string(&input.custom_headers)?)
        .bind(input.anthropic_extra_params_enabled)
        .bind(serde_json::to_string(&input.anthropic_extra_params)?)
        .bind(discovered_json)
        .bind(now)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("provider {id}")));
        }
        // Keep per-model thinking effort valid if protocol type switched.
        if current.model_type != input.model_type {
            match input.model_type {
                ModelType::OpenAi | ModelType::Gemini => {
                    sqlx::query(
                        "UPDATE provider_models SET anthropic_thinking_effort = NULL, updated_at_ms = ? WHERE provider_id = ?",
                    )
                    .bind(now)
                    .bind(id)
                    .execute(&mut *transaction)
                    .await?;
                }
                ModelType::Anthropic => {
                    sqlx::query(
                        "UPDATE provider_models SET reasoning_effort = NULL, anthropic_thinking_effort = COALESCE(anthropic_thinking_effort, 'xhigh'), updated_at_ms = ? WHERE provider_id = ?",
                    )
                    .bind(now)
                    .bind(id)
                    .execute(&mut *transaction)
                    .await?;
                }
            }
        }
        transaction.commit().await?;
        self.provider(id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {id}")))
    }

    pub async fn delete_provider(&self, id: &str) -> Result<()> {
        let secret_info = self.provider_secret_info(id).await?;
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        let used:Vec<String>=sqlx::query_scalar("SELECT DISTINCT g.name FROM routing_groups g JOIN routing_group_members m ON g.id=m.group_id JOIN provider_models pm ON pm.id=m.builtin_model_id WHERE pm.provider_id=?").bind(id).fetch_all(&mut *transaction).await?;
        if !used.is_empty() {
            return Err(Error::Config(format!(
                "Used by routing groups: {}",
                used.join(", ")
            )));
        }
        let result = sqlx::query("DELETE FROM providers WHERE id = ?")
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("provider {id}")));
        }
        transaction.commit().await?;
        if let Some((secret_ref, true)) = secret_info {
            secrets::delete_blocking(self.secrets(), provider_account(&secret_ref)).await?;
        }
        Ok(())
    }

    pub async fn save_provider_discovered_models(
        &self,
        id: &str,
        models: &[String],
    ) -> Result<ProviderConfig> {
        let mut deduped = Vec::new();
        for model_id in models {
            let trimmed = model_id.trim();
            if !trimmed.is_empty() && !deduped.iter().any(|existing| existing == trimmed) {
                deduped.push(trimmed.to_owned());
            }
        }
        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        let result = sqlx::query(
            "UPDATE providers SET discovered_models_json = ?, discovered_at_ms = ?, updated_at_ms = ? WHERE id = ?",
        )
        .bind(serde_json::to_string(&deduped)?)
        .bind(now)
        .bind(now)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("provider {id}")));
        }
        transaction.commit().await?;
        self.provider(id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {id}")))
    }

    /// Reconciles the enabled model list for a provider atomically.
    ///
    /// Existing rows whose `model_id` stays enabled keep their stable `id` and
    /// Replaces the provider's enabled model list while preserving every
    /// model's stable ID and per-model overrides: omitted `model_id`s are
    /// soft-disabled (`enabled = 0`), previously disabled `model_id`s are
    /// re-enabled in place (`enabled = 1`), and unseen `model_id`s are inserted.
    pub async fn sync_provider_models(
        &self,
        provider_id: &str,
        requested: &[ProviderModelInput],
    ) -> Result<ProviderConfig> {
        let provider = self
            .provider(provider_id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {provider_id}")))?;

        let mut normalized = Vec::new();
        let mut seen = HashSet::new();
        for item in requested {
            let item = normalize_provider_model_input(provider.model_type, item)?;
            if seen.insert(item.model_id.clone()) {
                normalized.push(item);
            }
        }

        let requested_ids: HashSet<&str> = normalized.iter().map(|m| m.model_id.as_str()).collect();

        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;

        let existing_rows: Vec<(String, String, i64, bool)> = sqlx::query_as(
            "SELECT id, model_id, sort_order, enabled FROM provider_models WHERE provider_id = ?",
        )
        .bind(provider_id)
        .fetch_all(&mut *transaction)
        .await?;
        let existing_by_model_id: BTreeMap<String, (String, i64, bool)> = existing_rows
            .into_iter()
            .map(|(id, model_id, sort_order, enabled)| (model_id, (id, sort_order, enabled)))
            .collect();

        for (model_id, (row_id, _, enabled)) in &existing_by_model_id {
            if !requested_ids.contains(model_id.as_str()) && *enabled {
                sqlx::query(
                    "UPDATE provider_models SET enabled = 0, updated_at_ms = ? WHERE id = ?",
                )
                .bind(now)
                .bind(row_id)
                .execute(&mut *transaction)
                .await?;
            }
        }

        for (index, item) in normalized.iter().enumerate() {
            let sort_order = i64::try_from(index + 1).expect("model index fits i64");
            if let Some((row_id, existing_sort_order, enabled)) =
                existing_by_model_id.get(&item.model_id)
            {
                if !*enabled || *existing_sort_order != sort_order {
                    sqlx::query(
                        "UPDATE provider_models SET enabled = 1, sort_order = ?, updated_at_ms = ? WHERE id = ?",
                    )
                    .bind(sort_order)
                    .bind(now)
                    .bind(row_id)
                    .execute(&mut *transaction)
                    .await?;
                }
            } else {
                let row_id = new_model_id();
                insert_provider_model(
                    &mut transaction,
                    &row_id,
                    provider_id,
                    sort_order,
                    item,
                    now,
                )
                .await?;
            }
        }

        sqlx::query("UPDATE providers SET updated_at_ms = ? WHERE id = ?")
            .bind(now)
            .bind(provider_id)
            .execute(&mut *transaction)
            .await?;

        transaction.commit().await?;
        self.provider(provider_id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {provider_id}")))
    }

    pub async fn update_provider_model(
        &self,
        provider_id: &str,
        model_row_id: &str,
        input: &ProviderModelUpdateInput,
    ) -> Result<ProviderModelConfig> {
        let provider = self
            .provider(provider_id)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("provider {provider_id}")))?;
        let input = normalize_provider_model_update(provider.model_type, input)?;
        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        let result = sqlx::query(
            r#"UPDATE provider_models SET
                image_generation = ?, display_name = ?, tooltip_data = ?, visible_clients_json = ?, reasoning_effort = ?,
                supported_reasoning_levels_json = ?,
                context_window_tokens = ?, max_completion_tokens = ?,
                anthropic_max_tokens = ?, anthropic_thinking_effort = ?,
                thinking_budget_tokens = ?,
                preset_context = ?, preset_effort = ?, preset_fast = ?,
                updated_at_ms = ?
            WHERE id = ? AND provider_id = ?"#,
        )
        .bind(input.image_generation)
        .bind(&input.display_name)
        .bind(&input.tooltip_data)
        .bind(
            input
                .visible_clients
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(&input.reasoning_effort)
        .bind(serde_json::to_string(&input.supported_reasoning_levels)?)
        .bind(input.context_window_tokens.map(to_i64).transpose()?)
        .bind(input.max_completion_tokens.map(to_i64).transpose()?)
        .bind(input.anthropic_max_tokens.map(to_i64).transpose()?)
        .bind(&input.anthropic_thinking_effort)
        .bind(input.thinking_budget_tokens.map(to_i64).transpose()?)
        .bind(&input.preset_context)
        .bind(&input.preset_effort)
        .bind(input.preset_fast.map(i64::from))
        .bind(now)
        .bind(model_row_id)
        .bind(provider_id)
        .execute(&mut *transaction)
        .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("model {model_row_id}")));
        }
        sqlx::query("UPDATE providers SET updated_at_ms = ? WHERE id = ?")
            .bind(now)
            .bind(provider_id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;

        let query = format!("SELECT {PROVIDER_MODEL_COLUMNS} FROM provider_models WHERE id = ?");
        sqlx::query(&query)
            .bind(model_row_id)
            .fetch_optional(&self.configuration_pool)
            .await?
            .map(provider_model_from_row)
            .transpose()?
            .ok_or_else(|| Error::RunNotFound(format!("model {model_row_id}")))
    }

    // -------------------------------------------------------------------------
    // Joined ModelConfig read/write views (for runtime routing, Cursor catalog,
    // external API, archive import/export, and flat /api/v2/models endpoints)
    // -------------------------------------------------------------------------

    pub async fn models(&self) -> Result<Vec<ModelConfig>> {
        self.models_by_purpose(false).await
    }

    pub(crate) async fn image_models(&self) -> Result<Vec<ModelConfig>> {
        Ok(self
            .models_by_purpose(true)
            .await?
            .into_iter()
            .filter(|m| {
                m.visible_for(HarnessClient::Cursor)
                    && m.model_type != ModelType::Anthropic
                    && crate::image_generation::Candidate::new(m).is_ok()
            })
            .collect())
    }

    pub(super) async fn models_by_purpose(&self, images: bool) -> Result<Vec<ModelConfig>> {
        let query = format!(
            "SELECT {JOINED_MODEL_COLUMNS} \
             FROM provider_models pm \
             INNER JOIN providers p ON pm.provider_id = p.id \
             WHERE p.enabled = 1 AND pm.enabled = 1 AND pm.image_generation = ? \
             ORDER BY p.sort_order, pm.sort_order, pm.display_name"
        );
        sqlx::query(&query)
            .bind(images)
            .fetch_all(&self.configuration_pool)
            .await?
            .into_iter()
            .map(model_from_row)
            .collect()
    }

    pub async fn model(&self, id: &str) -> Result<Option<ModelConfig>> {
        self.model_by_purpose(id, false).await
    }

    async fn model_by_purpose(&self, id: &str, images: bool) -> Result<Option<ModelConfig>> {
        let query = format!(
            "SELECT {JOINED_MODEL_COLUMNS} \
             FROM provider_models pm \
             INNER JOIN providers p ON pm.provider_id = p.id \
             WHERE pm.id = ? AND pm.image_generation = ?"
        );
        sqlx::query(&query)
            .bind(id)
            .bind(images)
            .fetch_optional(&self.configuration_pool)
            .await?
            .map(model_from_row)
            .transpose()
    }

    pub async fn create_model(&self, input: &ModelConfigInput) -> Result<ModelConfig> {
        let mut models = self.create_models(std::slice::from_ref(input)).await?;
        Ok(models.remove(0))
    }

    pub async fn create_models(&self, inputs: &[ModelConfigInput]) -> Result<Vec<ModelConfig>> {
        if inputs.is_empty() {
            return Err(Error::Config("at least one model is required".into()));
        }
        let mut prepared = Vec::with_capacity(inputs.len());
        for input in inputs {
            let input = normalize_model_input(input)?;
            let Some(api_key) = input.api_key.clone() else {
                return Err(Error::Config("model API key is required".into()));
            };
            prepared.push((
                new_provider_id(),
                new_model_id(),
                new_secret_ref(),
                api_key,
                input,
            ));
        }

        for (_, _, secret_ref, api_key, _) in &prepared {
            secrets::set_blocking(
                self.secrets(),
                provider_account(secret_ref),
                api_key.clone(),
            )
            .await?;
        }

        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        for (provider_id, model_row_id, secret_ref, _, input) in &prepared {
            insert_provider_from_model_input(
                &mut transaction,
                provider_id,
                secret_ref,
                input,
                true,
                now,
            )
            .await?;
            insert_provider_model_from_model_input(
                &mut transaction,
                model_row_id,
                provider_id,
                input,
                now,
            )
            .await?;
        }
        transaction.commit().await?;

        let mut saved = Vec::with_capacity(prepared.len());
        for (_, model_row_id, _, _, _) in &prepared {
            saved.push(
                self.model(model_row_id)
                    .await?
                    .expect("inserted model must exist"),
            );
        }
        Ok(saved)
    }

    /// Inserts a model imported from a 2.x portable archive without storing a
    /// secret; `has_secret` is `false` so the UI prompts the user for a key.
    pub(super) async fn create_model_without_secret(
        &self,
        input: &ModelConfigInput,
        images: bool,
    ) -> Result<String> {
        let mut input = normalize_model_input(input)?;
        input.api_key = None;
        input.clear_credential = true;
        let provider_id = new_provider_id();
        let model_row_id = new_model_id();
        let secret_ref = new_secret_ref();
        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        insert_provider_from_model_input(
            &mut transaction,
            &provider_id,
            &secret_ref,
            &input,
            false,
            now,
        )
        .await?;
        insert_provider_model_from_model_input(
            &mut transaction,
            &model_row_id,
            &provider_id,
            &input,
            now,
        )
        .await?;
        if images {
            sqlx::query("UPDATE provider_models SET image_generation=1 WHERE id=?")
                .bind(&model_row_id)
                .execute(&mut *transaction)
                .await?;
        }
        transaction.commit().await?;
        Ok(model_row_id)
    }

    pub async fn update_model(&self, id: &str, input: &ModelConfigInput) -> Result<ModelConfig> {
        self.update_model_by_purpose(id, input, false).await
    }

    pub(super) async fn update_model_by_purpose(
        &self,
        id: &str,
        input: &ModelConfigInput,
        images: bool,
    ) -> Result<ModelConfig> {
        let current = self
            .model_by_purpose(id, images)
            .await?
            .ok_or_else(|| Error::RunNotFound(format!("model {id}")))?;
        let input = normalize_model_input(input)?;

        let has_secret = match input.credential_mutation() {
            Some("") => {
                let (secret_ref, _) = self
                    .provider_secret_info(&current.provider_id)
                    .await?
                    .ok_or_else(|| Error::Store(format!("model {id} has no secret reference")))?;
                secrets::delete_blocking(self.secrets(), provider_account(&secret_ref)).await?;
                false
            }
            Some(api_key) => {
                let (secret_ref, _) = self
                    .provider_secret_info(&current.provider_id)
                    .await?
                    .ok_or_else(|| Error::Store(format!("model {id} has no secret reference")))?;
                secrets::set_blocking(
                    self.secrets(),
                    provider_account(&secret_ref),
                    api_key.to_owned(),
                )
                .await?;
                true
            }
            None => current.has_secret,
        };

        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        let provider_name = input.group_name.as_deref().unwrap_or("").to_owned();
        sqlx::query(
            r#"UPDATE providers SET
                sort_order = ?, name = ?, model_type = ?, base_url = ?, use_full_url = ?,
                has_secret = ?, openai_endpoint = ?,
                openai_extra_params_enabled = ?, openai_extra_params_json = ?,
                custom_headers_enabled = ?, custom_headers_json = ?,
                anthropic_extra_params_enabled = ?, anthropic_extra_params_json = ?,
                updated_at_ms = ?
            WHERE id = ?"#,
        )
        .bind(input.sort_order)
        .bind(&provider_name)
        .bind(input.model_type.as_str())
        .bind(&input.base_url)
        .bind(input.use_full_url)
        .bind(has_secret)
        .bind(&input.openai_endpoint)
        .bind(input.openai_extra_params_enabled)
        .bind(serde_json::to_string(&input.openai_extra_params)?)
        .bind(input.custom_headers_enabled)
        .bind(serde_json::to_string(&input.custom_headers)?)
        .bind(input.anthropic_extra_params_enabled)
        .bind(serde_json::to_string(&input.anthropic_extra_params)?)
        .bind(now)
        .bind(&current.provider_id)
        .execute(&mut *transaction)
        .await?;

        let result = sqlx::query(
            r#"UPDATE provider_models SET
                sort_order = ?, display_name = ?, visible_clients_json = ?, tooltip_data = ?, model_id = ?,
                reasoning_effort = ?, supported_reasoning_levels_json = COALESCE(?, supported_reasoning_levels_json),
                context_window_tokens = ?, max_completion_tokens = ?,
                anthropic_max_tokens = ?, anthropic_thinking_effort = ?,
                thinking_budget_tokens = ?,
                preset_context = ?, preset_effort = ?, preset_fast = ?,
                updated_at_ms = ?
            WHERE id = ?"#,
        )
        .bind(input.sort_order)
        .bind(&input.display_name)
        .bind(
            input
                .visible_clients
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(&input.tooltip_data)
        .bind(&input.model_id)
        .bind(&input.reasoning_effort)
        .bind(
            input
                .supported_reasoning_levels
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        )
        .bind(input.context_window_tokens.map(to_i64).transpose()?)
        .bind(input.max_completion_tokens.map(to_i64).transpose()?)
        .bind(input.anthropic_max_tokens.map(to_i64).transpose()?)
        .bind(&input.anthropic_thinking_effort)
        .bind(input.thinking_budget_tokens.map(to_i64).transpose()?)
        .bind(&input.preset_context)
        .bind(&input.preset_effort)
        .bind(input.preset_fast.map(i64::from))
        .bind(now)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("model {id}")));
        }
        transaction.commit().await?;
        self.model_by_purpose(id, images)
            .await?
            .ok_or_else(|| Error::Store("Updated model unavailable".into()))
    }

    pub async fn delete_model(&self, id: &str) -> Result<()> {
        let Some(model) = self.model(id).await? else {
            return Err(Error::RunNotFound(format!("model {id}")));
        };
        let secret_info = self.provider_secret_info(&model.provider_id).await?;
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        let used:Vec<String>=sqlx::query_scalar("SELECT g.name FROM routing_groups g JOIN routing_group_members m ON g.id=m.group_id WHERE m.builtin_model_id=?").bind(id).fetch_all(&mut *transaction).await?;
        if !used.is_empty() {
            return Err(Error::Config(format!(
                "Model used by routing groups: {}",
                used.join(", ")
            )));
        }
        let result = sqlx::query("DELETE FROM provider_models WHERE id = ?")
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        if result.rows_affected() != 1 {
            return Err(Error::RunNotFound(format!("model {id}")));
        }
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM provider_models WHERE provider_id = ?")
                .bind(&model.provider_id)
                .fetch_one(&mut *transaction)
                .await?;
        let removed_provider = if remaining == 0 {
            sqlx::query("DELETE FROM providers WHERE id = ?")
                .bind(&model.provider_id)
                .execute(&mut *transaction)
                .await?;
            true
        } else {
            false
        };
        transaction.commit().await?;
        if removed_provider {
            if let Some((secret_ref, true)) = secret_info {
                secrets::delete_blocking(self.secrets(), provider_account(&secret_ref)).await?;
            }
        }
        Ok(())
    }

    pub async fn reorder_models(&self, model_ids: &[String]) -> Result<Vec<ModelConfig>> {
        let current = self.models().await?;
        let current_ids = current
            .iter()
            .map(|model| model.id.as_str())
            .collect::<HashSet<_>>();
        let requested_ids = model_ids.iter().map(String::as_str).collect::<HashSet<_>>();
        if model_ids.len() != current.len()
            || requested_ids.len() != current.len()
            || requested_ids != current_ids
        {
            return Err(Error::Config(
                "model configuration changed; refresh and try sorting again".into(),
            ));
        }

        let now = now_ms();
        let _write = self.writes.lock().await;
        let mut transaction = self.configuration_pool.begin().await?;
        for (index, id) in model_ids.iter().enumerate() {
            let order = i64::try_from(index + 1).expect("model order fits in i64");
            sqlx::query(
                "UPDATE provider_models SET sort_order = ?, updated_at_ms = ? WHERE id = ?",
            )
            .bind(order)
            .bind(now)
            .bind(id)
            .execute(&mut *transaction)
            .await?;
            sqlx::query(
                "UPDATE providers SET sort_order = ?, updated_at_ms = ? WHERE id = (SELECT provider_id FROM provider_models WHERE id = ?)",
            )
            .bind(order)
            .bind(now)
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        self.models().await
    }
}

async fn next_provider_sort_order(transaction: &mut Transaction<'_, Sqlite>) -> Result<i64> {
    let max_order: Option<i64> = sqlx::query_scalar("SELECT MAX(sort_order) FROM providers")
        .fetch_one(&mut **transaction)
        .await?;
    Ok(max_order.unwrap_or(0) + 1)
}

async fn insert_provider(
    transaction: &mut Transaction<'_, Sqlite>,
    id: &str,
    secret_ref: &str,
    input: &ProviderConfigInput,
    sort_order: i64,
    now: i64,
) -> Result<()> {
    let discovered_at_ms = (!input.discovered_models.is_empty()).then_some(now);
    sqlx::query(
        r#"INSERT INTO providers(
            id, sort_order, name, icon, enabled, enabled_clients_json, model_type, base_url, use_full_url, secret_ref, has_secret,
            openai_endpoint, openai_extra_params_enabled, openai_extra_params_json,
            custom_headers_enabled, custom_headers_json,
            anthropic_extra_params_enabled, anthropic_extra_params_json,
            discovered_models_json, discovered_at_ms, created_at_ms, updated_at_ms
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(id)
    .bind(sort_order)
    .bind(&input.name)
    .bind(&input.icon)
    .bind(input.enabled)
    .bind(serde_json::to_string(&input.enabled_clients)?)
    .bind(input.model_type.as_str())
    .bind(&input.base_url)
    .bind(input.use_full_url)
    .bind(secret_ref)
    .bind(input.api_key.is_some())
    .bind(&input.openai_endpoint)
    .bind(input.openai_extra_params_enabled)
    .bind(serde_json::to_string(&input.openai_extra_params)?)
    .bind(input.custom_headers_enabled)
    .bind(serde_json::to_string(&input.custom_headers)?)
    .bind(input.anthropic_extra_params_enabled)
    .bind(serde_json::to_string(&input.anthropic_extra_params)?)
    .bind(serde_json::to_string(&input.discovered_models)?)
    .bind(discovered_at_ms)
    .bind(now)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn insert_provider_model(
    transaction: &mut Transaction<'_, Sqlite>,
    id: &str,
    provider_id: &str,
    sort_order: i64,
    input: &ProviderModelInput,
    now: i64,
) -> Result<()> {
    let display_name = input.display_name.as_deref().unwrap_or(&input.model_id);
    sqlx::query(
        r#"INSERT INTO provider_models(
            id, provider_id, sort_order, enabled, image_generation, model_id, display_name, tooltip_data, visible_clients_json,
            reasoning_effort, supported_reasoning_levels_json, context_window_tokens, max_completion_tokens,
            anthropic_max_tokens, anthropic_thinking_effort, thinking_budget_tokens,
            preset_context, preset_effort, preset_fast,
            created_at_ms, updated_at_ms
        ) VALUES (?, ?, ?, 1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(id)
    .bind(provider_id)
    .bind(sort_order)
    .bind(input.image_generation)
    .bind(&input.model_id)
    .bind(display_name)
    .bind(&input.tooltip_data)
    .bind(
        input
            .visible_clients
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?,
    )
    .bind(&input.reasoning_effort)
    .bind(serde_json::to_string(&input.supported_reasoning_levels)?)
    .bind(input.context_window_tokens.map(to_i64).transpose()?)
    .bind(input.max_completion_tokens.map(to_i64).transpose()?)
    .bind(input.anthropic_max_tokens.map(to_i64).transpose()?)
    .bind(&input.anthropic_thinking_effort)
    .bind(input.thinking_budget_tokens.map(to_i64).transpose()?)
    .bind(&input.preset_context)
    .bind(&input.preset_effort)
    .bind(input.preset_fast.map(i64::from))
    .bind(now)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn insert_provider_from_model_input(
    transaction: &mut Transaction<'_, Sqlite>,
    provider_id: &str,
    secret_ref: &str,
    input: &ModelConfigInput,
    has_secret: bool,
    now: i64,
) -> Result<()> {
    let provider_name = input.group_name.as_deref().unwrap_or("").to_owned();
    sqlx::query(
        r#"INSERT INTO providers(
            id, sort_order, name, enabled_clients_json, model_type, base_url, use_full_url, secret_ref, has_secret,
            openai_endpoint, openai_extra_params_enabled, openai_extra_params_json,
            custom_headers_enabled, custom_headers_json,
            anthropic_extra_params_enabled, anthropic_extra_params_json,
            discovered_models_json, discovered_at_ms, created_at_ms, updated_at_ms
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(provider_id)
    .bind(input.sort_order)
    .bind(&provider_name)
    .bind(serde_json::to_string(&HarnessClient::all())?)
    .bind(input.model_type.as_str())
    .bind(&input.base_url)
    .bind(input.use_full_url)
    .bind(secret_ref)
    .bind(has_secret)
    .bind(&input.openai_endpoint)
    .bind(input.openai_extra_params_enabled)
    .bind(serde_json::to_string(&input.openai_extra_params)?)
    .bind(input.custom_headers_enabled)
    .bind(serde_json::to_string(&input.custom_headers)?)
    .bind(input.anthropic_extra_params_enabled)
    .bind(serde_json::to_string(&input.anthropic_extra_params)?)
    .bind(serde_json::to_string(&[&input.model_id])?)
    .bind(None::<i64>)
    .bind(now)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn insert_provider_model_from_model_input(
    transaction: &mut Transaction<'_, Sqlite>,
    id: &str,
    provider_id: &str,
    input: &ModelConfigInput,
    now: i64,
) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO provider_models(
            id, provider_id, sort_order, enabled, model_id, display_name, tooltip_data, visible_clients_json,
            reasoning_effort, supported_reasoning_levels_json, context_window_tokens, max_completion_tokens,
            anthropic_max_tokens, anthropic_thinking_effort, thinking_budget_tokens,
            preset_context, preset_effort, preset_fast,
            created_at_ms, updated_at_ms
        ) VALUES (?, ?, ?, 1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
    )
    .bind(id)
    .bind(provider_id)
    .bind(input.sort_order)
    .bind(&input.model_id)
    .bind(&input.display_name)
    .bind(&input.tooltip_data)
    .bind(
        input
            .visible_clients
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?,
    )
    .bind(&input.reasoning_effort)
    .bind(serde_json::to_string(
        input
            .supported_reasoning_levels
            .as_deref()
            .unwrap_or_default(),
    )?)
    .bind(input.context_window_tokens.map(to_i64).transpose()?)
    .bind(input.max_completion_tokens.map(to_i64).transpose()?)
    .bind(input.anthropic_max_tokens.map(to_i64).transpose()?)
    .bind(&input.anthropic_thinking_effort)
    .bind(input.thinking_budget_tokens.map(to_i64).transpose()?)
    .bind(&input.preset_context)
    .bind(&input.preset_effort)
    .bind(input.preset_fast.map(i64::from))
    .bind(now)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

fn provider_from_row(row: sqlx::sqlite::SqliteRow) -> Result<ProviderConfig> {
    Ok(ProviderConfig {
        id: row.try_get("id")?,
        sort_order: row.try_get("sort_order")?,
        name: row.try_get("name")?,
        icon: row.try_get("icon")?,
        enabled: row.try_get("enabled")?,
        enabled_clients: parse_clients_json(
            row.try_get::<String, _>("enabled_clients_json")?.as_str(),
        )?,
        model_type: ModelType::from_str(row.try_get("model_type")?)?,
        base_url: row.try_get("base_url")?,
        use_full_url: row.try_get("use_full_url")?,
        has_secret: row.try_get("has_secret")?,
        openai_endpoint: row.try_get("openai_endpoint")?,
        openai_extra_params_enabled: row.try_get("openai_extra_params_enabled")?,
        openai_extra_params: serde_json::from_str(
            row.try_get::<String, _>("openai_extra_params_json")?
                .as_str(),
        )?,
        custom_headers_enabled: row.try_get("custom_headers_enabled")?,
        custom_headers: serde_json::from_str(
            row.try_get::<String, _>("custom_headers_json")?.as_str(),
        )?,
        anthropic_extra_params_enabled: row.try_get("anthropic_extra_params_enabled")?,
        anthropic_extra_params: serde_json::from_str(
            row.try_get::<String, _>("anthropic_extra_params_json")?
                .as_str(),
        )?,
        discovered_models: serde_json::from_str(
            row.try_get::<String, _>("discovered_models_json")?.as_str(),
        )?,
        discovered_at_ms: row.try_get("discovered_at_ms")?,
        models: Vec::new(),
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
    })
}

fn provider_model_from_row(row: sqlx::sqlite::SqliteRow) -> Result<ProviderModelConfig> {
    Ok(ProviderModelConfig {
        image_generation: row.try_get("image_generation")?,
        id: row.try_get("id")?,
        provider_id: row.try_get("provider_id")?,
        sort_order: row.try_get("sort_order")?,
        model_id: row.try_get("model_id")?,
        display_name: row.try_get("display_name")?,
        tooltip_data: row.try_get("tooltip_data")?,
        visible_clients: row
            .try_get::<Option<String>, _>("visible_clients_json")?
            .as_deref()
            .map(parse_clients_json)
            .transpose()?,
        reasoning_effort: row.try_get("reasoning_effort")?,
        supported_reasoning_levels: serde_json::from_str(
            row.try_get::<String, _>("supported_reasoning_levels_json")?
                .as_str(),
        )?,
        context_window_tokens: optional_u64(&row, "context_window_tokens")?,
        max_completion_tokens: optional_u64(&row, "max_completion_tokens")?,
        anthropic_max_tokens: optional_u64(&row, "anthropic_max_tokens")?,
        anthropic_thinking_effort: row.try_get("anthropic_thinking_effort")?,
        thinking_budget_tokens: optional_u64(&row, "thinking_budget_tokens")?,
        preset_context: row.try_get("preset_context")?,
        preset_effort: row.try_get("preset_effort")?,
        preset_fast: optional_bool(&row, "preset_fast")?,
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
    })
}

fn model_from_row(row: sqlx::sqlite::SqliteRow) -> Result<ModelConfig> {
    let provider_name: String = row.try_get("provider_name")?;
    let group_name = {
        let trimmed = provider_name.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    let provider_enabled_clients = parse_clients_json(
        row.try_get::<String, _>("provider_enabled_clients_json")?
            .as_str(),
    )?;
    let model_visible_clients = row
        .try_get::<Option<String>, _>("model_visible_clients_json")?
        .as_deref()
        .map(parse_clients_json)
        .transpose()?;
    let visible_clients =
        effective_visible_clients(&provider_enabled_clients, model_visible_clients.as_deref());
    Ok(ModelConfig {
        id: row.try_get("id")?,
        provider_id: row.try_get("provider_id")?,
        sort_order: row.try_get("sort_order")?,
        display_name: row.try_get("display_name")?,
        group_name,
        provider_icon: row.try_get("provider_icon")?,
        visible_clients,
        model_type: ModelType::from_str(row.try_get("model_type")?)?,
        base_url: row.try_get("base_url")?,
        use_full_url: row.try_get("use_full_url")?,
        has_secret: row.try_get("has_secret")?,
        tooltip_data: row.try_get("tooltip_data")?,
        model_id: row.try_get("model_id")?,
        reasoning_effort: row.try_get("reasoning_effort")?,
        openai_endpoint: row.try_get("openai_endpoint")?,
        openai_extra_params_enabled: row.try_get("openai_extra_params_enabled")?,
        openai_extra_params: serde_json::from_str(
            row.try_get::<String, _>("openai_extra_params_json")?
                .as_str(),
        )?,
        custom_headers_enabled: row.try_get("custom_headers_enabled")?,
        custom_headers: serde_json::from_str(
            row.try_get::<String, _>("custom_headers_json")?.as_str(),
        )?,
        anthropic_extra_params_enabled: row.try_get("anthropic_extra_params_enabled")?,
        anthropic_extra_params: serde_json::from_str(
            row.try_get::<String, _>("anthropic_extra_params_json")?
                .as_str(),
        )?,
        context_window_tokens: optional_u64(&row, "context_window_tokens")?,
        max_completion_tokens: optional_u64(&row, "max_completion_tokens")?,
        anthropic_max_tokens: optional_u64(&row, "anthropic_max_tokens")?,
        anthropic_thinking_effort: row.try_get("anthropic_thinking_effort")?,
        thinking_budget_tokens: optional_u64(&row, "thinking_budget_tokens")?,
        preset_context: row.try_get("preset_context")?,
        preset_effort: row.try_get("preset_effort")?,
        preset_fast: optional_bool(&row, "preset_fast")?,
        created_at_ms: row.try_get("created_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
    })
}

fn parse_clients_json(raw: &str) -> Result<Vec<HarnessClient>> {
    let clients: Vec<HarnessClient> = serde_json::from_str(raw)?;
    Ok(HarnessClient::normalize(&clients))
}

fn effective_visible_clients(
    provider_clients: &[HarnessClient],
    model_override: Option<&[HarnessClient]>,
) -> Vec<HarnessClient> {
    match model_override {
        None => HarnessClient::normalize(provider_clients),
        Some(override_clients) => HarnessClient::ALL
            .into_iter()
            .filter(|client| provider_clients.contains(client) && override_clients.contains(client))
            .collect(),
    }
}

fn optional_u64(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<Option<u64>> {
    row.try_get::<Option<i64>, _>(column)?
        .map(|value| {
            u64::try_from(value).map_err(|_| Error::Config(format!("{column} cannot be negative")))
        })
        .transpose()
}

fn optional_bool(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<Option<bool>> {
    Ok(row
        .try_get::<Option<i64>, _>(column)?
        .map(|value| value != 0))
}

fn to_i64(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| Error::Config("token value is too large".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model_input(group_name: Option<&str>) -> ModelConfigInput {
        ModelConfigInput {
            sort_order: 0,
            display_name: "Test Model".into(),
            group_name: group_name.map(String::from),
            visible_clients: None,
            model_type: ModelType::OpenAi,
            base_url: "https://example.com/v1/chat/completions".into(),
            use_full_url: true,
            api_key: Some("test-key".into()),
            clear_credential: false,
            tooltip_data: "Test Model".into(),
            model_id: "test-model".into(),
            reasoning_effort: None,
            supported_reasoning_levels: None,
            openai_endpoint: crate::model::OPENAI_CHAT_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::json!({}),
            custom_headers_enabled: false,
            custom_headers: serde_json::json!({}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            context_window_tokens: None,
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            preset_context: None,
            preset_effort: None,
            preset_fast: None,
        }
    }

    fn provider_input(models: Vec<&str>) -> ProviderConfigInput {
        ProviderConfigInput {
            sort_order: 0,
            name: "DeepSeek".into(),
            icon: "brand:deepseek".into(),
            enabled: true,
            enabled_clients: HarnessClient::all(),
            model_type: ModelType::OpenAi,
            base_url: "https://api.deepseek.com".into(),
            use_full_url: false,
            api_key: Some("sk-provider-shared".into()),
            clear_credential: false,
            openai_endpoint: crate::model::OPENAI_CHAT_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::json!({}),
            custom_headers_enabled: false,
            custom_headers: serde_json::json!({}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            discovered_models: vec!["deepseek-v4-pro".into(), "deepseek-v4-flash".into()],
            models: models
                .into_iter()
                .map(|id| ProviderModelInput {
                    image_generation: false,
                    model_id: id.into(),
                    display_name: None,
                    tooltip_data: String::new(),
                    visible_clients: None,
                    reasoning_effort: None,
                    supported_reasoning_levels: Vec::new(),
                    context_window_tokens: None,
                    max_completion_tokens: None,
                    anthropic_max_tokens: None,
                    anthropic_thinking_effort: None,
                    thinking_budget_tokens: None,
                    preset_context: None,
                    preset_effort: None,
                    preset_fast: None,
                })
                .collect(),
        }
    }

    #[tokio::test]
    async fn image_generation_gemini_archive_preserves_purpose() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let mut input = provider_input(vec!["gemini-art"]);
        input.model_type = ModelType::Gemini;
        input.base_url = "https://example.invalid".into();
        input.models[0].image_generation = true;
        store.create_provider(&input).await.unwrap();
        let archive = store.export_portable_archive().await.unwrap();
        let destination = Store::connect("sqlite::memory:").await.unwrap();
        destination
            .import_portable_archive(&archive, false)
            .await
            .unwrap();
        assert!(destination.models().await.unwrap().is_empty());
        let models = destination.image_models().await.unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model_type, ModelType::Gemini);
        assert_eq!(models[0].model_id, "gemini-art");
    }

    #[tokio::test]
    async fn image_generation_is_separate_from_chat_and_follows_provider_visibility() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let mut input = provider_input(vec!["chat", "art"]);
        input.models[1].image_generation = true;
        let provider = store.create_provider(&input).await.unwrap();
        let art = &provider.models[1];
        assert!(art.image_generation);
        assert_eq!(store.models().await.unwrap().len(), 1);
        assert!(store.model(&art.id).await.unwrap().is_none());
        assert_eq!(store.image_models().await.unwrap()[0].id, art.id);
        let settings = control_api::ImageGenerationSettings {
            mode: control_api::ImageGenerationMode::Fixed,
            model_hash: Some(art.id.clone()),
        };
        store.set_image_settings(&settings).await.unwrap();
        assert_eq!(store.image_settings().await.unwrap(), settings);
        let archive = store.export_portable_archive().await.unwrap();
        let destination = Store::connect("sqlite::memory:").await.unwrap();
        for overwrite in [false, true] {
            destination
                .import_portable_archive(&archive, overwrite)
                .await
                .unwrap();
            assert_eq!(destination.models().await.unwrap().len(), 1);
            assert_eq!(destination.image_models().await.unwrap()[0].model_id, "art");
            assert_eq!(
                destination.image_settings().await.unwrap().mode,
                control_api::ImageGenerationMode::Off
            );
        }
        input.enabled = false;
        store.update_provider(&provider.id, &input).await.unwrap();
        assert!(store.image_models().await.unwrap().is_empty());
        assert!(store.set_image_settings(&settings).await.is_err());
    }

    #[tokio::test]
    async fn provider_shares_single_key_across_models_and_sync_preserves_overrides() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let provider = store
            .create_provider(&provider_input(vec!["deepseek-v4-pro"]))
            .await
            .unwrap();
        assert_eq!(provider.models.len(), 1);
        let original_model_id = provider.models[0].id.clone();

        // Customize display name and context window on the enabled model.
        store
            .update_provider_model(
                &provider.id,
                &original_model_id,
                &ProviderModelUpdateInput {
                    image_generation: false,
                    display_name: "主力 DeepSeek".into(),
                    tooltip_data: "高速通道".into(),
                    visible_clients: Some(vec![HarnessClient::Cursor, HarnessClient::ClaudeCode]),
                    reasoning_effort: Some("high".into()),
                    supported_reasoning_levels: vec!["medium".into(), "high".into(), "max".into()],
                    context_window_tokens: Some(1_000_000),
                    max_completion_tokens: Some(65_536),
                    anthropic_max_tokens: None,
                    anthropic_thinking_effort: None,
                    thinking_budget_tokens: None,
                    preset_context: Some("500k".into()),
                    preset_effort: Some("medium".into()),
                    preset_fast: Some(true),
                },
            )
            .await
            .unwrap();

        // Sync adds a second model while preserving the first row's ID and overrides.
        let synced = store
            .sync_provider_models(
                &provider.id,
                &[
                    ProviderModelInput {
                        image_generation: false,
                        model_id: "deepseek-v4-pro".into(),
                        display_name: None,
                        tooltip_data: String::new(),
                        visible_clients: None,
                        reasoning_effort: None,
                        supported_reasoning_levels: Vec::new(),
                        context_window_tokens: None,
                        max_completion_tokens: None,
                        anthropic_max_tokens: None,
                        anthropic_thinking_effort: None,
                        thinking_budget_tokens: None,
                        preset_context: None,
                        preset_effort: None,
                        preset_fast: None,
                    },
                    ProviderModelInput {
                        image_generation: false,
                        model_id: "deepseek-v4-flash".into(),
                        display_name: None,
                        tooltip_data: String::new(),
                        visible_clients: None,
                        reasoning_effort: None,
                        supported_reasoning_levels: Vec::new(),
                        context_window_tokens: None,
                        max_completion_tokens: None,
                        anthropic_max_tokens: None,
                        anthropic_thinking_effort: None,
                        thinking_budget_tokens: None,
                        preset_context: None,
                        preset_effort: None,
                        preset_fast: None,
                    },
                ],
            )
            .await
            .unwrap();
        assert_eq!(synced.models.len(), 2);
        assert_eq!(synced.models[0].id, original_model_id);
        assert_eq!(synced.models[0].display_name, "主力 DeepSeek");
        assert_eq!(
            synced.models[0].visible_clients,
            Some(vec![HarnessClient::Cursor, HarnessClient::ClaudeCode])
        );
        assert_eq!(
            synced.models[0].supported_reasoning_levels,
            vec!["medium", "high", "max"]
        );
        assert_eq!(synced.models[0].context_window_tokens, Some(1_000_000));
        assert_eq!(synced.models[0].preset_context.as_deref(), Some("500k"));
        assert_eq!(synced.models[0].preset_effort.as_deref(), Some("medium"));
        assert_eq!(synced.models[0].preset_fast, Some(true));
        assert_eq!(synced.models[1].model_id, "deepseek-v4-flash");

        // Restricting parent provider's enabled_clients intersects with model overrides.
        let mut restricted_provider = provider_input(vec![]);
        restricted_provider.enabled_clients = vec![HarnessClient::Codex, HarnessClient::ClaudeCode];
        restricted_provider.api_key = None;
        store
            .update_provider(&provider.id, &restricted_provider)
            .await
            .unwrap();
        let intersected = store.models().await.unwrap();
        assert_eq!(
            intersected[0].visible_clients,
            vec![HarnessClient::ClaudeCode]
        );
        assert_eq!(
            intersected[1].visible_clients,
            vec![HarnessClient::Codex, HarnessClient::ClaudeCode]
        );

        // Both resolved models share the provider's single API key.
        let models = store.models().await.unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(
            store.model_api_key(&models[0]).await.unwrap(),
            "sk-provider-shared"
        );
        assert_eq!(
            store.model_api_key(&models[1]).await.unwrap(),
            "sk-provider-shared"
        );
        assert_eq!(store.model_api_keys().await.unwrap().len(), 1);

        // Disabling a provider hides its models from store.models() without deleting rows.
        let mut disabled_input = provider_input(vec![]);
        disabled_input.enabled = false;
        disabled_input.api_key = None;
        let disabled = store
            .update_provider(&provider.id, &disabled_input)
            .await
            .unwrap();
        assert!(!disabled.enabled);
        assert_eq!(disabled.models.len(), 2);
        assert!(store.models().await.unwrap().is_empty());

        // Re-enabling restores them immediately.
        disabled_input.enabled = true;
        store
            .update_provider(&provider.id, &disabled_input)
            .await
            .unwrap();
        assert_eq!(store.models().await.unwrap().len(), 2);

        // Disabling the model via sync_provider_models hides it without changing its ID or overrides.
        let without_pro = store
            .sync_provider_models(
                &provider.id,
                &[ProviderModelInput {
                    image_generation: false,
                    model_id: "deepseek-v4-flash".into(),
                    display_name: None,
                    tooltip_data: String::new(),
                    visible_clients: None,
                    reasoning_effort: None,
                    supported_reasoning_levels: Vec::new(),
                    context_window_tokens: None,
                    max_completion_tokens: None,
                    anthropic_max_tokens: None,
                    anthropic_thinking_effort: None,
                    thinking_budget_tokens: None,
                    preset_context: None,
                    preset_effort: None,
                    preset_fast: None,
                }],
            )
            .await
            .unwrap();
        assert_eq!(without_pro.models.len(), 1);
        assert_eq!(without_pro.models[0].model_id, "deepseek-v4-flash");
        assert_eq!(store.models().await.unwrap().len(), 1);
        // Existing in-flight sessions referencing the disabled model ID still resolve locally.
        assert!(store.model(&original_model_id).await.unwrap().is_some());

        // Re-enabling the model restores the exact same ID and every per-model override.
        let reenabled = store
            .sync_provider_models(
                &provider.id,
                &[
                    ProviderModelInput {
                        image_generation: false,
                        model_id: "deepseek-v4-pro".into(),
                        display_name: None,
                        tooltip_data: String::new(),
                        visible_clients: None,
                        reasoning_effort: None,
                        supported_reasoning_levels: Vec::new(),
                        context_window_tokens: None,
                        max_completion_tokens: None,
                        anthropic_max_tokens: None,
                        anthropic_thinking_effort: None,
                        thinking_budget_tokens: None,
                        preset_context: None,
                        preset_effort: None,
                        preset_fast: None,
                    },
                    ProviderModelInput {
                        image_generation: false,
                        model_id: "deepseek-v4-flash".into(),
                        display_name: None,
                        tooltip_data: String::new(),
                        visible_clients: None,
                        reasoning_effort: None,
                        supported_reasoning_levels: Vec::new(),
                        context_window_tokens: None,
                        max_completion_tokens: None,
                        anthropic_max_tokens: None,
                        anthropic_thinking_effort: None,
                        thinking_budget_tokens: None,
                        preset_context: None,
                        preset_effort: None,
                        preset_fast: None,
                    },
                ],
            )
            .await
            .unwrap();
        assert_eq!(reenabled.models.len(), 2);
        assert_eq!(reenabled.models[0].id, original_model_id);
        assert_eq!(reenabled.models[0].display_name, "主力 DeepSeek");
        assert_eq!(reenabled.models[0].tooltip_data, "高速通道");
        assert_eq!(
            reenabled.models[0].visible_clients,
            Some(vec![HarnessClient::Cursor, HarnessClient::ClaudeCode])
        );
        assert_eq!(
            reenabled.models[0].reasoning_effort.as_deref(),
            Some("high")
        );
        assert_eq!(
            reenabled.models[0].supported_reasoning_levels,
            vec!["medium", "high", "max"]
        );
        assert_eq!(reenabled.models[0].context_window_tokens, Some(1_000_000));
        assert_eq!(reenabled.models[0].max_completion_tokens, Some(65_536));
        assert_eq!(store.models().await.unwrap().len(), 2);

        // Deleting the provider cascades all models (including soft-disabled rows) and deletes the single secret.
        store.sync_provider_models(&provider.id, &[]).await.unwrap();
        assert!(store.models().await.unwrap().is_empty());
        store.delete_provider(&provider.id).await.unwrap();
        assert!(store.providers().await.unwrap().is_empty());
        assert!(store.models().await.unwrap().is_empty());
        assert!(store.model(&original_model_id).await.unwrap().is_none());
        assert!(store.model_api_keys().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn visible_clients_round_trips_without_changing_model_identity() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let mut input = model_input(None);
        let mut json = serde_json::to_value(&input).unwrap();
        json.as_object_mut().unwrap().remove("visible_clients");
        let defaulted: ModelConfigInput = serde_json::from_value(json).unwrap();
        assert_eq!(defaulted.visible_clients, None);

        let created = store.create_model(&defaulted).await.unwrap();
        assert_eq!(created.visible_clients, HarnessClient::all());
        input.visible_clients = Some(Vec::new());
        let hidden = store.update_model(&created.id, &input).await.unwrap();
        assert_eq!(hidden.id, created.id);
        assert!(hidden.visible_clients.is_empty());
        assert!(store
            .model(&created.id)
            .await
            .unwrap()
            .unwrap()
            .visible_clients
            .is_empty());
        assert_eq!(store.models().await.unwrap().len(), 1);
        assert!(store.models().await.unwrap()[0].visible_clients.is_empty());

        input.visible_clients = Some(vec![HarnessClient::Codex]);
        let codex_only = store.update_model(&created.id, &input).await.unwrap();
        assert_eq!(codex_only.id, created.id);
        assert_eq!(codex_only.visible_clients, vec![HarnessClient::Codex]);
    }

    /// 分组名是纯展示字段:入库时去除首尾空白、空串归一为 NULL,
    /// 更新分组名不得改变模型身份哈希。
    #[tokio::test]
    async fn group_name_round_trips_without_changing_model_identity() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::connect(&format!(
            "sqlite://{}",
            directory.path().join("test.db").display()
        ))
        .await
        .unwrap();

        let created = store
            .create_model(&model_input(Some("  My Group  ")))
            .await
            .unwrap();
        assert_eq!(created.group_name.as_deref(), Some("My Group"));

        let renamed = store
            .update_model(&created.id, &model_input(Some("Renamed")))
            .await
            .unwrap();
        assert_eq!(renamed.id, created.id);
        assert_eq!(renamed.group_name.as_deref(), Some("Renamed"));

        let cleared = store
            .update_model(&created.id, &model_input(Some("   ")))
            .await
            .unwrap();
        assert_eq!(cleared.id, created.id);
        assert_eq!(cleared.group_name, None);
    }
}
