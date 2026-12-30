//! Initializes and configures SQLite storage.
use std::{path::PathBuf, str::FromStr, sync::Arc, time::Duration};

use sqlx::{
    sqlite::{
        SqliteAutoVacuum, SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions,
        SqliteSynchronous,
    },
    SqlitePool,
};

use crate::{config::RunMode, secrets::SecretVault, Error, Result};

use super::{
    cas::{ObjectPaths, ObjectStore},
    integrity::Integrity,
    jobs::{IntegrityReport, JobRegistry},
    migrations::{self, DatabaseKind},
    reserve,
    reset::apply_pending_runtime_reset,
    writer::WriteCoordinator,
};

/// SQLite `PRAGMA application_id` identifying the config database ("CBKC").
const CONFIG_APPLICATION_ID: i64 = 0x4342_4B43;
/// SQLite `PRAGMA application_id` identifying the runtime database ("CBKR").
pub(super) const RUNTIME_APPLICATION_ID: i64 = 0x4342_4B52;

/// Runtime quota signals shared by recorders and the retention task.
#[derive(Default)]
pub(crate) struct QuotaSignals {
    pub(crate) changed: tokio::sync::Notify,
    pub(crate) pause_details: std::sync::atomic::AtomicBool,
}

#[derive(Clone)]
pub struct Store {
    /// Conversation, call, checkpoint, and trace data for this process.
    pub(crate) pool: SqlitePool,
    /// Models and settings remain durable in lite mode.
    pub(crate) configuration_pool: SqlitePool,
    pub(crate) writes: WriteCoordinator,
    pub(crate) database_path: PathBuf,
    pub(crate) configuration_path: PathBuf,
    /// Where API keys, the proxy password and the external API key live.
    pub(crate) secrets: Arc<dyn SecretVault>,
    /// Immutable payloads live outside SQLite; see `storage::cas`.
    pub(crate) objects: ObjectStore,
    /// Cancellation registry for persisted background storage jobs.
    pub(crate) jobs: JobRegistry,
    pub(crate) quota_signals: Arc<QuotaSignals>,
    pub(super) integrity: Arc<Integrity>,
    run_mode: RunMode,
}

impl Store {
    /// Opens exactly the requested database, without applying the saved boot mode.
    ///
    /// Never touches the real OS credential store while testing: the workspace
    /// tests may run on a machine whose Keychain is locked or prompts for
    /// access, which would both hang CI and leave stray entries behind.
    pub async fn connect(database_url: &str) -> Result<Self> {
        let (config_url, runtime_url) = crate::config::split_database_url(database_url);
        Self::connect_databases(&config_url, &runtime_url).await
    }

    /// Opens the database against a specific credential backend.
    pub async fn connect_with_vault(
        database_url: &str,
        secrets: Arc<dyn SecretVault>,
    ) -> Result<Self> {
        let (config_url, runtime_url) = crate::config::split_database_url(database_url);
        Self::connect_databases_with_vault(&config_url, &runtime_url, secrets).await
    }

    pub async fn connect_databases(config_url: &str, runtime_url: &str) -> Result<Self> {
        Self::connect_databases_with_vault(config_url, runtime_url, default_vault(config_url)).await
    }

    pub async fn connect_databases_with_vault(
        config_url: &str,
        runtime_url: &str,
        secrets: Arc<dyn SecretVault>,
    ) -> Result<Self> {
        Self::connect_databases_for_run_mode_with_vault(
            config_url,
            runtime_url,
            Some(RunMode::Standard),
            secrets,
        )
        .await
    }

    /// Keeps configuration in the original database and starts fresh runtime
    /// storage when lite mode was selected for this launch.
    pub async fn connect_for_run_mode(
        database_url: &str,
        override_mode: Option<RunMode>,
    ) -> Result<Self> {
        let (config_url, runtime_url) = crate::config::split_database_url(database_url);
        Self::connect_databases_for_run_mode(&config_url, &runtime_url, override_mode).await
    }

    pub async fn connect_databases_for_run_mode(
        config_url: &str,
        runtime_url: &str,
        override_mode: Option<RunMode>,
    ) -> Result<Self> {
        Self::connect_databases_for_run_mode_with_vault(
            config_url,
            runtime_url,
            override_mode,
            default_vault(config_url),
        )
        .await
    }

    pub async fn connect_databases_for_run_mode_with_vault(
        config_url: &str,
        runtime_url: &str,
        override_mode: Option<RunMode>,
        secrets: Arc<dyn SecretVault>,
    ) -> Result<Self> {
        let store = Self::prepare(config_url, runtime_url, override_mode, secrets, false).await?;
        store.open_history().await?;
        Ok(store)
    }

    pub(crate) async fn open_locked(
        config: &crate::Config,
        _lock: &crate::local_app::ServerProcessLock,
    ) -> Result<Self> {
        Self::prepare(
            &config.config_database_url,
            &config.runtime_database_url,
            config.run_mode,
            default_vault(&config.config_database_url),
            true,
        )
        .await
    }

    async fn prepare(
        config_url: &str,
        runtime_url: &str,
        override_mode: Option<RunMode>,
        secrets: Arc<dyn SecretVault>,
        managed: bool,
    ) -> Result<Self> {
        // Apply an explicit reset even in lite mode, but never open, migrate or
        // recover the inactive on-disk history just to discard it again.
        apply_pending_runtime_reset(runtime_url).await?;
        let (configuration_pool, configuration_path, _) =
            prepare_pool(config_url, DatabaseKind::Config)?;
        initialize_pool(
            &configuration_pool,
            &configuration_path,
            DatabaseKind::Config,
            None,
        )
        .await?;
        let mode = match override_mode {
            Some(mode) => mode,
            None => Self::saved_run_mode(&configuration_pool).await?,
        };
        let runtime_url = if mode == RunMode::Lite {
            "sqlite::memory:"
        } else {
            runtime_url
        };
        let integrity = Integrity::new(managed);
        let (pool, database_path, runtime_memory) =
            prepare_pool(runtime_url, DatabaseKind::Runtime)?;
        let objects = if runtime_memory {
            ObjectStore::memory()
        } else {
            ObjectStore::filesystem(ObjectPaths::under(
                database_path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| std::path::Path::new(".")),
            ))
        };
        let store = Self {
            configuration_pool,
            pool,
            writes: WriteCoordinator::spawn(),
            database_path,
            configuration_path,
            secrets,
            integrity: Arc::new(integrity),
            objects,
            jobs: JobRegistry::default(),
            quota_signals: Arc::default(),
            run_mode: if runtime_memory {
                RunMode::Lite
            } else {
                RunMode::Standard
            },
        };
        Ok(store)
    }

    /// The configuration pool is already usable. Only the startup owner may
    /// access the lazy history pool until verification and recovery complete.
    pub(crate) async fn open_history(&self) -> Result<()> {
        initialize_pool(
            &self.pool,
            &self.database_path,
            DatabaseKind::Runtime,
            Some(&self.integrity),
        )
        .await?;
        if !self.is_memory() {
            reserve::ensure_reserve(&self.database_path, reserve::EMERGENCY_RESERVE_BYTES);
        }
        self.recover_interrupted_storage_jobs().await?;
        Ok(())
    }

    pub fn run_mode(&self) -> RunMode {
        self.run_mode
    }

    pub fn is_memory(&self) -> bool {
        self.run_mode == RunMode::Lite
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn configuration_pool(&self) -> &SqlitePool {
        &self.configuration_pool
    }

    pub fn database_path(&self) -> &std::path::Path {
        &self.database_path
    }

    pub fn configuration_path(&self) -> &std::path::Path {
        &self.configuration_path
    }

    /// Runs bounded integrity verification (`quick_check`, `foreign_key_check`)
    /// across both databases and cleans up any unreferenced CAS staging/trash.
    pub async fn verify_integrity(&self) -> Result<IntegrityReport> {
        let config_check = run_integrity_check(&self.configuration_pool).await?;
        let runtime_check = run_integrity_check(&self.pool).await?;
        let fk_violations = count_foreign_key_violations(&self.pool).await?
            + count_foreign_key_violations(&self.configuration_pool).await?;
        if config_check != "ok" || runtime_check != "ok" || fk_violations != 0 {
            self.invalidate_receipt();
            self.integrity_failure().cancel();
        }
        let removed = if self.integrity_failure().is_cancelled() {
            0
        } else {
            self.sweep_expired_objects(now_ms()).await?.removed_objects
        };
        let config_ok = config_check == "ok";
        let runtime_ok = runtime_check == "ok";
        let detail = if config_ok && runtime_ok && fk_violations == 0 {
            "all integrity and foreign-key checks passed".to_owned()
        } else {
            format!(
                "config={config_check}, runtime={runtime_check}, foreign_key_violations={fk_violations}"
            )
        };
        Ok(IntegrityReport {
            config_ok,
            runtime_ok,
            foreign_key_violations: fk_violations,
            cas_orphans_removed: removed,
            detail,
        })
    }

    /// Releases the preallocated emergency reserve under ENOSPC pressure so
    /// critical state commits can finish.
    pub fn release_emergency_reserve(&self) -> Result<u64> {
        if self.is_memory() {
            return Ok(0);
        }
        reserve::release_reserve(&self.database_path)
    }

    /// Returns whether the emergency reserve file is present on disk.
    pub fn has_emergency_reserve(&self) -> bool {
        !self.is_memory() && reserve::has_reserve(&self.database_path)
    }
}

fn default_vault(config_url: &str) -> Arc<dyn SecretVault> {
    #[cfg(test)]
    {
        let _ = config_url;
        Arc::new(crate::secrets::MemoryVault::default())
    }
    #[cfg(not(test))]
    {
        crate::secrets::open(vault_path_for_config_url(config_url))
    }
}

#[cfg(not(test))]
fn vault_path_for_config_url(config_url: &str) -> Option<PathBuf> {
    let database = config_url
        .trim_start_matches("sqlite://")
        .trim_start_matches("sqlite:");
    let (filename, query) = database.split_once('?').unwrap_or((database, ""));
    let memory = filename == ":memory:"
        || url::form_urlencoded::parse(query.as_bytes())
            .any(|(key, value)| key == "mode" && value == "memory");
    if memory {
        return None;
    }
    let parent = std::path::Path::new(filename)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    Some(parent.join(crate::config::VAULT_FILE_NAME))
}

fn prepare_pool(database_url: &str, kind: DatabaseKind) -> Result<(SqlitePool, PathBuf, bool)> {
    let mut options = SqliteConnectOptions::from_str(database_url)?;
    let database = database_url
        .trim_start_matches("sqlite://")
        .trim_start_matches("sqlite:");
    let (filename, query) = database.split_once('?').unwrap_or((database, ""));
    let memory = filename == ":memory:"
        || options.get_filename() == std::path::Path::new(":memory:")
        || url::form_urlencoded::parse(query.as_bytes())
            .any(|(key, value)| key == "mode" && value == "memory");
    let mut pool_options = SqlitePoolOptions::new();
    if memory {
        // One private connection avoids both cross-Store shared-memory names
        // and shared-cache locking. Never retire its last connection: that
        // would silently discard the schema and every active conversation.
        options = SqliteConnectOptions::from_str("sqlite::memory:")?.shared_cache(false);
        pool_options = pool_options
            .max_connections(1)
            .min_connections(1)
            .idle_timeout(None)
            .max_lifetime(None);
    } else {
        options = options
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Full)
            .auto_vacuum(SqliteAutoVacuum::Incremental);
        // One serialized writer plus read connections: the runtime pool keeps
        // four readers free while a checkpoint commits, and the config pool is
        // small because only settings and models touch it.
        pool_options = pool_options.max_connections(match kind {
            DatabaseKind::Config => 2,
            DatabaseKind::Runtime => 5,
        });
    }
    options = options
        .create_if_missing(true)
        .foreign_keys(true)
        .pragma("trusted_schema", "OFF")
        // Maintenance holds the write lock for as long as a large operation
        // takes. Other writers must wait for it instead of failing the request
        // with "database is locked" after five seconds.
        .busy_timeout(Duration::from_secs(60));
    let database_path = if memory {
        PathBuf::new()
    } else {
        options.get_filename().to_owned()
    };
    if !memory {
        if let Some(parent) = database_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
                set_private_dir_permissions(parent);
            }
        }
    }
    Ok((
        pool_options.connect_lazy_with(options),
        database_path,
        memory,
    ))
}

async fn initialize_pool(
    pool: &SqlitePool,
    database_path: &std::path::Path,
    kind: DatabaseKind,
    lifecycle: Option<&Integrity>,
) -> Result<()> {
    let memory = database_path.as_os_str().is_empty();
    let started = std::time::Instant::now();
    let receipt = match &lifecycle {
        Some(integrity) if !memory => integrity.consume(database_path)?,
        _ => None,
    };

    let previous = match receipt {
        Some((generation, checked)) if Integrity::matches(pool, &generation).await? => {
            Some(checked)
        }
        _ => None,
    };
    tracing::debug!(
        ?kind,
        phase = "connected",
        elapsed_ms = started.elapsed().as_millis() as u64,
        fast_start = previous.is_some(),
        "storage startup"
    );
    if !memory && previous.is_none() {
        let check = startup_integrity_check(pool, kind).await?;
        tracing::debug!(
            ?kind,
            phase = "verified",
            elapsed_ms = started.elapsed().as_millis() as u64,
            "storage startup"
        );
        if check != "ok" {
            return Err(Error::Store(format!(
                "{kind:?} database failed startup quick_check: {check}"
            )));
        }
        stamp_application_id(pool, kind).await?;
    }
    let new_config = kind == DatabaseKind::Config && migrations::is_empty(pool).await?;
    migrations::run(kind, pool, (!memory).then_some(database_path)).await?;
    if new_config {
        super::sidebar_clients::initialize(pool).await?;
    }
    if !memory {
        if previous.is_none()
            && sqlx::query("PRAGMA foreign_key_check")
                .fetch_optional(pool)
                .await?
                .is_some()
        {
            return Err(Error::Store(format!(
                "{kind:?} foreign key violation on startup"
            )));
        }
        if let Some(integrity) = lifecycle {
            integrity.begin(pool, previous).await?;
        }
        harden_database_file_permissions(database_path);
    }
    tracing::debug!(
        ?kind,
        phase = "opened",
        elapsed_ms = started.elapsed().as_millis() as u64,
        "storage startup"
    );
    Ok(())
}

/// The runtime check reads the full history. Map up to SQLite's 2 GiB
/// limit on 64-bit macOS for that scan alone, then restore normal paging
/// before migrating or accepting writes. SQLite still checks every page.
async fn startup_integrity_check(pool: &SqlitePool, kind: DatabaseKind) -> Result<String> {
    if !cfg!(all(target_os = "macos", target_pointer_width = "64")) || kind != DatabaseKind::Runtime
    {
        return run_integrity_check(pool).await;
    }
    let mut connection = pool.acquire().await?;
    let previous: Option<i64> = sqlx::query_scalar("PRAGMA mmap_size")
        .fetch_optional(&mut *connection)
        .await?;
    if previous == Some(0) {
        sqlx::query("PRAGMA mmap_size = 2147418112")
            .execute(&mut *connection)
            .await?;
    }
    let result = sqlx::query_scalar::<_, String>("PRAGMA quick_check(1)")
        .fetch_one(&mut *connection)
        .await?;
    if previous == Some(0) {
        sqlx::query("PRAGMA mmap_size = 0")
            .execute(&mut *connection)
            .await?;
    }
    Ok(result)
}

async fn run_integrity_check(pool: &SqlitePool) -> Result<String> {
    let result: String = sqlx::query_scalar("PRAGMA quick_check(1)")
        .fetch_one(pool)
        .await?;
    Ok(result)
}

async fn count_foreign_key_violations(pool: &SqlitePool) -> Result<i64> {
    let rows = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(pool)
        .await?;
    Ok(rows.len() as i64)
}

async fn stamp_application_id(pool: &SqlitePool, kind: DatabaseKind) -> Result<()> {
    let expected = match kind {
        DatabaseKind::Config => CONFIG_APPLICATION_ID,
        DatabaseKind::Runtime => RUNTIME_APPLICATION_ID,
    };
    let current: i64 = sqlx::query_scalar("PRAGMA application_id")
        .fetch_one(pool)
        .await?;
    if current == 0 {
        sqlx::query(&format!("PRAGMA application_id = {expected}"))
            .execute(pool)
            .await?;
    } else if current != expected {
        return Err(Error::Store(format!(
            "database application_id mismatch for {kind:?}: found {current:#x}, expected {expected:#x}"
        )));
    }
    Ok(())
}

fn set_private_dir_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn harden_database_file_permissions(database_path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [
            database_path.to_path_buf(),
            sidecar(database_path, "-wal"),
            sidecar(database_path, "-shm"),
        ] {
            if path.exists() {
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = database_path;
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// Derives a SQLite sidecar path (`-wal`, `-shm`, `-journal`).
pub(crate) fn sidecar(database_path: &std::path::Path, suffix: &str) -> PathBuf {
    let mut name = database_path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Size in bytes, or 0 when the file does not exist.
pub(crate) fn file_size_bytes(path: &std::path::Path) -> i64 {
    std::fs::metadata(path)
        .map(|metadata| metadata.len() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use crate::{
        model::{
            CanonicalMessage, ConversationId, ModelConfigInput, NewLlmCall, Origin, ProviderType,
            Role,
        },
        storage::{CommitSettings, PortSettings},
    };

    use super::*;

    fn model_input() -> ModelConfigInput {
        serde_json::from_value(serde_json::json!({
            "display_name": "Durable Model",
            "type": "openai",
            "base_url": "https://example.com/v1",
            "api_key": "durable-secret",
            "tooltip_data": "Saved model",
            "model_id": "durable-model"
        }))
        .unwrap()
    }

    fn call(call_id: &str, model_hash: &str) -> NewLlmCall {
        NewLlmCall {
            call_id: call_id.into(),
            run_id: "run".into(),
            conversation_id: "conversation".into(),
            provider_call_index: 0,
            model_hash: model_hash.into(),
            provider_type: ProviderType::OpenAiChat,
            provider_url: "https://example.com".into(),
            request_type: ProviderType::OpenAiChat,
            request_url: "https://example.com/v1/chat/completions".into(),
            model_id: "durable-model".into(),
            display_name: "Durable Model".into(),
            reasoning_effort: None,
            fast: false,
            message_count: 1,
            tool_count: 0,
            detailed: false,
        }
    }

    #[tokio::test]
    async fn memory_stores_are_isolated_and_keep_their_idle_connection() {
        for url in [
            "sqlite::memory:",
            "sqlite://shared-test?mode=memory&cache=shared",
        ] {
            let first = Store::connect(url).await.unwrap();
            let second = Store::connect(url).await.unwrap();
            assert!(first.is_memory());
            assert_eq!(first.pool.options().get_min_connections(), 1);
            assert_eq!(first.pool.options().get_max_connections(), 1);
            assert_eq!(first.pool.options().get_idle_timeout(), None);
            assert_eq!(first.pool.options().get_max_lifetime(), None);
            let conversation = ConversationId::from("private-conversation");
            let message = CanonicalMessage::text("message", Role::User, Origin::User, "private");
            let checkpoint = first
                .import_checkpoint(&conversation, std::slice::from_ref(&message))
                .await
                .unwrap();
            first.create_model(&model_input()).await.unwrap();
            first.set_detailed_logging(true).await.unwrap();
            assert!(second.conversation(&conversation).await.unwrap().is_none());
            assert!(second.models().await.unwrap().is_empty());
            assert!(!second.detailed_logging().await.unwrap());

            let clone = first.clone();
            drop(first);
            tokio::task::yield_now().await;
            assert_eq!(
                clone.load_checkpoint_messages(checkpoint).await.unwrap(),
                vec![message]
            );
            assert_eq!(clone.pool.size(), 1);
            let filename: String =
                sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
                    .fetch_one(clone.pool())
                    .await
                    .unwrap();
            assert!(filename.is_empty());
            let maintenance = clone.maintain(true).await.unwrap();
            assert_eq!(maintenance.auto_vacuum, 0);
            assert_eq!(clone.storage_report().await.unwrap().file_bytes, 0);
        }
    }

    #[tokio::test]
    async fn lite_skips_inactive_runtime_but_standard_still_rejects_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let config = format!("sqlite://{}", dir.path().join("config.db").display());
        let path = dir.path().join("history.db");
        let runtime = format!("sqlite://{}", path.display());
        let lite = Store::connect_databases_for_run_mode(&config, &runtime, Some(RunMode::Lite))
            .await
            .unwrap();
        assert!(!path.exists());
        lite.set_run_mode(RunMode::Lite).await.unwrap();
        drop(lite);
        std::fs::write(&path, b"invalid database").unwrap();
        let saved = Store::connect_databases_for_run_mode(&config, &runtime, None)
            .await
            .unwrap();
        assert!(saved.is_memory());
        assert!(saved.llm_calls(1).await.unwrap().is_empty());
        assert!(Store::connect_databases(&config, &runtime).await.is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"invalid database");
    }

    #[tokio::test]
    async fn lite_restarts_preserve_models_and_settings_without_persisting_runtime_history() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}",
            directory.path().join("configuration.db").display()
        );
        let standard = Store::connect_for_run_mode(&url, None).await.unwrap();
        let model = standard.create_model(&model_input()).await.unwrap();
        let durable = ConversationId::from("durable-conversation");
        let message =
            CanonicalMessage::text("durable-message", Role::User, Origin::User, "saved history");
        let checkpoint = standard
            .import_checkpoint(&durable, std::slice::from_ref(&message))
            .await
            .unwrap();
        standard
            .start_llm_call(&call("durable-call", &model.id))
            .await
            .unwrap();
        let pending = standard.set_run_mode(RunMode::Lite).await.unwrap();
        assert_eq!(pending.active_run_mode, RunMode::Standard);
        assert!(pending.restart_required);
        assert!(standard.conversation(&durable).await.unwrap().is_some());
        standard.pool.close().await;
        drop(standard);

        let lite = Store::connect_for_run_mode(&url, None).await.unwrap();
        assert_eq!(lite.run_mode(), RunMode::Lite);
        assert!(!lite.run_mode_settings().await.unwrap().restart_required);
        assert!(lite.conversation(&durable).await.unwrap().is_none());
        assert!(lite.llm_calls(10).await.unwrap().is_empty());
        assert!(lite.models().await.unwrap()[0].has_secret);
        let mut input = model_input();
        input.visible_clients = Some(Vec::new());
        lite.update_model(&model.id, &input).await.unwrap();
        let ports = PortSettings {
            proxy_port: 1234,
            service_port: 5678,
        };
        lite.set_port_settings(ports).await.unwrap();
        lite.set_detailed_logging(true).await.unwrap();
        let commit = CommitSettings {
            model_id: model.id.clone(),
            prompt: "keep this setting".into(),
            ..Default::default()
        };
        lite.set_commit_settings(commit.clone()).await.unwrap();
        let ephemeral = ConversationId::from("ephemeral-conversation");
        lite.import_checkpoint(&ephemeral, std::slice::from_ref(&message))
            .await
            .unwrap();
        lite.start_llm_call(&call("ephemeral-call", &model.id))
            .await
            .unwrap();
        assert!(lite.llm_call("ephemeral-call").await.unwrap().is_some());

        let restarted = Store::connect_for_run_mode(&url, None).await.unwrap();
        assert!(restarted.conversation(&ephemeral).await.unwrap().is_none());
        assert!(restarted.llm_calls(10).await.unwrap().is_empty());
        assert!(restarted.models().await.unwrap()[0]
            .visible_clients
            .is_empty());
        assert_eq!(restarted.port_settings().await.unwrap(), ports);
        assert!(restarted.detailed_logging().await.unwrap());
        assert_eq!(restarted.commit_settings().await.unwrap(), commit);
        assert!(lite.conversation(&ephemeral).await.unwrap().is_some());
        let pending = restarted.set_run_mode(RunMode::Standard).await.unwrap();
        assert_eq!(pending.active_run_mode, RunMode::Lite);
        assert!(pending.restart_required);

        let restored = Store::connect_for_run_mode(&url, None).await.unwrap();
        assert_eq!(restored.run_mode(), RunMode::Standard);
        assert!(restored.conversation(&ephemeral).await.unwrap().is_none());
        assert_eq!(
            restored.load_checkpoint_messages(checkpoint).await.unwrap(),
            vec![message]
        );
        assert!(restored.llm_call("durable-call").await.unwrap().is_some());
        assert!(restored.llm_call("ephemeral-call").await.unwrap().is_none());
        assert_eq!(restored.port_settings().await.unwrap(), ports);
        assert!(restored.models().await.unwrap()[0]
            .visible_clients
            .is_empty());

        let overridden = Store::connect_for_run_mode(&url, Some(RunMode::Lite))
            .await
            .unwrap();
        assert_eq!(overridden.run_mode(), RunMode::Lite);
        assert_eq!(
            overridden.run_mode_settings().await.unwrap().run_mode,
            RunMode::Standard
        );
    }

    #[tokio::test]
    async fn lite_model_identity_edits_leave_persisted_call_history_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}",
            directory.path().join("configuration.db").display()
        );
        let standard = Store::connect(&url).await.unwrap();
        let model = standard.create_model(&model_input()).await.unwrap();
        standard
            .start_llm_call(&call("historical-call", &model.id))
            .await
            .unwrap();
        let lite = Store::connect_for_run_mode(&url, Some(RunMode::Lite))
            .await
            .unwrap();
        let mut changed = model_input();
        changed.model_id = "changed-model".into();
        let updated = lite.update_model(&model.id, &changed).await.unwrap();
        lite.start_llm_call(&call("runtime-call", &updated.id))
            .await
            .unwrap();
        lite.delete_model(&updated.id).await.unwrap();
        assert_eq!(
            lite.llm_call("runtime-call")
                .await
                .unwrap()
                .unwrap()
                .model_hash,
            Some(updated.id)
        );
        assert_eq!(
            standard
                .llm_call("historical-call")
                .await
                .unwrap()
                .unwrap()
                .model_hash,
            Some(model.id)
        );
    }
}
