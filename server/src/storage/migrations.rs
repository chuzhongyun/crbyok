//! Runs the config and runtime schemas as two independent migration sets.
//!
//! The 1.x migration chain is deliberately absent: 2.0 never imports or upgrades
//! 1.x data. `config.sqlite3` owns durable configuration, `runtime.sqlite3` owns
//! resettable runtime state, and each database is verified against its own table
//! set right after migration so a query sent to the wrong pool fails loudly
//! instead of silently hitting an empty table.
use std::{
    collections::BTreeSet,
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};

use sqlx::{migrate::Migrator, SqlitePool};

use crate::{Error, Result};

const MIGRATION_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(2);
const MIGRATION_STAGE_TIMEOUT: Duration = Duration::from_secs(30);

static CONFIG_MIGRATIONS: Migrator = sqlx::migrate!("./migrations/config");
static RUNTIME_MIGRATIONS: Migrator = sqlx::migrate!("./migrations/runtime");

pub(super) fn runtime_version() -> i64 {
    RUNTIME_MIGRATIONS
        .iter()
        .last()
        .expect("runtime migration set")
        .version
}

/// Which schema a connection pool is allowed to see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DatabaseKind {
    Config,
    Runtime,
}

impl DatabaseKind {
    fn label(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Runtime => "runtime",
        }
    }

    fn migrator(self) -> &'static Migrator {
        match self {
            Self::Config => &CONFIG_MIGRATIONS,
            Self::Runtime => &RUNTIME_MIGRATIONS,
        }
    }

    fn owned_tables(self) -> &'static [&'static str] {
        match self {
            Self::Config => &[
                "provider_models",
                "providers",
                "routing_groups",
                "routing_group_members",
                "routing_group_versions",
                "remote_devices",
                "remote_web_binding",
                "remote_web_revocations",
                "service_settings",
            ],
            Self::Runtime => &[
                "cas_objects",
                "checkpoint_messages",
                "conversation_checkpoints",
                "conversation_leases",
                "conversations",
                "cursor_run_trace_artifacts",
                "cursor_run_traces",
                "input_anchors",
                "llm_call_requests",
                "llm_call_response_chunks",
                "llm_calls",
                "message_attachments",
                "messages",
                "overview_hourly",
                "overview_rebuild",
                "route_bindings",
                "route_requests",
                "runs",
                "runtime_generation",
                "storage_events",
                "storage_jobs",
                "tool_round_calls",
                "tool_rounds",
            ],
        }
    }
}

pub(super) async fn run(
    kind: DatabaseKind,
    pool: &SqlitePool,
    database_path: Option<&Path>,
) -> Result<()> {
    let started = std::time::Instant::now();
    tracing::info!(
        schema = kind.label(),
        "running database migrations with diagnostics"
    );
    if let Some(database_path) = database_path {
        log_database_files(database_path);
        log_sqlite_state(pool).await?;
    }

    let migrator = kind.migrator();
    let applied = load_applied_migrations(pool).await?;
    if matches!(kind, DatabaseKind::Config)
        && applied.iter().any(|m| m.version == 15)
        && !applied.iter().any(|m| m.version == 17)
    {
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM provider_models WHERE backup_model_id IS NOT NULL")
                .fetch_all(pool)
                .await?;
        if !ids.is_empty() {
            return Err(Error::Config(format!(
                "Disable existing model backups before upgrading: {}",
                ids.join(", ")
            )));
        }
    }
    let known = migrator
        .iter()
        .map(|migration| format!("{:04} {}", migration.version, migration.description))
        .collect::<Vec<_>>();
    let pending = migrator
        .iter()
        .filter(|migration| {
            !applied
                .iter()
                .any(|applied| applied.version == migration.version)
        })
        .map(|migration| format!("{:04} {}", migration.version, migration.description))
        .collect::<Vec<_>>();

    tracing::info!(schema = kind.label(), known = ?known, "embedded database migrations");
    tracing::info!(
        schema = kind.label(),
        pending = ?pending,
        pending_count = pending.len(),
        "pending database migrations"
    );

    for (index, migration) in migrator.iter().enumerate() {
        if applied
            .iter()
            .any(|applied| applied.version == migration.version)
        {
            continue;
        }
        let stage = format!(
            "{} {:04} {}",
            kind.label(),
            migration.version,
            migration.description
        );
        // SQLx validates the whole embedded set, so run the prefix up to this
        // migration and let the next iteration continue. `ignore_missing` keeps
        // a partially applied history usable after a crash.
        let prefix = Migrator {
            migrations: std::borrow::Cow::Owned(migrator.iter().take(index + 1).cloned().collect()),
            ignore_missing: true,
            ..Migrator::DEFAULT
        };
        run_stage(&stage, prefix.run(pool)).await?;
    }
    run_stage(
        &format!("{} final migration history validation", kind.label()),
        migrator.run(pool),
    )
    .await?;
    verify_table_ownership(kind, pool).await?;
    if kind == DatabaseKind::Runtime && !pending.is_empty() {
        // Keep index creation out of SQLx's mandatory stage on large upgrades.
        // A progress handler interrupts an unusually slow scan on this connection.
        let mut connection = pool.acquire().await?;
        let began = std::time::Instant::now();
        connection
            .lock_handle()
            .await?
            .set_progress_handler(10_000, move || began.elapsed() < Duration::from_secs(10));
        let result = recovery_indexes(&mut connection).await;
        connection.lock_handle().await?.remove_progress_handler();
        match result {
            Err(Error::Database(sqlx::Error::Database(ref e)))
                if e.code().as_deref() == Some("9") =>
            {
                tracing::warn!("recovery indexes deferred to explicit maintenance")
            }
            other => other?,
        }
    }
    tracing::debug!(
        ?kind,
        phase = "migrations",
        elapsed_ms = started.elapsed().as_millis() as u64,
        pending_count = pending.len(),
        "storage startup"
    );
    Ok(())
}

pub(super) async fn recovery_indexes(connection: &mut sqlx::SqliteConnection) -> Result<()> {
    for statement in include_str!("recovery_indexes.sql")
        .split(';')
        .filter(|s| !s.trim().is_empty())
    {
        sqlx::query(statement).execute(&mut *connection).await?;
    }
    Ok(())
}

/// Fails unless the open database contains exactly the tables its schema owns.
///
/// Without this check a query sent to the wrong pool silently searches an empty
/// table: both files used to run the same migration set, so nothing structural
/// caught the mistake.
pub(super) async fn verify_table_ownership(kind: DatabaseKind, pool: &SqlitePool) -> Result<()> {
    let present = sqlite_tables(pool).await?;
    let expected = kind
        .owned_tables()
        .iter()
        .map(|table| (*table).to_owned())
        .collect::<BTreeSet<_>>();
    let unexpected = present.difference(&expected).cloned().collect::<Vec<_>>();
    let missing = expected.difference(&present).cloned().collect::<Vec<_>>();
    if unexpected.is_empty() && missing.is_empty() {
        return Ok(());
    }
    Err(Error::Store(format!(
        "{} database does not match its schema: unexpected tables {:?}, missing tables {:?}",
        kind.label(),
        unexpected,
        missing
    )))
}

pub(super) async fn is_empty(pool: &SqlitePool) -> Result<bool> {
    Ok(sqlite_tables(pool).await?.is_empty() && load_applied_migrations(pool).await?.is_empty())
}

async fn sqlite_tables(pool: &SqlitePool) -> Result<BTreeSet<String>> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master
         WHERE type = 'table'
           AND name NOT LIKE 'sqlite_%'
           AND name <> '_sqlx_migrations'
         ORDER BY name",
    )
    .fetch_all(pool)
    .await?;
    Ok(tables.into_iter().collect())
}

#[derive(Debug)]
struct AppliedMigration {
    version: i64,
}

async fn load_applied_migrations(pool: &SqlitePool) -> Result<Vec<AppliedMigration>> {
    let table_exists: i64 = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM sqlite_master
            WHERE type = 'table' AND name = '_sqlx_migrations'
         )",
    )
    .fetch_one(pool)
    .await?;
    if table_exists == 0 {
        return Ok(Vec::new());
    }
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(pool)
            .await?;
    Ok(versions
        .into_iter()
        .map(|version| AppliedMigration { version })
        .collect())
}

async fn run_stage<F>(stage: &str, future: F) -> Result<()>
where
    F: Future<Output = std::result::Result<(), sqlx::migrate::MigrateError>>,
{
    run_stage_with_limits(
        stage,
        MIGRATION_HEARTBEAT_INTERVAL,
        MIGRATION_STAGE_TIMEOUT,
        future,
    )
    .await
}

async fn run_stage_with_limits<F>(
    stage: &str,
    heartbeat_interval: Duration,
    stage_timeout: Duration,
    future: F,
) -> Result<()>
where
    F: Future<Output = std::result::Result<(), sqlx::migrate::MigrateError>>,
{
    let started = std::time::Instant::now();
    let mut heartbeat = tokio::time::interval(heartbeat_interval);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let deadline = tokio::time::sleep(stage_timeout);
    tokio::pin!(deadline);
    tokio::pin!(future);

    tracing::info!(
        stage,
        timeout_seconds = stage_timeout.as_secs_f64(),
        "database migration stage started"
    );
    loop {
        tokio::select! {
            result = &mut future => {
                let elapsed_ms = started.elapsed().as_millis();
                return match result {
                    Ok(()) => {
                        tracing::info!(stage, elapsed_ms, "database migration stage completed");
                        Ok(())
                    }
                    Err(error) => {
                        tracing::error!(stage, elapsed_ms, %error, "database migration stage failed");
                        Err(error.into())
                    }
                };
            }
            _ = heartbeat.tick() => {
                tracing::warn!(
                    stage,
                    elapsed_ms = started.elapsed().as_millis(),
                    "database migration stage is still running; the database may be locked by another process"
                );
            }
            _ = &mut deadline => {
                let elapsed_seconds = started.elapsed().as_secs();
                tracing::error!(stage, elapsed_seconds, "database migration stage timed out");
                return Err(Error::MigrationTimeout {
                    stage: stage.to_owned(),
                    timeout_seconds: stage_timeout.as_secs(),
                });
            }
        }
    }
}

async fn log_sqlite_state(pool: &SqlitePool) -> Result<()> {
    tracing::info!(
        pool_size = pool.size(),
        pool_idle = pool.num_idle(),
        "reading SQLite runtime state"
    );
    let sqlite_version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(pool)
        .await?;
    let journal_mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(pool)
        .await?;
    let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
        .fetch_one(pool)
        .await?;
    let busy_timeout_ms: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
        .fetch_one(pool)
        .await?;
    let schema_version: i64 = sqlx::query_scalar("PRAGMA schema_version")
        .fetch_one(pool)
        .await?;
    let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
        .fetch_one(pool)
        .await?;
    let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(pool)
        .await?;
    let freelist_count: i64 = sqlx::query_scalar("PRAGMA freelist_count")
        .fetch_one(pool)
        .await?;

    tracing::info!(
        %sqlite_version,
        %journal_mode,
        foreign_keys,
        busy_timeout_ms,
        schema_version,
        page_size,
        page_count,
        freelist_count,
        "SQLite runtime state"
    );
    Ok(())
}

fn log_database_files(database_path: &Path) {
    tracing::info!(
        database_path = %database_path.display(),
        process_id = std::process::id(),
        "SQLite database files"
    );
    log_file("database", database_path);
    log_file("wal", &sidecar_path(database_path, "-wal"));
    log_file("shm", &sidecar_path(database_path, "-shm"));
    log_file("journal", &sidecar_path(database_path, "-journal"));
}

fn log_file(kind: &str, path: &Path) {
    match std::fs::metadata(path) {
        Ok(metadata) => tracing::info!(
            kind,
            path = %path.display(),
            exists = true,
            size_bytes = metadata.len(),
            readonly = metadata.permissions().readonly(),
            "SQLite file state"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => tracing::info!(
            kind,
            path = %path.display(),
            exists = false,
            "SQLite file state"
        ),
        Err(error) => {
            tracing::warn!(kind, path = %path.display(), %error, "failed to read SQLite file state")
        }
    }
}

fn sidecar_path(database_path: &Path, suffix: &str) -> PathBuf {
    let mut path = database_path.as_os_str().to_os_string();
    path.push(suffix);
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::SqlitePoolOptions;

    use super::*;

    async fn memory_pool() -> SqlitePool {
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn runtime_http_version_upgrade_preserves_existing_trace() {
        let pool = memory_pool().await;
        let old = Migrator {
            migrations: std::borrow::Cow::Owned(
                RUNTIME_MIGRATIONS.iter().take(6).cloned().collect(),
            ),
            ..Migrator::DEFAULT
        };
        old.run(&pool).await.unwrap();
        sqlx::query("INSERT INTO cursor_run_traces(request_id,route,status,received_at_ms) VALUES ('old','local_byok','completed',1)").execute(&pool).await.unwrap();
        run(DatabaseKind::Runtime, &pool, None).await.unwrap();
        let result: (String, Option<String>) = sqlx::query_as(
            "SELECT status,cursor_http_version FROM cursor_run_traces WHERE request_id='old'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(result, ("completed".to_owned(), None));
        assert!(
            sqlx::query("UPDATE cursor_run_traces SET cursor_http_version='unknown'")
                .execute(&pool)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn each_schema_creates_only_its_own_tables() {
        let config = memory_pool().await;
        run(DatabaseKind::Config, &config, None).await.unwrap();
        let config_tables = sqlite_tables(&config).await.unwrap();
        assert_eq!(
            config_tables,
            [
                "provider_models",
                "providers",
                "routing_group_members",
                "routing_group_versions",
                "routing_groups",
                "remote_devices",
                "remote_web_binding",
                "remote_web_revocations",
                "service_settings"
            ]
            .into_iter()
            .map(str::to_owned)
            .collect()
        );

        let runtime = memory_pool().await;
        run(DatabaseKind::Runtime, &runtime, None).await.unwrap();
        let runtime_tables = sqlite_tables(&runtime).await.unwrap();
        assert!(runtime_tables.contains("conversations"));
        assert!(runtime_tables.contains("cas_objects"));
        assert!(runtime_tables.contains("route_requests"));
        assert!(runtime_tables.contains("route_bindings"));
        assert!(!runtime_tables.contains("routing_groups"));
        assert!(!runtime_tables.contains("routing_group_members"));
        assert!(!runtime_tables.contains("routing_group_versions"));
        assert!(!runtime_tables.contains("providers"));
        assert!(!runtime_tables.contains("provider_models"));
        assert!(!runtime_tables.contains("remote_devices"));
        assert!(!runtime_tables.contains("service_settings"));
        verify_table_ownership(DatabaseKind::Runtime, &runtime)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn running_the_wrong_schema_against_a_database_is_rejected() {
        let runtime = memory_pool().await;
        run(DatabaseKind::Runtime, &runtime, None).await.unwrap();
        // The applied history belongs to the other schema, so sqlx refuses
        // before a single statement runs.
        run(DatabaseKind::Config, &runtime, None)
            .await
            .expect_err("a runtime database must not accept the config schema");
        // Ownership validation is the second line of defence, and it names the
        // tables that are missing.
        let error = verify_table_ownership(DatabaseKind::Config, &runtime)
            .await
            .expect_err("a runtime database must not validate as config");
        assert!(error.to_string().contains("providers"));
    }

    #[tokio::test]
    async fn config_migration_upgrades_legacy_model_configs_to_providers_and_models() {
        let pool = memory_pool().await;
        // Apply only migration 0001 first.
        let first_only = Migrator {
            migrations: std::borrow::Cow::Owned(
                CONFIG_MIGRATIONS.iter().take(1).cloned().collect(),
            ),
            ignore_missing: true,
            ..Migrator::DEFAULT
        };
        first_only.run(&pool).await.unwrap();
        sqlx::query(
            r#"INSERT INTO model_configs(
                id, secret_ref, has_secret, sort_order, display_name, group_name, hidden,
                model_type, base_url, use_full_url, tooltip_data, model_id, openai_endpoint,
                created_at_ms, updated_at_ms
            ) VALUES (
                'm-1', 'sec-1', 1, 1, 'DeepSeek Pro', 'DeepSeek', 0,
                'openai', 'https://api.deepseek.com', 0, '', 'deepseek-v4-pro', '/v1/chat/completions',
                1000, 2000
            )"#,
        )
        .execute(&pool)
        .await
        .unwrap();

        run(DatabaseKind::Config, &pool, None).await.unwrap();

        let (provider_name, secret_ref): (String, String) =
            sqlx::query_as("SELECT name, secret_ref FROM providers WHERE id = 'provider-m-1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(provider_name, "DeepSeek");
        assert_eq!(secret_ref, "sec-1");

        let (model_id, display_name): (String, String) =
            sqlx::query_as("SELECT model_id, display_name FROM provider_models WHERE id = 'm-1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(model_id, "deepseek-v4-pro");
        assert_eq!(display_name, "DeepSeek Pro");
    }

    #[tokio::test]
    async fn config_migration_0005_allows_gemini_and_preserves_existing_providers() {
        let pool = memory_pool().await;
        sqlx::query("PRAGMA foreign_keys = ON;")
            .execute(&pool)
            .await
            .unwrap();
        let before_gemini = Migrator {
            migrations: std::borrow::Cow::Owned(
                CONFIG_MIGRATIONS.iter().take(4).cloned().collect(),
            ),
            ignore_missing: true,
            ..Migrator::DEFAULT
        };
        before_gemini.run(&pool).await.unwrap();
        sqlx::query(
            r#"INSERT INTO providers(
                id, sort_order, name, model_type, base_url, secret_ref, has_secret,
                created_at_ms, updated_at_ms, enabled, icon
            ) VALUES (
                'p-1', 0, 'OpenAI', 'openai', 'https://api.openai.com', 's-1', 1,
                1000, 2000, 1, 'brand:openai'
            )"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO provider_models(
                id, provider_id, sort_order, model_id, display_name, created_at_ms, updated_at_ms
            ) VALUES ('pm-1', 'p-1', 0, 'gpt-5', 'GPT-5', 1000, 2000)"#,
        )
        .execute(&pool)
        .await
        .unwrap();

        run(DatabaseKind::Config, &pool, None).await.unwrap();

        let (kept_icon, kept_models): (String, i64) = sqlx::query_as(
            "SELECT p.icon, COUNT(m.id) FROM providers p LEFT JOIN provider_models m ON m.provider_id = p.id WHERE p.id = 'p-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(kept_icon, "brand:openai");
        assert_eq!(kept_models, 1);

        sqlx::query(
            r#"INSERT INTO providers(
                id, sort_order, name, model_type, base_url, secret_ref, has_secret,
                created_at_ms, updated_at_ms, enabled, icon
            ) VALUES (
                'p-gemini', 1, 'Google Gemini', 'gemini', 'https://generativelanguage.googleapis.com',
                's-2', 1, 1000, 2000, 1, 'brand:googlegemini'
            )"#,
        )
        .execute(&pool)
        .await
        .expect("gemini provider type must be accepted after migration 0005");
    }

    #[tokio::test]
    async fn config_migration_0008_adds_enabled_to_provider_models_and_preserves_rows() {
        let pool = memory_pool().await;
        sqlx::query("PRAGMA foreign_keys = ON;")
            .execute(&pool)
            .await
            .unwrap();
        let before_enabled = Migrator {
            migrations: std::borrow::Cow::Owned(
                CONFIG_MIGRATIONS.iter().take(7).cloned().collect(),
            ),
            ignore_missing: true,
            ..Migrator::DEFAULT
        };
        before_enabled.run(&pool).await.unwrap();
        sqlx::query(
            r#"INSERT INTO providers(
                id, sort_order, name, model_type, base_url, secret_ref, has_secret,
                created_at_ms, updated_at_ms, enabled, icon
            ) VALUES (
                'p-1', 0, 'OpenAI', 'openai', 'https://api.openai.com', 's-1', 1,
                1000, 2000, 1, 'brand:openai'
            )"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO provider_models(
                id, provider_id, sort_order, model_id, display_name, created_at_ms, updated_at_ms
            ) VALUES ('pm-1', 'p-1', 0, 'gpt-5', 'GPT-5', 1000, 2000)"#,
        )
        .execute(&pool)
        .await
        .unwrap();

        run(DatabaseKind::Config, &pool, None).await.unwrap();

        let (enabled, display_name): (i64, String) =
            sqlx::query_as("SELECT enabled, display_name FROM provider_models WHERE id = 'pm-1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(enabled, 1);
        assert_eq!(display_name, "GPT-5");
        let image_generation: bool =
            sqlx::query_scalar("SELECT image_generation FROM provider_models WHERE id='pm-1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!image_generation);
        sqlx::query("UPDATE provider_models SET image_generation=2 WHERE id='pm-1'")
            .execute(&pool)
            .await
            .expect_err("Image generation flag must be boolean");

        sqlx::query("UPDATE provider_models SET enabled = 2 WHERE id = 'pm-1'")
            .execute(&pool)
            .await
            .expect_err("CHECK(enabled IN (0, 1)) must reject out-of-range values");
    }

    #[tokio::test]
    async fn config_migration_0013_enables_claude_desktop_for_existing_providers() {
        let pool = memory_pool().await;
        let before_desktop = Migrator {
            migrations: std::borrow::Cow::Owned(
                CONFIG_MIGRATIONS.iter().take(12).cloned().collect(),
            ),
            ignore_missing: true,
            ..Migrator::DEFAULT
        };
        before_desktop.run(&pool).await.unwrap();
        sqlx::query(
            r#"INSERT INTO providers(
                id, sort_order, name, icon, enabled, enabled_clients_json, model_type,
                base_url, use_full_url, secret_ref, has_secret, created_at_ms, updated_at_ms
            ) VALUES ('p-1', 0, 'DeepSeek', 'brand:deepseek', 1,
                '["cursor","codex","claude_code"]', 'openai', 'https://api.deepseek.com',
                0, 's-1', 1, 1000, 2000)"#,
        )
        .execute(&pool)
        .await
        .unwrap();

        run(DatabaseKind::Config, &pool, None).await.unwrap();

        let clients: Vec<control_api::HarnessClient> = serde_json::from_str(
            &sqlx::query_scalar::<_, String>(
                "SELECT enabled_clients_json FROM providers WHERE id = 'p-1'",
            )
            .fetch_one(&pool)
            .await
            .unwrap(),
        )
        .unwrap();
        assert_eq!(clients, control_api::HarnessClient::all());
    }

    #[tokio::test]
    async fn a_table_from_the_other_schema_is_rejected() {
        let runtime = memory_pool().await;
        run(DatabaseKind::Runtime, &runtime, None).await.unwrap();
        sqlx::query("CREATE TABLE service_settings(setting_key TEXT PRIMARY KEY)")
            .execute(&runtime)
            .await
            .unwrap();
        let error = verify_table_ownership(DatabaseKind::Runtime, &runtime)
            .await
            .expect_err("a foreign table must fail ownership validation");
        assert!(error.to_string().contains("service_settings"));
    }

    #[tokio::test]
    async fn migrations_are_idempotent() {
        let config = memory_pool().await;
        run(DatabaseKind::Config, &config, None).await.unwrap();
        run(DatabaseKind::Config, &config, None).await.unwrap();
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(&config)
            .await
            .unwrap();
        assert_eq!(
            rows,
            i64::try_from(CONFIG_MIGRATIONS.iter().count()).unwrap()
        );
    }

    #[test]
    fn sqlite_sidecar_paths_preserve_the_database_path() {
        let database = Path::new(r"C:\Users\Test User\crbyok.db");
        assert_eq!(
            sidecar_path(database, "-wal"),
            PathBuf::from(r"C:\Users\Test User\crbyok.db-wal")
        );
    }

    #[tokio::test]
    async fn stalled_migration_stage_returns_a_timeout_error() {
        let result = run_stage_with_limits(
            "config 0001 config",
            Duration::from_millis(2),
            Duration::from_millis(10),
            std::future::pending(),
        )
        .await;

        assert!(matches!(
            result,
            Err(Error::MigrationTimeout { stage, .. })
                if stage == "config 0001 config"
        ));
    }
}
