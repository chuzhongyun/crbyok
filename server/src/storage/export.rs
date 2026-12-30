//! Portable 2.x archive export/import and human-readable Markdown export.
//!
//! Security & compatibility contract:
//! - Never exports secrets (API keys, proxy passwords, external API keys).
//! - Marks imported models/proxy/external-API settings with `credential_required`.
//! - Enforces archive size, entry count, per-entry uncompressed size, and strict
//!   relative-path validation against zip-slip / path traversal.
//! - Verifies per-file SHA-256 hashes and the manifest's `archive_sha256` before
//!   mutating any database row.
//! - Imports only the 2.x portable archive format; never reads v1 databases.
use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Read, Write},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

use crate::{
    model::{
        CanonicalMessage, ContentPart, ConversationId, MessageContent, ModelConfigInput, ModelType,
        Role,
    },
    Error, Result,
};

use super::{
    now_ms, BlobId, ClaudeCodeHarnessSettings, ClaudeDesktopHarnessSettings, CodexHarnessSettings,
    CommitSettings, CursorErrorSettings, CursorErrorSettingsInput, DesktopSettings,
    ExternalApiSettingsInput, PluginRegistrySettings, PortSettings, ProxySettingsInput,
    ReviewSettings, StorageQuota, StorageRetention, Store, TabSettings,
    DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
};

/// Current portable archive format version.
pub const PORTABLE_ARCHIVE_FORMAT_VERSION: u32 = 2;
/// Maximum total compressed archive bytes accepted on import (128 MiB).
pub const MAX_IMPORT_ARCHIVE_BYTES: usize = 128 * 1024 * 1024;
/// Maximum zip entries accepted on import.
pub const MAX_IMPORT_ENTRIES: usize = 10_000;
/// Maximum uncompressed bytes for a single zip entry (32 MiB).
pub const MAX_IMPORT_ENTRY_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArchiveManifestFile {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArchiveManifest {
    pub format_version: u32,
    pub storage_layout_version: u32,
    pub exported_at_ms: i64,
    pub files: Vec<ArchiveManifestFile>,
    pub archive_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginModelStateRecord {
    #[serde(default)]
    pub visible_clients: Option<Vec<control_api::HarnessClient>>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub image_generation: bool,
    pub plugin_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ConfigRecord {
    RoutingGroup {
        group: control_api::RoutingGroup,
    },
    Model {
        source_id: String,
        #[serde(default)]
        image_generation: bool,
        sort_order: i64,
        display_name: String,
        group_name: Option<String>,
        #[serde(default)]
        visible_clients: Option<Vec<control_api::HarnessClient>>,
        #[serde(default)]
        hidden: bool,
        model_type: ModelType,
        base_url: String,
        use_full_url: bool,
        tooltip_data: String,
        model_id: String,
        reasoning_effort: Option<String>,
        #[serde(default)]
        supported_reasoning_levels: Vec<String>,
        openai_endpoint: String,
        openai_extra_params_enabled: bool,
        openai_extra_params: serde_json::Value,
        custom_headers_enabled: bool,
        custom_headers: serde_json::Value,
        anthropic_extra_params_enabled: bool,
        anthropic_extra_params: serde_json::Value,
        context_window_tokens: Option<u64>,
        max_completion_tokens: Option<u64>,
        anthropic_max_tokens: Option<u64>,
        anthropic_thinking_effort: Option<String>,
        thinking_budget_tokens: Option<u64>,
        #[serde(default)]
        preset_context: Option<String>,
        #[serde(default)]
        preset_effort: Option<String>,
        #[serde(default)]
        preset_fast: Option<bool>,
        credential_required: bool,
    },
    Settings {
        observability_detailed: bool,
        ports: PortSettings,
        tab: TabSettings,
        desktop: DesktopSettings,
        commit: CommitSettings,
        #[serde(default)]
        review: Option<Box<ReviewSettings>>,
        retention: StorageRetention,
        quota: StorageQuota,
        #[serde(default)]
        plugin_registries: Option<PluginRegistrySettings>,
        #[serde(default)]
        default_headers: Option<super::DefaultHeadersSettings>,
        #[serde(default)]
        redaction: Option<Box<crate::redaction::RedactionSettings>>,
        #[serde(default)]
        codex_harness: Option<CodexHarnessSettings>,
        #[serde(default)]
        claude_code_harness: Option<ClaudeCodeHarnessSettings>,
        #[serde(default)]
        claude_desktop_harness: Option<ClaudeDesktopHarnessSettings>,
        #[serde(default)]
        cursor_error: Option<CursorErrorSettings>,
        #[serde(default)]
        official_models: Option<control_api::CursorOfficialModels>,
        #[serde(default)]
        http2_preferred: Option<bool>,
        #[serde(default)]
        molten_relay_enabled: Option<bool>,
        proxy_mode: super::ProxyMode,
        proxy_address: String,
        proxy_auth_enabled: bool,
        proxy_username: String,
        proxy_credential_required: bool,
        external_api_enabled: bool,
        external_api_credential_required: bool,
    },
    PluginModelState(PluginModelStateRecord),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ConversationRecord {
    conversation_id: String,
    updated_at_ms: i64,
    pinned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct MessageRecord {
    conversation_id: String,
    message: CanonicalMessage,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ArchiveImportReport {
    pub models_imported: usize,
    pub models_skipped: usize,
    pub settings_imported: bool,
    pub conversations_imported: usize,
    pub attachments_imported: usize,
    pub credential_required_count: usize,
    pub warnings: Vec<String>,
    /// Non-secret plugin model enable/disable flags parsed from `config.jsonl`,
    /// applied by the control layer through `PluginRegistry`.
    #[serde(skip)]
    pub plugin_model_states: Vec<PluginModelStateRecord>,
}

impl Store {
    /// Builds a versioned 2.x portable zip archive containing non-secret
    /// configuration, conversations, messages, and referenced attachments.
    pub async fn export_portable_archive(&self) -> Result<Vec<u8>> {
        self.export_portable_archive_with_plugins(&[]).await
    }

    pub async fn export_portable_archive_with_plugins(
        &self,
        plugin_model_states: &[PluginModelStateRecord],
    ) -> Result<Vec<u8>> {
        self.export_portable_archive_with_options(plugin_model_states, true)
            .await
    }

    pub async fn export_portable_archive_with_options(
        &self,
        plugin_model_states: &[PluginModelStateRecord],
        include_conversations: bool,
    ) -> Result<Vec<u8>> {
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();

        // 1. Config JSONL (models + settings, never exporting any secret).
        let mut config_lines = Vec::new();
        let supported_levels_by_model = self
            .providers()
            .await?
            .into_iter()
            .flat_map(|provider| {
                provider.models.into_iter().map(move |model| {
                    (
                        (model.provider_id, model.model_id),
                        model.supported_reasoning_levels,
                    )
                })
            })
            .collect::<HashMap<_, _>>();
        let chat = self.models().await?;
        let images = self.models_by_purpose(true).await?;
        for (image_generation, model) in chat
            .into_iter()
            .map(|m| (false, m))
            .chain(images.into_iter().map(|m| (true, m)))
        {
            let supported_reasoning_levels = supported_levels_by_model
                .get(&(model.provider_id.clone(), model.model_id.clone()))
                .cloned()
                .unwrap_or_default();
            let record = ConfigRecord::Model {
                source_id: model.id.clone(),
                image_generation,
                sort_order: model.sort_order,
                display_name: model.display_name,
                group_name: model.group_name,
                visible_clients: Some(model.visible_clients.clone()),
                hidden: model.visible_clients.is_empty(),
                model_type: model.model_type,
                base_url: model.base_url,
                use_full_url: model.use_full_url,
                tooltip_data: model.tooltip_data,
                model_id: model.model_id,
                reasoning_effort: model.reasoning_effort,
                supported_reasoning_levels,
                openai_endpoint: model.openai_endpoint,
                openai_extra_params_enabled: model.openai_extra_params_enabled,
                openai_extra_params: model.openai_extra_params,
                custom_headers_enabled: model.custom_headers_enabled,
                custom_headers: model.custom_headers,
                anthropic_extra_params_enabled: model.anthropic_extra_params_enabled,
                anthropic_extra_params: model.anthropic_extra_params,
                context_window_tokens: model.context_window_tokens,
                max_completion_tokens: model.max_completion_tokens,
                anthropic_max_tokens: model.anthropic_max_tokens,
                anthropic_thinking_effort: model.anthropic_thinking_effort,
                thinking_budget_tokens: model.thinking_budget_tokens,
                preset_context: model.preset_context,
                preset_effort: model.preset_effort,
                preset_fast: model.preset_fast,
                credential_required: model.has_secret,
            };
            config_lines.push(serde_json::to_string(&record)?);
        }
        for mut group in self.routing_groups().await? {
            group.enabled = false;
            for member in &mut group.members {
                member.destination.clear();
                member.options.source_group.clear();
                member.options.source_revision.clear();
                member.options.accounts.clear();
            }
            config_lines.push(serde_json::to_string(&ConfigRecord::RoutingGroup {
                group,
            })?);
        }
        let proxy = self.proxy_settings().await?;
        let external = self.external_api_status().await?;
        let settings_record = ConfigRecord::Settings {
            observability_detailed: self.detailed_logging().await?,
            ports: self.port_settings().await?,
            tab: self.tab_settings().await?,
            desktop: self.desktop_settings().await?,
            commit: self.commit_settings().await?,
            review: Some(Box::new(self.review_settings().await?)),
            retention: self.storage_retention().await?,
            quota: self.storage_quota().await?,
            plugin_registries: Some(self.plugin_registry_settings().await?),
            default_headers: Some(self.default_headers_settings().await?),
            redaction: Some(Box::new(self.redaction_settings().await?)),
            codex_harness: Some(self.codex_harness_settings().await?),
            claude_code_harness: Some(self.claude_code_harness_settings().await?),
            claude_desktop_harness: Some(self.claude_desktop_harness_settings().await?),
            cursor_error: Some(self.cursor_error_settings().await?),
            official_models: Some(self.cursor_official_models().await?),
            http2_preferred: Some(self.cursor_http2_preferred().await?),
            molten_relay_enabled: self.cursor_molten_relay_preference().await?,
            proxy_mode: proxy.mode,
            proxy_address: proxy.address,
            proxy_auth_enabled: proxy.auth_enabled,
            proxy_username: proxy.username,
            proxy_credential_required: proxy.has_password,
            external_api_enabled: external.enabled,
            external_api_credential_required: external.has_secret,
        };
        config_lines.push(serde_json::to_string(&settings_record)?);
        for state in plugin_model_states {
            config_lines.push(serde_json::to_string(&ConfigRecord::PluginModelState(
                state.clone(),
            ))?);
        }
        files.insert(
            "config.jsonl".to_owned(),
            config_lines.join("\n").into_bytes(),
        );

        if include_conversations {
            // 2. Conversations JSONL.
            let conversation_rows = sqlx::query(
                "SELECT conversation_id, updated_at_ms, pinned
                 FROM conversations
                 ORDER BY updated_at_ms DESC",
            )
            .fetch_all(&self.pool)
            .await?;
            let mut conversation_lines = Vec::with_capacity(conversation_rows.len());
            for row in conversation_rows {
                let record = ConversationRecord {
                    conversation_id: row.try_get("conversation_id")?,
                    updated_at_ms: row.try_get("updated_at_ms")?,
                    pinned: row.try_get::<i64, _>("pinned")? != 0,
                };
                conversation_lines.push(serde_json::to_string(&record)?);
            }
            files.insert(
                "conversations.jsonl".to_owned(),
                conversation_lines.join("\n").into_bytes(),
            );

            // 3. Messages JSONL.
            let message_rows = sqlx::query(
                "SELECT conversation_id, payload_json
                 FROM messages
                 ORDER BY created_at_ms ASC, message_id ASC",
            )
            .fetch_all(&self.pool)
            .await?;
            let mut message_lines = Vec::with_capacity(message_rows.len());
            for row in message_rows {
                let conversation_id: String = row.try_get("conversation_id")?;
                let payload_json: String = row.try_get("payload_json")?;
                if let Ok(message) = serde_json::from_str::<CanonicalMessage>(&payload_json) {
                    let record = MessageRecord {
                        conversation_id,
                        message,
                    };
                    message_lines.push(serde_json::to_string(&record)?);
                }
            }
            files.insert(
                "messages.jsonl".to_owned(),
                message_lines.join("\n").into_bytes(),
            );

            // 4. Referenced attachment CAS objects.
            let attachment_digests = sqlx::query_scalar::<_, Vec<u8>>(
                "SELECT DISTINCT digest FROM message_attachments ORDER BY digest ASC",
            )
            .fetch_all(&self.pool)
            .await?;
            for raw in attachment_digests {
                if let Ok(blob_id) = BlobId::from_bytes(&raw) {
                    if let Some(data) = self.get_blob(&blob_id).await? {
                        files.insert(format!("attachments/{}", blob_id.to_hex()), data);
                    }
                }
            }
        }

        // 5. Build manifest with per-file SHA-256 and final archive checksum.
        let manifest_files: Vec<ArchiveManifestFile> = files
            .iter()
            .map(|(path, data)| ArchiveManifestFile {
                path: path.clone(),
                sha256: sha256_hex(data),
                bytes: data.len() as u64,
            })
            .collect();
        let archive_sha256 = compute_archive_checksum(&manifest_files);
        let manifest = ArchiveManifest {
            format_version: PORTABLE_ARCHIVE_FORMAT_VERSION,
            storage_layout_version: crate::config::STORAGE_LAYOUT_VERSION,
            exported_at_ms: now_ms(),
            files: manifest_files,
            archive_sha256,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;

        let mut buffer = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buffer);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file("manifest.json", options).map_err(|error| {
                Error::Store(format!("failed to write archive manifest: {error}"))
            })?;
            zip.write_all(&manifest_bytes)?;
            for (path, data) in &files {
                zip.start_file(path, options)
                    .map_err(|error| Error::Store(format!("failed to write {path}: {error}")))?;
                zip.write_all(data)?;
            }
            zip.finish()
                .map_err(|error| Error::Store(format!("failed to finalize archive: {error}")))?;
        }
        Ok(buffer.into_inner())
    }

    /// Validates and imports a versioned 2.x portable zip archive.
    ///
    /// Never overwrites an existing model unless `overwrite_existing` is true.
    /// Imported models and credentialed settings always start without secrets
    /// and report `credential_required_count`.
    pub async fn import_portable_archive(
        &self,
        archive_bytes: &[u8],
        overwrite_existing: bool,
    ) -> Result<ArchiveImportReport> {
        self.invalidate_receipt();
        if archive_bytes.is_empty() {
            return Err(Error::Config("portable archive is empty".into()));
        }
        if archive_bytes.len() > MAX_IMPORT_ARCHIVE_BYTES {
            return Err(Error::Config(format!(
                "portable archive exceeds {MAX_IMPORT_ARCHIVE_BYTES} bytes"
            )));
        }

        let mut archive = ZipArchive::new(Cursor::new(archive_bytes))
            .map_err(|error| Error::Config(format!("invalid portable zip archive: {error}")))?;
        if archive.len() > MAX_IMPORT_ENTRIES {
            return Err(Error::Config(format!(
                "portable archive contains too many entries (max {MAX_IMPORT_ENTRIES})"
            )));
        }

        let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| Error::Config(format!("unreadable archive entry: {error}")))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_owned();
            validate_archive_entry_path(&name)?;
            if entry.size() > MAX_IMPORT_ENTRY_BYTES {
                return Err(Error::Config(format!(
                    "archive entry {name} exceeds {MAX_IMPORT_ENTRY_BYTES} bytes"
                )));
            }
            let mut data = Vec::with_capacity(entry.size().min(1024 * 1024) as usize);
            (&mut entry)
                .take(MAX_IMPORT_ENTRY_BYTES + 1)
                .read_to_end(&mut data)?;
            if data.len() as u64 > MAX_IMPORT_ENTRY_BYTES {
                return Err(Error::Config(format!(
                    "archive entry {name} exceeded uncompressed size limit"
                )));
            }
            if entries.insert(name.clone(), data).is_some() {
                return Err(Error::Config(format!("duplicate archive entry: {name}")));
            }
        }

        let manifest_raw = entries
            .get("manifest.json")
            .ok_or_else(|| Error::Config("portable archive is missing manifest.json".into()))?;
        let manifest: ArchiveManifest = serde_json::from_slice(manifest_raw)
            .map_err(|error| Error::Config(format!("invalid archive manifest: {error}")))?;
        if manifest.format_version != PORTABLE_ARCHIVE_FORMAT_VERSION {
            return Err(Error::Config(format!(
                "unsupported portable archive version {} (expected {})",
                manifest.format_version, PORTABLE_ARCHIVE_FORMAT_VERSION
            )));
        }
        let expected_archive_checksum = compute_archive_checksum(&manifest.files);
        if manifest.archive_sha256 != expected_archive_checksum {
            return Err(Error::Config(
                "portable archive checksum verification failed".into(),
            ));
        }

        // Verify every manifest file exists and matches its SHA-256.
        for file in &manifest.files {
            validate_archive_entry_path(&file.path)?;
            let data = entries.get(&file.path).ok_or_else(|| {
                Error::Config(format!("manifest references missing file: {}", file.path))
            })?;
            if data.len() as u64 != file.bytes || sha256_hex(data) != file.sha256 {
                return Err(Error::Config(format!(
                    "checksum mismatch for archive entry {}",
                    file.path
                )));
            }
        }

        let mut report = ArchiveImportReport::default();

        // 1. Import attachments into CAS first so messages can reference them.
        for (path, data) in &entries {
            if let Some(hex_digest) = path.strip_prefix("attachments/") {
                let raw = hex::decode(hex_digest).map_err(|error| {
                    Error::Config(format!("invalid attachment hex {path}: {error}"))
                })?;
                let expected = BlobId::from_bytes(&raw)?;
                let actual = self.put_image_blob(data).await?;
                if actual != expected {
                    return Err(Error::Config(format!(
                        "attachment digest mismatch for {path}"
                    )));
                }
                report.attachments_imported += 1;
            }
        }

        // 2. Import models and settings from config.jsonl.
        if let Some(raw_config) = entries.get("config.jsonl") {
            let text = std::str::from_utf8(raw_config)
                .map_err(|error| Error::Config(format!("config.jsonl is not UTF-8: {error}")))?;
            let existing_models = self.models().await?;
            let mut imported = HashMap::new();
            let mut groups = Vec::new();
            let existing_images = self.models_by_purpose(true).await?;
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                let record: ConfigRecord = serde_json::from_str(line).map_err(|error| {
                    Error::Config(format!("invalid record in config.jsonl: {error}"))
                })?;
                match record {
                    ConfigRecord::RoutingGroup { group } => groups.push(group),
                    ConfigRecord::Model {
                        source_id,
                        image_generation,
                        sort_order,
                        display_name,
                        group_name,
                        visible_clients,
                        hidden,
                        model_type,
                        base_url,
                        use_full_url,
                        tooltip_data,
                        model_id,
                        reasoning_effort,
                        supported_reasoning_levels,
                        openai_endpoint,
                        openai_extra_params_enabled,
                        openai_extra_params,
                        custom_headers_enabled,
                        custom_headers,
                        anthropic_extra_params_enabled,
                        anthropic_extra_params,
                        context_window_tokens,
                        max_completion_tokens,
                        anthropic_max_tokens,
                        anthropic_thinking_effort,
                        thinking_budget_tokens,
                        preset_context,
                        preset_effort,
                        preset_fast,
                        credential_required,
                    } => {
                        if image_generation && model_type == ModelType::Anthropic {
                            return Err(Error::Config(
                                "Image generation requires OpenAI Images or Gemini".into(),
                            ));
                        }
                        let candidates = if image_generation {
                            &existing_images
                        } else {
                            &existing_models
                        };
                        let existing = candidates.iter().find(|m| {
                            m.display_name == display_name
                                && m.model_id == model_id
                                && (!image_generation || m.base_url == base_url)
                        });
                        if existing.is_some() && !overwrite_existing {
                            report.models_skipped += 1;
                            continue;
                        }
                        let input = ModelConfigInput {
                            sort_order,
                            display_name,
                            group_name,
                            visible_clients: visible_clients.or_else(|| hidden.then(Vec::new)),
                            model_type,
                            base_url,
                            use_full_url,
                            // Never import secrets from portable archives; ask the user again.
                            api_key: None,
                            clear_credential: true,
                            tooltip_data,
                            model_id,
                            reasoning_effort,
                            supported_reasoning_levels: Some(supported_reasoning_levels),
                            openai_endpoint,
                            openai_extra_params_enabled,
                            openai_extra_params,
                            custom_headers_enabled,
                            custom_headers,
                            anthropic_extra_params_enabled,
                            anthropic_extra_params,
                            context_window_tokens,
                            max_completion_tokens,
                            anthropic_max_tokens,
                            anthropic_thinking_effort,
                            thinking_budget_tokens,
                            preset_context,
                            preset_effort,
                            preset_fast,
                        };
                        // Importing an archive must not grant permission to bill the destination.
                        let new_id = if let Some(existing) = existing {
                            self.update_model_by_purpose(&existing.id, &input, image_generation)
                                .await?;
                            existing.id.clone()
                        } else {
                            self.create_model_without_secret(&input, image_generation)
                                .await?
                        };
                        imported.insert(source_id, new_id);
                        report.models_imported += 1;
                        if credential_required {
                            report.credential_required_count += 1;
                        }
                    }
                    ConfigRecord::Settings {
                        observability_detailed,
                        ports,
                        tab,
                        desktop,
                        commit,
                        review,
                        retention,
                        quota,
                        plugin_registries,
                        default_headers,
                        redaction,
                        codex_harness,
                        claude_code_harness,
                        claude_desktop_harness,
                        cursor_error,
                        official_models,
                        http2_preferred,
                        molten_relay_enabled,
                        proxy_mode,
                        proxy_address,
                        proxy_auth_enabled,
                        proxy_username,
                        proxy_credential_required,
                        external_api_enabled,
                        external_api_credential_required,
                    } => {
                        self.set_detailed_logging(observability_detailed).await?;
                        self.set_port_settings(ports).await?;
                        self.set_tab_settings(tab).await?;
                        self.set_silent_start(desktop.silent_start).await?;
                        self.set_dock_icon_mode(desktop.dock_icon_mode).await?;
                        self.set_commit_settings(commit).await?;
                        if let Some(review) = review {
                            self.set_review_settings(*review).await?;
                        }
                        self.set_storage_retention(retention).await?;
                        if quota.limit_bytes.is_some() {
                            self.set_storage_quota(quota).await?;
                        }
                        if let Some(registries) = plugin_registries {
                            self.set_plugin_registry_settings(registries).await?;
                        }
                        if let Some(headers) = default_headers {
                            self.set_default_headers_settings(headers).await?;
                        }
                        if let Some(redaction) = redaction {
                            self.set_redaction_settings(*redaction).await?;
                        }
                        if let Some(codex) = codex_harness {
                            self.set_codex_harness_settings(codex).await?;
                        }
                        if let Some(claude) = claude_code_harness {
                            self.set_claude_code_harness_settings(claude).await?;
                        }
                        if let Some(claude) = claude_desktop_harness {
                            self.set_claude_desktop_harness_settings(claude).await?;
                        }
                        if let Some(cursor_error) = cursor_error {
                            self.update_cursor_error_settings(CursorErrorSettingsInput {
                                localize_enabled: Some(cursor_error.localize_enabled),
                                interface_locale: Some(cursor_error.interface_locale),
                            })
                            .await?;
                        }
                        if let Some(mode) = official_models {
                            self.set_cursor_official_models(mode).await?;
                        }
                        if let Some(preferred) = http2_preferred {
                            self.set_cursor_http2_preferred(preferred).await?;
                        }
                        if let Some(enabled) = molten_relay_enabled {
                            self.set_cursor_molten_relay_enabled(enabled).await?;
                        }
                        self.set_proxy_settings(ProxySettingsInput {
                            mode: proxy_mode,
                            address: proxy_address,
                            auth_enabled: proxy_auth_enabled,
                            username: proxy_username,
                            password: None,
                            clear_password: false,
                        })
                        .await?;
                        if proxy_credential_required {
                            report.credential_required_count += 1;
                            report.warnings.push(
                                "proxy password was not exported; re-enter it in Settings".into(),
                            );
                        }
                        if external_api_enabled || external_api_credential_required {
                            // Keep external API disabled until the user re-enters the API key.
                            let _ = self
                                .set_external_api_settings(ExternalApiSettingsInput {
                                    enabled: false,
                                    api_key: None,
                                    max_body_size_mib: DEFAULT_EXTERNAL_API_BODY_SIZE_MIB,
                                    clear_credential: false,
                                })
                                .await;
                            report.credential_required_count += 1;
                            report.warnings.push(
                                "external API key was not exported; re-enter it before re-enabling"
                                    .into(),
                            );
                        }
                        report.settings_imported = true;
                    }
                    ConfigRecord::PluginModelState(state) => {
                        report.plugin_model_states.push(state);
                    }
                }
            }
            for mut group in groups {
                let old = group.slug.clone();
                group.enabled = false;
                group.id.clear();
                group.revision.clear();
                group.members.retain_mut(|m| {
                    m.destination.clear();
                    if crate::plugin::parse_model_id(&m.model_id).is_some() {
                        report.warnings.push(format!(
                            "Verify plugin member {} before publishing {old}",
                            m.model_id
                        ));
                        return true;
                    }
                    if let Some(new) = imported.get(&m.model_id) {
                        if group.policy.classifier == m.model_id {
                            group.policy.classifier.clone_from(new);
                        }
                        if group.manual_target.as_ref() == Some(&m.model_id) {
                            group.manual_target = Some(new.clone());
                        }
                        for rule in &mut group.policy.rules {
                            for id in &mut rule.targets {
                                if *id == m.model_id {
                                    id.clone_from(new);
                                }
                            }
                        }
                        m.model_id = new.clone();
                        true
                    } else {
                        report
                            .warnings
                            .push(format!("Missing routing member {} in {old}", m.model_id));
                        false
                    }
                });
                if !group
                    .members
                    .iter()
                    .any(|m| m.enabled && m.model_id == group.policy.classifier)
                {
                    group.policy.classifier.clear();
                }
                group.policy.rules.retain_mut(|r| {
                    r.targets
                        .retain(|id| group.members.iter().any(|m| m.model_id == *id));
                    !r.targets.is_empty()
                });
                if let Err(e) = self.save_routing_group(group, None).await {
                    report
                        .warnings
                        .push(format!("Could not import group {old}: {e}"));
                }
            }
        }

        // 3. Import conversations and messages.
        let mut messages_by_conversation: BTreeMap<String, Vec<CanonicalMessage>> = BTreeMap::new();
        if let Some(raw_messages) = entries.get("messages.jsonl") {
            let text = std::str::from_utf8(raw_messages)
                .map_err(|error| Error::Config(format!("messages.jsonl is not UTF-8: {error}")))?;
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                let record: MessageRecord = serde_json::from_str(line).map_err(|error| {
                    Error::Config(format!("invalid record in messages.jsonl: {error}"))
                })?;
                messages_by_conversation
                    .entry(record.conversation_id)
                    .or_default()
                    .push(record.message);
            }
        }

        if let Some(raw_conversations) = entries.get("conversations.jsonl") {
            let text = std::str::from_utf8(raw_conversations).map_err(|error| {
                Error::Config(format!("conversations.jsonl is not UTF-8: {error}"))
            })?;
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                let record: ConversationRecord = serde_json::from_str(line).map_err(|error| {
                    Error::Config(format!("invalid record in conversations.jsonl: {error}"))
                })?;
                let conversation_id = ConversationId(record.conversation_id.clone());
                let exists = self.conversation(&conversation_id).await?.is_some();
                if exists && !overwrite_existing {
                    continue;
                }
                let messages = messages_by_conversation
                    .remove(&record.conversation_id)
                    .unwrap_or_default();
                let _write = self.writes.lock_low().await;
                let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
                let root = Store::ensure_conversation_tx(&mut tx, &conversation_id).await?;
                if !messages.is_empty() {
                    let checkpoint = Store::append_checkpoint_unchecked_tx(
                        &mut tx,
                        &conversation_id,
                        root,
                        &messages,
                    )
                    .await?;
                    sqlx::query(
                        "UPDATE conversations
                         SET current_checkpoint_id = ?, updated_at_ms = ?, pinned = ?
                         WHERE conversation_id = ?",
                    )
                    .bind(checkpoint.0)
                    .bind(record.updated_at_ms)
                    .bind(if record.pinned { 1_i64 } else { 0_i64 })
                    .bind(conversation_id.as_str())
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE conversations
                         SET updated_at_ms = ?, pinned = ?
                         WHERE conversation_id = ?",
                    )
                    .bind(record.updated_at_ms)
                    .bind(if record.pinned { 1_i64 } else { 0_i64 })
                    .bind(conversation_id.as_str())
                    .execute(&mut *tx)
                    .await?;
                }
                tx.commit().await?;
                report.conversations_imported += 1;
            }
        }

        let _ = self
            .record_storage_event(
                now_ms(),
                "manual",
                "import_portable_archive",
                "archive",
                archive_bytes.len() as i64,
                &report,
            )
            .await;

        Ok(report)
    }

    /// Exports one conversation as a human-readable Markdown transcript.
    pub async fn export_conversation_markdown(&self, conversation_id: &str) -> Result<String> {
        let conv_id = ConversationId(conversation_id.to_owned());
        let Some(conversation) = self.conversation(&conv_id).await? else {
            return Err(Error::RunNotFound(format!(
                "conversation {conversation_id} not found"
            )));
        };
        let messages = self
            .load_checkpoint_messages(conversation.current_checkpoint_id)
            .await?;

        let mut out = String::new();
        out.push_str(&format!("# Conversation `{conversation_id}`\n\n"));
        out.push_str(&format!("- Exported at: {}\n", now_ms()));
        out.push_str(&format!("- Messages: {}\n\n---\n\n", messages.len()));

        for (index, message) in messages.iter().enumerate() {
            let role = match message.role {
                Role::System => "System",
                Role::User => "User",
                Role::Assistant => "Assistant",
                Role::Tool => "Tool",
            };
            out.push_str(&format!("## {}. {role}\n\n", index + 1));
            match &message.content {
                MessageContent::Parts { parts } => {
                    for part in parts {
                        match part {
                            ContentPart::Text { text } => {
                                out.push_str(text);
                                out.push_str("\n\n");
                            }
                            ContentPart::Image { mime_type, data } => {
                                out.push_str(&format!(
                                    "_[Image attachment: {mime_type}, {} bytes]_\n\n",
                                    data.len()
                                ));
                            }
                        }
                    }
                }
                MessageContent::Assistant {
                    text,
                    thinking,
                    tool_calls,
                    ..
                } => {
                    if !thinking.is_empty() {
                        out.push_str("<details><summary>Thinking</summary>\n\n");
                        out.push_str(thinking);
                        out.push_str("\n\n</details>\n\n");
                    }
                    if !text.is_empty() {
                        out.push_str(text);
                        out.push_str("\n\n");
                    }
                    for call in tool_calls {
                        let args = serde_json::to_string_pretty(&call.arguments)
                            .unwrap_or_else(|_| call.arguments.to_string());
                        out.push_str(&format!(
                            "### Tool Call: `{}` (`{}`)\n\n```json\n{}\n```\n\n",
                            call.name, call.call_id, args
                        ));
                    }
                }
                MessageContent::ToolResult(result) => {
                    out.push_str(&format!(
                        "**Tool Result** (`{}`, call `{}`{}):\n\n",
                        result.name,
                        result.call_id,
                        if result.is_error { ", error" } else { "" }
                    ));
                    if !result.content.is_empty() {
                        out.push_str("```\n");
                        out.push_str(&result.content);
                        out.push_str("\n```\n\n");
                    }
                    if let Some(image) = &result.image {
                        out.push_str(&format!(
                            "_[Image attachment: `{}` ({})]_\n\n",
                            image.blob_id, image.mime_type
                        ));
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Rejects path traversal, absolute paths, Windows separators, and unexpected prefixes.
pub fn validate_archive_entry_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(Error::Config(format!("unsafe archive entry path: {path}")));
    }
    let allowed = matches!(
        path,
        "manifest.json" | "config.jsonl" | "conversations.jsonl" | "messages.jsonl"
    ) || path
        .strip_prefix("attachments/")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    if !allowed {
        return Err(Error::Config(format!(
            "unexpected archive entry path: {path}"
        )));
    }
    Ok(())
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn compute_archive_checksum(files: &[ArchiveManifestFile]) -> String {
    let mut sorted: Vec<(&str, &str)> = files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    sorted.sort_unstable();
    let mut hasher = Sha256::new();
    for (path, digest) in sorted {
        hasher.update(path.as_bytes());
        hasher.update(b":");
        hasher.update(digest.as_bytes());
        hasher.update(b"\n");
    }
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_and_unexpected_archive_entries() {
        for bad in [
            "",
            "/etc/passwd",
            "../manifest.json",
            "attachments/../../evil",
            "attachments/not-a-hex-digest",
            "attachments\\deadbeef",
            "random.txt",
            "config.jsonl\0.txt",
        ] {
            assert!(
                validate_archive_entry_path(bad).is_err(),
                "path should be rejected: {bad:?}"
            );
        }
        for good in [
            "manifest.json",
            "config.jsonl",
            "conversations.jsonl",
            "messages.jsonl",
            "attachments/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        ] {
            assert!(
                validate_archive_entry_path(good).is_ok(),
                "path should be accepted: {good:?}"
            );
        }
    }

    #[tokio::test]
    async fn portable_archive_roundtrips_plugin_registries_and_model_states() {
        let dir = tempfile::tempdir().unwrap();
        let src = Store::connect(&format!("sqlite://{}", dir.path().join("src.db").display()))
            .await
            .unwrap();
        let dst = Store::connect(&format!("sqlite://{}", dir.path().join("dst.db").display()))
            .await
            .unwrap();

        src.set_plugin_registry_settings(PluginRegistrySettings {
            custom_registry_urls: vec!["https://plugins.example.com/registry.json".into()],
            community_enabled: false,
            community_registry_url: "https://community.example.com/registry.json".into(),
            update_check_interval: crate::storage::PluginUpdateCheckInterval::Every24Hours,
        })
        .await
        .unwrap();

        let states = vec![PluginModelStateRecord {
            visible_clients: Some(vec![control_api::HarnessClient::Codex]),
            plugin_id: "community.demo".into(),
            provider_id: "demo".into(),
            model_id: "demo-pro".into(),
            display_name: Some("Demo art".into()),
            image_generation: true,
            enabled: false,
        }];
        let bytes = src
            .export_portable_archive_with_plugins(&states)
            .await
            .unwrap();
        let report = dst.import_portable_archive(&bytes, true).await.unwrap();

        assert!(report.settings_imported);
        assert_eq!(report.plugin_model_states, states);
        let imported = dst.plugin_registry_settings().await.unwrap();
        assert_eq!(
            imported.custom_registry_urls,
            vec!["https://plugins.example.com/registry.json".to_owned()]
        );
        assert!(!imported.community_enabled);
        assert_eq!(
            imported.community_registry_url,
            "https://community.example.com/registry.json"
        );
    }

    #[tokio::test]
    async fn portable_archive_roundtrips_redaction_settings() {
        let dir = tempfile::tempdir().unwrap();
        let src = Store::connect(&format!("sqlite://{}", dir.path().join("src.db").display()))
            .await
            .unwrap();
        let dst = Store::connect(&format!("sqlite://{}", dir.path().join("dst.db").display()))
            .await
            .unwrap();

        let expected = crate::redaction::RedactionSettings {
            enabled: true,
            record_audit_log: false,
            mask_secrets: true,
            mask_personal: true,
            shape_secrets: true,
            custom_words: vec!["AcmeSecret".into()],
            custom_words_ignore_case: true,
            custom_words_whole_word: true,
            custom_rules: vec![crate::redaction::CustomRedactionRule {
                label: "INTERNAL".into(),
                prefix: "INT_".into(),
                regex: "INT_[0-9]{4}".into(),
            }],
            allowlist: vec!["public-token".into()],
            actions: [("EMAIL".to_owned(), crate::redaction::RedactionAction::Warn)]
                .into_iter()
                .collect(),
            unmasked_providers: vec!["ollama".into()],
            sensitive_route_model_id: Some("local-model".into()),
            local_model_enabled: true,
            local_model_min_score: 0.75,
        };
        src.set_redaction_settings(expected.clone()).await.unwrap();

        let bytes = src.export_portable_archive().await.unwrap();
        let report = dst.import_portable_archive(&bytes, true).await.unwrap();

        assert!(report.settings_imported);
        let imported = dst.redaction_settings().await.unwrap();
        assert_eq!(imported, expected);
    }

    #[tokio::test]
    async fn config_only_archive_skips_conversations_and_roundtrips_harness_settings() {
        let dir = tempfile::tempdir().unwrap();
        let src = Store::connect(&format!("sqlite://{}", dir.path().join("src.db").display()))
            .await
            .unwrap();
        let dst = Store::connect(&format!("sqlite://{}", dir.path().join("dst.db").display()))
            .await
            .unwrap();

        let conv = ConversationId::new("conv-skip-me");
        let msg = CanonicalMessage {
            message_id: "m1".into(),
            role: Role::User,
            origin: crate::model::Origin::User,
            content: MessageContent::Parts {
                parts: vec![ContentPart::Text {
                    text: "hello".into(),
                }],
            },
            runtime_event_id: None,
        };
        let cp = src.import_checkpoint(&conv, &[msg]).await.unwrap();
        sqlx::query("UPDATE conversations SET current_checkpoint_id = ? WHERE conversation_id = ?")
            .bind(cp.0)
            .bind("conv-skip-me")
            .execute(&src.pool)
            .await
            .unwrap();

        src.set_codex_harness_settings(CodexHarnessSettings {
            enabled: true,
            default_model_id: Some("model-codex".into()),
            reasoning_effort: Some("high".into()),
        })
        .await
        .unwrap();
        src.set_claude_code_harness_settings(ClaudeCodeHarnessSettings {
            enabled: true,
            default_model_id: Some("model-claude".into()),
            opus_model_id: None,
            sonnet_model_id: Some("model-sonnet".into()),
            haiku_model_id: None,
            skip_onboarding: true,
        })
        .await
        .unwrap();
        src.update_cursor_error_settings(CursorErrorSettingsInput {
            localize_enabled: Some(false),
            interface_locale: Some(crate::storage::InterfaceLocale::PtBr),
        })
        .await
        .unwrap();
        src.set_cursor_official_models(control_api::CursorOfficialModels::AutoOnly)
            .await
            .unwrap();
        src.set_cursor_http2_preferred(false).await.unwrap();
        src.set_cursor_molten_relay_enabled(true).await.unwrap();

        let bytes = src
            .export_portable_archive_with_options(&[], false)
            .await
            .unwrap();
        let report = dst.import_portable_archive(&bytes, true).await.unwrap();

        assert!(report.settings_imported);
        assert_eq!(report.conversations_imported, 0);
        assert_eq!(
            dst.codex_harness_settings()
                .await
                .unwrap()
                .default_model_id
                .as_deref(),
            Some("model-codex")
        );
        assert_eq!(
            dst.claude_code_harness_settings()
                .await
                .unwrap()
                .sonnet_model_id
                .as_deref(),
            Some("model-sonnet")
        );
        let cursor_err = dst.cursor_error_settings().await.unwrap();
        assert!(!cursor_err.localize_enabled);
        assert_eq!(
            cursor_err.interface_locale,
            crate::storage::InterfaceLocale::PtBr
        );
        assert_eq!(
            dst.cursor_official_models().await.unwrap(),
            control_api::CursorOfficialModels::AutoOnly
        );
        assert!(!dst.cursor_http2_preferred().await.unwrap());
        assert_eq!(
            dst.cursor_molten_relay_preference().await.unwrap(),
            Some(true)
        );
    }
}
