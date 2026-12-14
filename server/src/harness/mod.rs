//! Lightweight client harness orchestration (Codex CLI/App and Claude Code CLI/IDE).
pub(crate) mod claude_code;
pub(crate) mod codex;
mod codex_catalog;
mod detect;
mod journal;

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use control_api::{
    ClaudeCodeHarnessConfig, ClaudeCodeHarnessStatus, CodexHarnessConfig, CodexHarnessStatus,
    HarnessConfigState, HarnessConnectivityResult,
};
use parking_lot::RwLock;
use serde_json::json;

use crate::{
    api::byok::{listed_models, ListedModel},
    plugin::PluginRegistry,
    storage::{ClaudeCodeHarnessSettings, CodexHarnessSettings, Store},
    Error, Result,
};

pub(crate) const CODEX_HARNESS_ID: &str = "codex";
pub(crate) const CLAUDE_CODE_HARNESS_ID: &str = "claude-code";

#[derive(Clone)]
pub struct ClientHarnessManager {
    store: Store,
    plugins: PluginRegistry,
    service_addr: Arc<RwLock<Option<SocketAddr>>>,
}

impl ClientHarnessManager {
    pub fn new(store: Store, plugins: PluginRegistry) -> Self {
        Self {
            store,
            plugins,
            service_addr: Arc::new(RwLock::new(None)),
        }
    }

    pub fn set_service_addr(&self, addr: SocketAddr) {
        *self.service_addr.write() = Some(addr);
    }

    async fn service_port(&self) -> Result<u16> {
        if let Some(addr) = *self.service_addr.read() {
            return Ok(addr.port());
        }
        let ports = self.store.port_settings().await?;
        if ports.service_port != 0 {
            return Ok(ports.service_port);
        }
        Err(Error::Config("local service port is not bound yet".into()))
    }

    pub async fn codex_base_url(&self) -> Result<String> {
        let port = self.service_port().await?;
        Ok(format!("http://127.0.0.1:{port}/harness/codex/v1"))
    }

    pub async fn claude_code_base_url(&self) -> Result<String> {
        let port = self.service_port().await?;
        Ok(format!("http://127.0.0.1:{port}/harness/claude-code"))
    }

    /// Re-applies managed config files on startup when an enabled harness points
    /// at an older loopback service port or its model catalog needs refresh.
    pub async fn reconcile_on_startup(&self, addr: SocketAddr) {
        self.set_service_addr(addr);
        if let Ok(settings) = self.store.codex_harness_settings().await {
            if settings.enabled {
                if let Err(error) = self.apply_codex(&settings).await {
                    tracing::warn!(%error, "failed to reconcile Codex harness on startup");
                }
            }
        }
        if let Ok(settings) = self.store.claude_code_harness_settings().await {
            if settings.enabled {
                let base_url = format!("http://127.0.0.1:{}/harness/claude-code", addr.port());
                let is_conflict = claude_code::inspect(&base_url)
                    .is_ok_and(|inspection| inspection.state == HarnessConfigState::Conflict);
                if !is_conflict {
                    if let Err(error) = self.apply_claude_code(&settings).await {
                        tracing::warn!(%error, "failed to reconcile Claude Code harness on startup");
                    }
                }
            }
        }
    }

    /// Best-effort refresh of managed model catalogs (`~/.codex/crbyok-models.json`
    /// and `~/.claude/settings.json`'s `modelPicker`) whenever providers, models,
    /// or plugin models change while takeover is active.
    pub async fn sync_model_catalogs_if_enabled(&self) {
        if let Ok(settings) = self.store.codex_harness_settings().await {
            if settings.enabled {
                if let Err(error) = self.apply_codex(&settings).await {
                    tracing::warn!(%error, "failed to refresh Codex model catalog");
                }
            }
        }
        if let Ok(settings) = self.store.claude_code_harness_settings().await {
            if settings.enabled {
                if let Err(error) = self.apply_claude_code(&settings).await {
                    tracing::warn!(%error, "failed to refresh Claude Code model catalog");
                }
            }
        }
    }

    pub async fn codex_status(&self, force_refresh: bool) -> Result<CodexHarnessStatus> {
        let settings = self.store.codex_harness_settings().await?;
        let base_url = self.codex_base_url().await?;
        let config_path = codex::config_path()?.display().to_string();
        let has_token = self.store.harness_token(CODEX_HARNESS_ID).await?.is_some();
        let models = listed_models(&self.store, &self.plugins).await?;
        let resolved_model_public_id = resolve_effective_public_id(
            &models,
            control_api::HarnessClient::Codex,
            &[settings.default_model_id.as_deref()],
        );
        let base_url_for_inspect = base_url.clone();
        let (inspection, runtimes) = tokio::task::spawn_blocking(move || {
            let inspection = codex::inspect(&base_url_for_inspect);
            let runtimes = detect::detect_codex_runtimes(force_refresh);
            (inspection, runtimes)
        })
        .await
        .map_err(|error| Error::Store(format!("codex status task failed: {error}")))?;
        let inspection = inspection?;
        Ok(CodexHarnessStatus {
            enabled: settings.enabled,
            config_state: inspection.state,
            config_path,
            base_url,
            has_token,
            resolved_model_public_id,
            conflict_detail: inspection.conflict_detail,
            runtimes,
            config: CodexHarnessConfig {
                default_model_id: settings.default_model_id,
                reasoning_effort: settings.reasoning_effort,
            },
        })
    }

    pub async fn update_codex_config(
        &self,
        config: CodexHarnessConfig,
    ) -> Result<CodexHarnessStatus> {
        let existing = self.store.codex_harness_settings().await?;
        let next = self
            .store
            .set_codex_harness_settings(CodexHarnessSettings {
                enabled: existing.enabled,
                default_model_id: config.default_model_id,
                reasoning_effort: config.reasoning_effort,
            })
            .await?;
        if next.enabled {
            self.apply_codex(&next).await?;
        }
        self.codex_status(false).await
    }

    pub async fn set_codex_enabled(&self, enabled: bool) -> Result<CodexHarnessStatus> {
        let mut settings = self.store.codex_harness_settings().await?;
        settings.enabled = enabled;
        if enabled {
            self.apply_codex(&settings).await?;
        } else {
            tokio::task::spawn_blocking(codex::restore)
                .await
                .map_err(|error| Error::Store(format!("codex restore task failed: {error}")))??;
        }
        self.store.set_codex_harness_settings(settings).await?;
        self.codex_status(true).await
    }

    pub async fn test_codex(&self) -> Result<HarnessConnectivityResult> {
        let settings = self.store.codex_harness_settings().await?;
        let local_config = tokio::task::spawn_blocking(codex::read_local_default_model)
            .await
            .map_err(|error| Error::Store(format!("codex read config task failed: {error}")))?
            .unwrap_or_default();
        let models = listed_models(&self.store, &self.plugins).await?;
        let target_model = local_config.model.or_else(|| {
            resolve_effective_public_id(
                &models,
                control_api::HarnessClient::Codex,
                &[settings.default_model_id.as_deref()],
            )
        });
        let Some(model) = target_model else {
            return Ok(HarnessConnectivityResult {
                passed: false,
                model_id: None,
                http_status: None,
                duration_ms: 0,
                message:
                    "未检测到本机 Codex 默认模型，请先在「供应商与模型」中添加模型或配置 Codex"
                        .into(),
            });
        };
        let reasoning_effort = local_config
            .reasoning_effort
            .or_else(|| settings.reasoning_effort.clone());
        let token = self.store.ensure_harness_token(CODEX_HARNESS_ID).await?;
        let url = format!("{}/responses", self.codex_base_url().await?);
        let mut payload = json!({
            "model": model,
            "input": "Reply with OK.",
            "max_output_tokens": 32,
            "stream": false
        });
        if let Some(effort) = reasoning_effort {
            payload["reasoning"] = json!({ "effort": effort });
        }
        let started = Instant::now();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()?;
        let response = client
            .post(&url)
            .header(codex::CODEX_TOKEN_HEADER, &token)
            .header("x-crbyok-harness-test", "1")
            .json(&payload)
            .send()
            .await;
        let duration_ms = started.elapsed().as_millis() as u64;
        match response {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let body_text = resp.text().await.unwrap_or_default();
                let is_ok = (200..300).contains(&status);
                let reply_text = if is_ok {
                    extract_responses_reply_text(&body_text)
                } else {
                    None
                };
                let (passed, message) = if is_ok && reply_text.is_some() {
                    (true, format!("本机 Codex 默认模型 {model} 调用成功"))
                } else if is_ok {
                    (false, format!("模型 {model} 返回了空响应"))
                } else if status == 404 {
                    (
                        false,
                        format!("本机 Codex 默认模型「{model}」未在 CR BYOK 中匹配到可用模型，请先添加或选择默认模型"),
                    )
                } else {
                    (
                        false,
                        extract_error_message(&body_text)
                            .unwrap_or_else(|| format!("HTTP {status}")),
                    )
                };
                Ok(HarnessConnectivityResult {
                    passed,
                    model_id: Some(model),
                    http_status: Some(status),
                    duration_ms,
                    message,
                })
            }
            Err(error) => Ok(HarnessConnectivityResult {
                passed: false,
                model_id: Some(model),
                http_status: None,
                duration_ms,
                message: error.to_string(),
            }),
        }
    }

    pub async fn claude_code_status(&self, force_refresh: bool) -> Result<ClaudeCodeHarnessStatus> {
        let settings = self.store.claude_code_harness_settings().await?;
        let base_url = self.claude_code_base_url().await?;
        let config_path = claude_code::settings_path()?.display().to_string();
        let onboarding_path = claude_code::onboarding_path()?.display().to_string();
        let has_token = self
            .store
            .harness_token(CLAUDE_CODE_HARNESS_ID)
            .await?
            .is_some();
        let models = listed_models(&self.store, &self.plugins).await?;
        let resolved_default_model_public_id = resolve_effective_public_id(
            &models,
            control_api::HarnessClient::ClaudeCode,
            &[
                settings.default_model_id.as_deref(),
                settings.sonnet_model_id.as_deref(),
                settings.opus_model_id.as_deref(),
                settings.haiku_model_id.as_deref(),
            ],
        )
        .map(|id| claude_marked_id(&models, &id));
        let base_url_for_inspect = base_url.clone();
        let (inspection, runtimes) = tokio::task::spawn_blocking(move || {
            let inspection = claude_code::inspect(&base_url_for_inspect);
            let runtimes = detect::detect_claude_code_runtimes(force_refresh);
            (inspection, runtimes)
        })
        .await
        .map_err(|error| Error::Store(format!("claude code status task failed: {error}")))?;
        let inspection = inspection?;
        Ok(ClaudeCodeHarnessStatus {
            enabled: settings.enabled,
            config_state: inspection.state,
            config_path,
            onboarding_path,
            base_url,
            has_token,
            resolved_default_model_public_id,
            conflict_detail: inspection.conflict_detail,
            runtimes,
            config: ClaudeCodeHarnessConfig {
                default_model_id: settings.default_model_id,
                opus_model_id: settings.opus_model_id,
                sonnet_model_id: settings.sonnet_model_id,
                haiku_model_id: settings.haiku_model_id,
                skip_onboarding: settings.skip_onboarding,
            },
        })
    }

    pub async fn update_claude_code_config(
        &self,
        config: ClaudeCodeHarnessConfig,
    ) -> Result<ClaudeCodeHarnessStatus> {
        let existing = self.store.claude_code_harness_settings().await?;
        let next = self
            .store
            .set_claude_code_harness_settings(ClaudeCodeHarnessSettings {
                enabled: existing.enabled,
                default_model_id: config.default_model_id,
                opus_model_id: config.opus_model_id,
                sonnet_model_id: config.sonnet_model_id,
                haiku_model_id: config.haiku_model_id,
                skip_onboarding: config.skip_onboarding,
            })
            .await?;
        if next.enabled {
            self.apply_claude_code(&next).await?;
        }
        self.claude_code_status(false).await
    }

    pub async fn set_claude_code_enabled(&self, enabled: bool) -> Result<ClaudeCodeHarnessStatus> {
        let mut settings = self.store.claude_code_harness_settings().await?;
        settings.enabled = enabled;
        if enabled {
            self.apply_claude_code(&settings).await?;
        } else {
            tokio::task::spawn_blocking(claude_code::restore)
                .await
                .map_err(|error| {
                    Error::Store(format!("claude code restore task failed: {error}"))
                })??;
        }
        self.store
            .set_claude_code_harness_settings(settings)
            .await?;
        self.claude_code_status(true).await
    }

    pub async fn test_claude_code(&self) -> Result<HarnessConnectivityResult> {
        let settings = self.store.claude_code_harness_settings().await?;
        let local_model = tokio::task::spawn_blocking(claude_code::read_local_default_model)
            .await
            .map_err(|error| Error::Store(format!("claude read config task failed: {error}")))?
            .unwrap_or(None);
        let models = listed_models(&self.store, &self.plugins).await?;
        let target_model = local_model.or_else(|| {
            resolve_effective_public_id(
                &models,
                control_api::HarnessClient::ClaudeCode,
                &[
                    settings.default_model_id.as_deref(),
                    settings.sonnet_model_id.as_deref(),
                    settings.opus_model_id.as_deref(),
                    settings.haiku_model_id.as_deref(),
                ],
            )
            .map(|id| claude_marked_id(&models, &id))
        });
        let Some(model) = target_model else {
            return Ok(HarnessConnectivityResult {
                passed: false,
                model_id: None,
                http_status: None,
                duration_ms: 0,
                message: "未检测到本机 Claude Code 默认模型，请先在「供应商与模型」中添加模型或配置 Claude Code".into(),
            });
        };
        let token = self
            .store
            .ensure_harness_token(CLAUDE_CODE_HARNESS_ID)
            .await?;
        let url = format!("{}/v1/messages", self.claude_code_base_url().await?);
        let started = Instant::now();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()?;
        let response = client
            .post(&url)
            .bearer_auth(&token)
            .header("anthropic-version", "2023-06-01")
            .header("x-crbyok-harness-test", "1")
            .json(&json!({
                "model": model,
                "max_tokens": 32,
                "messages": [{"role": "user", "content": "Reply with OK."}],
                "stream": false
            }))
            .send()
            .await;
        let duration_ms = started.elapsed().as_millis() as u64;
        match response {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let body_text = resp.text().await.unwrap_or_default();
                let is_ok = (200..300).contains(&status);
                let reply_text = if is_ok {
                    extract_messages_reply_text(&body_text)
                } else {
                    None
                };
                let (passed, message) = if is_ok && reply_text.is_some() {
                    (true, format!("本机 Claude Code 默认模型 {model} 调用成功"))
                } else if is_ok {
                    (false, format!("模型 {model} 返回了空响应"))
                } else if status == 404 {
                    (
                        false,
                        format!("本机 Claude Code 默认模型「{model}」未在 CR BYOK 中匹配到可用模型，请先添加或绑定模型"),
                    )
                } else {
                    (
                        false,
                        extract_error_message(&body_text)
                            .unwrap_or_else(|| format!("HTTP {status}")),
                    )
                };
                Ok(HarnessConnectivityResult {
                    passed,
                    model_id: Some(model),
                    http_status: Some(status),
                    duration_ms,
                    message,
                })
            }
            Err(error) => Ok(HarnessConnectivityResult {
                passed: false,
                model_id: Some(model),
                http_status: None,
                duration_ms,
                message: error.to_string(),
            }),
        }
    }

    async fn apply_codex(&self, settings: &CodexHarnessSettings) -> Result<()> {
        let base_url = self.codex_base_url().await?;
        let token = self.store.ensure_harness_token(CODEX_HARNESS_ID).await?;
        let models = listed_models(&self.store, &self.plugins).await?;
        let explicit_model = settings.default_model_id.as_deref().and_then(|id| {
            models
                .iter()
                .find(|item| item.internal_id == id || item.public_id == id)
                .map(|item| item.public_id.clone())
                .or_else(|| Some(id.to_owned()))
        });
        // If no default model was explicitly chosen yet, auto-select the first
        // visible configured model so Codex immediately switches both provider and model.
        let model = explicit_model.or_else(|| {
            models
                .iter()
                .find(|item| item.visible_for(control_api::HarnessClient::Codex))
                .or_else(|| models.first())
                .map(|item| item.public_id.clone())
        });
        let cache_path = codex::models_cache_path().ok();
        let (catalog_json, catalog_efforts) = codex_catalog::render_catalog_json(
            &models,
            model.as_deref(),
            settings.reasoning_effort.as_deref(),
            cache_path.as_deref(),
        )?;
        let spec = codex::CodexApplySpec {
            base_url,
            token,
            model,
            reasoning_effort: settings.reasoning_effort.clone(),
            catalog_json: Some(catalog_json),
            catalog_efforts,
        };
        tokio::task::spawn_blocking(move || codex::apply(&spec))
            .await
            .map_err(|error| Error::Store(format!("codex apply task failed: {error}")))?
    }

    async fn apply_claude_code(&self, settings: &ClaudeCodeHarnessSettings) -> Result<()> {
        let base_url = self.claude_code_base_url().await?;
        let token = self
            .store
            .ensure_harness_token(CLAUDE_CODE_HARNESS_ID)
            .await?;
        let models = listed_models(&self.store, &self.plugins).await?;
        // Auto-select the first visible model when no default/slot was explicitly picked,
        // so enabling Claude Code takeover immediately overrides both provider and models.
        let default_pair = resolve_effective_model_pair(
            &models,
            control_api::HarnessClient::ClaudeCode,
            &[
                settings.default_model_id.as_deref(),
                settings.sonnet_model_id.as_deref(),
                settings.opus_model_id.as_deref(),
                settings.haiku_model_id.as_deref(),
            ],
        );
        let opus_pair = resolve_slot_model_pair(
            &models,
            settings.opus_model_id.as_deref(),
            default_pair.as_ref(),
        );
        let sonnet_pair = resolve_slot_model_pair(
            &models,
            settings.sonnet_model_id.as_deref(),
            default_pair.as_ref(),
        );
        let haiku_pair = resolve_slot_model_pair(
            &models,
            settings.haiku_model_id.as_deref(),
            default_pair.as_ref(),
        );

        let default_model = default_pair
            .as_ref()
            .map(|(id, _)| claude_marked_id(&models, id));
        let opus_model = opus_pair
            .as_ref()
            .map(|(id, _)| claude_marked_id(&models, id));
        let opus_label = opus_pair.as_ref().map(|(_, label)| label.clone());
        let opus_capabilities = claude_capabilities_for_id(&models, opus_model.as_deref());
        let sonnet_model = sonnet_pair
            .as_ref()
            .map(|(id, _)| claude_marked_id(&models, id));
        let sonnet_label = sonnet_pair.as_ref().map(|(_, label)| label.clone());
        let sonnet_capabilities = claude_capabilities_for_id(&models, sonnet_model.as_deref());
        let haiku_model = haiku_pair
            .as_ref()
            .map(|(id, _)| claude_marked_id(&models, id));
        let haiku_label = haiku_pair.as_ref().map(|(_, label)| label.clone());
        let haiku_capabilities = claude_capabilities_for_id(&models, haiku_model.as_deref());
        let model_capabilities = build_claude_capabilities_env(
            &models,
            &[
                default_model.as_deref(),
                opus_model.as_deref(),
                sonnet_model.as_deref(),
                haiku_model.as_deref(),
            ],
        );

        let model_picker_options = build_claude_picker_options(
            &models,
            default_model.as_deref(),
            &[
                ("opus", "Opus", opus_model.as_deref(), opus_label.as_deref()),
                (
                    "sonnet",
                    "Sonnet",
                    sonnet_model.as_deref(),
                    sonnet_label.as_deref(),
                ),
                (
                    "haiku",
                    "Haiku",
                    haiku_model.as_deref(),
                    haiku_label.as_deref(),
                ),
            ],
        );

        let spec = claude_code::ClaudeCodeApplySpec {
            base_url,
            token,
            default_model,
            opus_model,
            opus_label,
            opus_capabilities,
            sonnet_model,
            sonnet_label,
            sonnet_capabilities,
            haiku_model,
            haiku_label,
            haiku_capabilities,
            model_capabilities,
            model_picker_options,
            skip_onboarding: settings.skip_onboarding,
        };
        tokio::task::spawn_blocking(move || claude_code::apply(&spec))
            .await
            .map_err(|error| Error::Store(format!("claude code apply task failed: {error}")))?
    }
}

const CLAUDE_CAPABILITIES_MAX_BYTES: usize = 8_000;
const CLAUDE_1M_SUFFIX: &str = "[1m]";
const CLAUDE_1M_THRESHOLD_TOKENS: u64 = 1_000_000;

fn strip_1m_suffix(id: &str) -> &str {
    let trimmed = id.trim();
    if trimmed.len() >= CLAUDE_1M_SUFFIX.len()
        && trimmed[trimmed.len() - CLAUDE_1M_SUFFIX.len()..].eq_ignore_ascii_case(CLAUDE_1M_SUFFIX)
    {
        &trimmed[..trimmed.len() - CLAUDE_1M_SUFFIX.len()]
    } else {
        trimmed
    }
}

fn has_1m_suffix(id: &str) -> bool {
    strip_1m_suffix(id).len() != id.trim().len()
}

fn model_is_known_1m_family(raw_model_id: &str) -> bool {
    let lower = strip_1m_suffix(raw_model_id).to_ascii_lowercase();
    let tail = lower.rsplit('/').next().unwrap_or(&lower);
    let dashed = tail.replace('.', "-");
    dashed.starts_with("claude-opus-4-6")
        || dashed.starts_with("claude-sonnet-4-6")
        || dashed.starts_with("claude-opus-4-7")
        || dashed.starts_with("claude-opus-5")
        || dashed.starts_with("claude-sonnet-5")
        || dashed.starts_with("gpt-4-1")
        || dashed.starts_with("gpt-5-4")
        || dashed.starts_with("gpt-6")
        || dashed.starts_with("gemini-2-5")
        || dashed.starts_with("gemini-3")
}

fn claude_model_is_1m(model: &ListedModel) -> bool {
    if has_1m_suffix(&model.public_id) || has_1m_suffix(&model.raw_model_id) {
        return true;
    }
    match model.context_window_tokens {
        Some(tokens) => tokens >= CLAUDE_1M_THRESHOLD_TOKENS,
        None => model_is_known_1m_family(&model.raw_model_id),
    }
}

fn claude_marked_id(models: &[ListedModel], id: &str) -> String {
    let base = strip_1m_suffix(id);
    if has_1m_suffix(id) {
        return format!("{base}{CLAUDE_1M_SUFFIX}");
    }
    if let Some(found) = models
        .iter()
        .find(|model| strip_1m_suffix(&model.public_id) == base || model.internal_id == base)
    {
        if claude_model_is_1m(found) {
            return format!("{base}{CLAUDE_1M_SUFFIX}");
        }
    }
    base.to_owned()
}

fn claude_capabilities_from_levels(levels: &[String]) -> Option<String> {
    let mut caps = Vec::new();
    let has_effort = levels.iter().any(|level| {
        matches!(
            level.to_ascii_lowercase().as_str(),
            "low" | "medium" | "high" | "xhigh" | "max"
        )
    });
    if !has_effort {
        return None;
    }
    caps.push("effort");
    let has_max = levels.iter().any(|level| level.eq_ignore_ascii_case("max"));
    let has_xhigh = levels
        .iter()
        .any(|level| level.eq_ignore_ascii_case("xhigh"));
    // Include xhigh_effort whenever xhigh or max is available so Claude Code
    // unlocks both `/effort xhigh` and Ultracode alongside `/effort max`.
    if has_xhigh || has_max {
        caps.push("xhigh_effort");
    }
    if has_max {
        caps.push("max_effort");
    }
    Some(caps.join(","))
}

fn claude_model_capabilities(model: &ListedModel) -> Option<String> {
    if !model.reasoning_levels.is_empty() {
        return claude_capabilities_from_levels(&model.reasoning_levels);
    }
    let lower = model.raw_model_id.to_ascii_lowercase();
    if lower.contains("claude-3")
        || lower.contains("claude-haiku-4-5")
        || lower.contains("claude-haiku-4.5")
        || lower.contains("claude-sonnet-4-5")
        || lower.contains("claude-sonnet-4.5")
    {
        return None;
    }
    if lower.contains("claude-opus-4-5") || lower.contains("claude-opus-4.5") {
        return Some("effort".to_owned());
    }
    Some("effort,xhigh_effort,max_effort".to_owned())
}

fn claude_capabilities_for_id(models: &[ListedModel], public_id: Option<&str>) -> Option<String> {
    let id = strip_1m_suffix(public_id?);
    models
        .iter()
        .find(|model| strip_1m_suffix(&model.public_id) == id || model.internal_id == id)
        .and_then(claude_model_capabilities)
}

fn build_claude_capabilities_env(
    models: &[ListedModel],
    priority_ids: &[Option<&str>],
) -> Option<String> {
    let mut ordered: Vec<&ListedModel> = Vec::with_capacity(models.len());
    for priority in priority_ids.iter().flatten() {
        let base = strip_1m_suffix(priority);
        if let Some(found) = models
            .iter()
            .find(|model| strip_1m_suffix(&model.public_id) == base || model.internal_id == base)
        {
            if !ordered.iter().any(|item| item.public_id == found.public_id) {
                ordered.push(found);
            }
        }
    }
    for model in models {
        if model.visible_for(control_api::HarnessClient::ClaudeCode)
            && !ordered.iter().any(|item| item.public_id == model.public_id)
        {
            ordered.push(model);
        }
    }

    let mut out = String::new();
    for model in ordered {
        let Some(caps) = claude_model_capabilities(model) else {
            continue;
        };
        let normalized_id = strip_1m_suffix(&model.public_id).to_ascii_lowercase();
        if normalized_id.is_empty()
            || normalized_id.contains([';', '=', ','])
            || normalized_id.ends_with('*')
        {
            continue;
        }
        let segment = format!("{normalized_id}={caps}");
        let needed = segment.len() + usize::from(!out.is_empty());
        if out.len() + needed > CLAUDE_CAPABILITIES_MAX_BYTES {
            break;
        }
        if !out.is_empty() {
            out.push(';');
        }
        out.push_str(&segment);
    }
    (!out.is_empty()).then_some(out)
}

fn format_model_label(model: &ListedModel) -> String {
    if model.group_label.is_empty()
        || model
            .display_name
            .to_ascii_lowercase()
            .contains(&model.group_label.to_ascii_lowercase())
    {
        model.display_name.clone()
    } else {
        format!("{} ({})", model.display_name, model.group_label)
    }
}

fn find_model_pair(models: &[ListedModel], id: Option<&str>) -> Option<(String, String)> {
    let trimmed = id.map(str::trim).filter(|value| !value.is_empty())?;
    if let Some(found) = models
        .iter()
        .find(|item| item.internal_id == trimmed || item.public_id == trimmed)
    {
        return Some((found.public_id.clone(), format_model_label(found)));
    }
    Some((trimmed.to_owned(), trimmed.to_owned()))
}

fn resolve_effective_model_pair(
    models: &[ListedModel],
    client: control_api::HarnessClient,
    candidates: &[Option<&str>],
) -> Option<(String, String)> {
    for candidate in candidates {
        if let Some(pair) = find_model_pair(models, *candidate) {
            return Some(pair);
        }
    }
    models
        .iter()
        .find(|item| item.visible_for(client))
        .or_else(|| models.first())
        .map(|item| (item.public_id.clone(), format_model_label(item)))
}

fn resolve_effective_public_id(
    models: &[ListedModel],
    client: control_api::HarnessClient,
    candidates: &[Option<&str>],
) -> Option<String> {
    resolve_effective_model_pair(models, client, candidates).map(|(id, _)| id)
}

fn resolve_slot_model_pair(
    models: &[ListedModel],
    explicit: Option<&str>,
    fallback: Option<&(String, String)>,
) -> Option<(String, String)> {
    find_model_pair(models, explicit).or_else(|| fallback.cloned())
}

fn build_claude_picker_options(
    models: &[ListedModel],
    default_public_id: Option<&str>,
    tiers: &[(&str, &str, Option<&str>, Option<&str>)],
) -> Vec<claude_code::ClaudeModelPickerOption> {
    let default_base = default_public_id.map(strip_1m_suffix);
    let mut ordered: Vec<&ListedModel> = models
        .iter()
        .filter(|model| {
            let model_base = strip_1m_suffix(&model.public_id);
            model.visible_for(control_api::HarnessClient::ClaudeCode)
                || default_base == Some(model_base)
                || tiers
                    .iter()
                    .any(|(_, _, tier_id, _)| tier_id.map(strip_1m_suffix) == Some(model_base))
        })
        .collect();
    if let Some(default_base) = default_base {
        if let Some(pos) = ordered
            .iter()
            .position(|model| strip_1m_suffix(&model.public_id) == default_base)
        {
            let primary = ordered.remove(pos);
            ordered.insert(0, primary);
        }
    }

    let mut options: Vec<claude_code::ClaudeModelPickerOption> = ordered
        .into_iter()
        .map(|model| {
            let description = if model.group_label.is_empty() {
                "via CR BYOK".to_owned()
            } else {
                format!("{} · via CR BYOK", model.group_label)
            };
            claude_code::ClaudeModelPickerOption {
                model: claude_marked_id(models, &model.public_id),
                label: format_model_label(model),
                description,
            }
        })
        .collect();

    // Include tier alias entries (`opus`, `sonnet`, `haiku`) after concrete models so
    // IDE extensions / CLI workflows matching tier words resolve to CR BYOK models.
    if !options.is_empty() {
        for (tier_word, tier_title, tier_model, tier_label) in tiers {
            if let Some(model_id) = tier_model {
                let display = tier_label.unwrap_or(model_id);
                options.push(claude_code::ClaudeModelPickerOption {
                    model: (*tier_word).to_owned(),
                    label: format!("{display} ({tier_title})"),
                    description: "via CR BYOK".to_owned(),
                });
            }
        }
    }

    options
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_model(
        public_id: &str,
        raw_model_id: &str,
        context_window_tokens: Option<u64>,
    ) -> ListedModel {
        ListedModel {
            public_id: public_id.into(),
            internal_id: format!("id:{public_id}"),
            raw_model_id: raw_model_id.into(),
            display_name: raw_model_id.into(),
            group_label: "Provider".into(),
            visible_clients: control_api::HarnessClient::all(),
            context_window_tokens,
            reasoning_levels: vec![],
            images: true,
        }
    }

    #[test]
    fn claude_1m_suffix_marks_1m_models_without_touching_200k_or_capabilities() {
        let models = vec![
            sample_model("Provider/big-custom", "big-custom", Some(1_000_000)),
            sample_model("Provider/small-200k", "claude-opus-4-6", Some(200_000)),
            sample_model("Provider/gpt-5.4", "gpt-5.4", None),
            sample_model("Provider/already[1m]", "already[1m]", Some(1_000_000)),
        ];

        assert_eq!(
            claude_marked_id(&models, "Provider/big-custom"),
            "Provider/big-custom[1m]"
        );
        assert_eq!(
            claude_marked_id(&models, "Provider/small-200k"),
            "Provider/small-200k"
        );
        assert_eq!(
            claude_marked_id(&models, "Provider/gpt-5.4"),
            "Provider/gpt-5.4[1m]"
        );
        assert_eq!(
            claude_marked_id(&models, "Provider/already[1m]"),
            "Provider/already[1m]"
        );

        let picker = build_claude_picker_options(
            &models,
            Some("Provider/big-custom[1m]"),
            &[(
                "opus",
                "Opus",
                Some("Provider/big-custom[1m]"),
                Some("big-custom"),
            )],
        );
        assert_eq!(picker[0].model, "Provider/big-custom[1m]");
        assert_eq!(picker[1].model, "Provider/small-200k");
        assert_eq!(picker[2].model, "Provider/gpt-5.4[1m]");
        assert_eq!(picker.last().unwrap().model, "opus");

        let caps =
            build_claude_capabilities_env(&models, &[Some("Provider/big-custom[1m]")]).unwrap();
        assert!(caps.starts_with("provider/big-custom=effort,xhigh_effort,max_effort"));
        assert!(!caps.contains("[1m]"));
    }
}

fn extract_responses_reply_text(body: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    if let Some(text) = parsed
        .get("output_text")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(text.to_owned());
    }
    let output = parsed.get("output")?.as_array()?;
    let mut combined = String::new();
    for item in output {
        if let Some(parts) = item.get("content").and_then(serde_json::Value::as_array) {
            for part in parts {
                if let Some(text) = part.get("text").and_then(serde_json::Value::as_str) {
                    combined.push_str(text);
                }
            }
        }
    }
    let trimmed = combined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn extract_messages_reply_text(body: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let content = parsed.get("content")?.as_array()?;
    let mut combined = String::new();
    for block in content {
        if let Some(text) = block.get("text").and_then(serde_json::Value::as_str) {
            combined.push_str(text);
        }
    }
    let trimmed = combined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn extract_error_message(body: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    parsed
        .get("error")
        .and_then(|err| err.get("message").or(Some(err)))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}
