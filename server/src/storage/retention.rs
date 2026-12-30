//! Expiry policy for disposable data: TTLs, the disk quota, and the pass that
//! applies both.
//!
//! Conversation history is bounded by `prune`; this module bounds everything
//! else — unreferenced CAS objects, staging leftovers, diagnostic traces, call
//! summaries — and reacts when the runtime footprint approaches the configured
//! disk budget.
mod pressure;

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::Serialize;

use crate::{Error, Result};

use super::{available_bytes, total_bytes, CasSweepReport, QuotaLevel, StorageQuota, Store};

/// How long an unreferenced image survives. Long enough to cover the window
/// between writing the object and committing the Message that owns it.
pub(crate) const IMAGE_GRACE_MS: i64 = 24 * 60 * 60 * 1000;
/// Under quota pressure the grace shrinks to this: still long enough for an
/// in-flight Message commit, short enough to release the bytes this pass.
const PRESSURE_IMAGE_GRACE_MS: i64 = 60 * 60 * 1000;
/// Protocol/context cache payloads. A miss is recoverable: `blob_sync` asks the
/// Cursor client for the blob again.
const CACHE_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Raw diagnostic payloads behind trace artifacts.
const TRACE_PAYLOAD_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Full request/response bodies captured when Detailed Observability is enabled.
/// Summary rows in `llm_calls` remain intact for `CALL_SUMMARY_RETENTION_MS`.
const CALL_DETAIL_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Daily application log files under `<data_dir>/logs`.
const LOG_RETENTION_DAYS: i64 = 14;
/// Trace summaries, after their payloads are gone.
const TRACE_SUMMARY_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Call summaries, after their request/response detail is gone.
const CALL_SUMMARY_RETENTION_MS: i64 = 365 * 24 * 60 * 60 * 1000;
/// Fetched web content served back to Cursor. Cheap to fetch again.
const WEB_CACHE_RETENTION_MS: i64 = 24 * 60 * 60 * 1000;
/// Advertisement images served back to the desktop shell. Fetched again from
/// the ad service on demand.
const AD_CACHE_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Semble index snapshots, cloned remote repositories, and any other derived
/// cache entry. Rebuilt on the next search, so an unused index is disposable.
const INDEX_CACHE_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Abandoned cache writes (`.cache-*`, `.clone-*`, `*.tmp`).
const CACHE_STAGING_RETENTION_MS: i64 = 60 * 60 * 1000;
/// Cache subdirectory whose contents are expensive to re-download. It is
/// excluded from the quota and from automatic eviction.
const MODEL_CACHE_DIRECTORY: &str = "models";
/// Cache subdirectory holding user-managed local privacy redaction models
/// (for example AstrLink Guard). Excluded from the quota, never auto-swept;
/// removed only when the user clears the model in Settings.
const REDACTION_MODEL_CACHE_DIRECTORY: &str = "redaction";

/// Free space the process keeps for SQLite commits and the OS. Below this the
/// runtime is under pressure whatever the configured limit says.
const PROTECTED_FREE_SPACE_RESERVE_BYTES: i64 = 512 * 1024 * 1024;

/// What one cache sweep removed from `storage-v1/cache`.
///
/// These files are derived data: Semble rebuilds an index and re-downloads
/// repository clones, and a web cache miss is refetched. Deleting them never
/// touches conversation state.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct CacheSweepReport {
    pub removed_files: i64,
    pub removed_bytes: i64,
    pub failed_deletes: i64,
}

impl CacheSweepReport {
    fn merge(&mut self, other: Self) {
        self.removed_files = self.removed_files.saturating_add(other.removed_files);
        self.removed_bytes = self.removed_bytes.saturating_add(other.removed_bytes);
        self.failed_deletes = self.failed_deletes.saturating_add(other.failed_deletes);
    }
}

/// What one retention pass removed.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct RetentionReport {
    pub objects: CasSweepReport,
    /// Objects and bytes released a second time because the quota was over its
    /// high watermark.
    pub pressure_objects: CasSweepReport,
    pub cache: CacheSweepReport,
    pub logs: ClearLogsReport,
    pub removed_call_details: i64,
    pub removed_call_detail_bytes: i64,
    pub removed_trace_summaries: i64,
    pub removed_call_summaries: i64,
}

impl RetentionReport {
    pub fn is_empty(self) -> bool {
        self.objects.is_empty()
            && self.pressure_objects.is_empty()
            && self.cache.removed_files == 0
            && self.cache.failed_deletes == 0
            && self.logs.removed_files == 0
            && self.removed_call_details == 0
            && self.removed_trace_summaries == 0
            && self.removed_call_summaries == 0
    }

    pub fn removed_bytes(self) -> i64 {
        self.objects
            .removed_bytes
            .saturating_add(self.pressure_objects.removed_bytes)
            .saturating_add(self.cache.removed_bytes)
            .saturating_add(self.logs.removed_bytes)
            .saturating_add(self.removed_call_detail_bytes)
    }
}

/// Where the runtime footprint sits relative to the configured limit.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct QuotaStatus {
    /// False in lite mode and while no disk limit can be computed.
    pub enabled: bool,
    /// The confirmed limit, or `None` while the suggestion is still in use.
    pub configured_limit_bytes: Option<i64>,
    pub limit_bytes: i64,
    pub used_bytes: i64,
    pub object_bytes: i64,
    /// Rebuildable caches under `storage-v1/cache` (Semble indexes, web/ad caches),
    /// excluding local AI models (`redaction/`, `models/`).
    pub cache_bytes: i64,
    pub database_bytes: i64,
    /// Local AI models (`storage-v1/cache/redaction` and `storage-v1/cache/models`).
    pub local_models_bytes: i64,
    /// Installed plugins and plugin runtime under `<data_dir>/plugins`.
    pub plugins_bytes: i64,
    /// Daily log files under `<data_dir>/logs`.
    pub logs_bytes: i64,
    /// Durable config database and settings under `storage-v1/config`.
    pub config_bytes: i64,
    /// Estimated bytes reclaimable by safe cleanup (SQLite freelist + unreferenced
    /// CAS objects + disposable caches).
    pub reclaimable_bytes: i64,
    pub free_bytes: Option<i64>,
    /// The limit this machine would be offered on first launch.
    pub suggested_limit_bytes: i64,
    pub level: QuotaLevel,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ClearLogsReport {
    pub removed_files: i64,
    pub removed_bytes: i64,
}

impl QuotaStatus {
    /// True when disposable data is exhausted and only protected state is left.
    pub fn is_under_pressure(self) -> bool {
        self.level == QuotaLevel::Critical
    }
}

impl Store {
    /// Deletes unreferenced objects and expired diagnostics, then drops every
    /// remaining unreferenced object if the quota is over its high watermark.
    ///
    /// Runs off the serving path. Conversation history is never touched here:
    /// removing it is `prune`'s job, and it is bounded by the retention policy
    /// the user confirmed.
    pub async fn retention_pass(&self, now_ms: i64) -> Result<RetentionReport> {
        let mut report = RetentionReport {
            objects: self.sweep_expired_objects(now_ms).await?,
            ..RetentionReport::default()
        };
        report.cache = self.sweep_cache(now_ms, false).await?;
        report.logs = self.sweep_expired_logs(now_ms).await?;
        let records = self.prune_expired_records(now_ms).await?;
        report.removed_call_details = records.call_details;
        report.removed_call_detail_bytes = records.call_detail_bytes;
        report.removed_trace_summaries = records.trace_summaries;
        report.removed_call_summaries = records.call_summaries;

        self.relieve_pressure(now_ms, &mut report).await?;
        let quota = self.quota_status().await?;
        if !report.is_empty() {
            self.record_storage_event(
                now_ms,
                "automatic",
                "retention_pass",
                "disposable",
                report.removed_bytes(),
                &report,
            )
            .await?;
        }
        if quota.is_under_pressure() {
            tracing::warn!(
                used_bytes = quota.used_bytes,
                limit_bytes = quota.limit_bytes,
                free_bytes = ?quota.free_bytes,
                "storage_pressure: protected data fills the configured quota"
            );
            self.record_storage_event(now_ms, "automatic", "storage_pressure", "quota", 0, &quota)
                .await?;
        }
        Ok(report)
    }

    /// Applies the normal TTLs. Manual maintenance calls this so a button press
    /// and the background pass cannot drift apart.
    pub async fn sweep_expired_objects(&self, now_ms: i64) -> Result<CasSweepReport> {
        self.sweep_objects(&super::SweepCutoffs {
            image_grace_ms: now_ms - IMAGE_GRACE_MS,
            trace_cutoff_ms: now_ms - TRACE_PAYLOAD_RETENTION_MS,
            cache_cutoff_ms: now_ms - CACHE_RETENTION_MS,
        })
        .await
    }

    /// Drops every unreferenced object regardless of age. Only referenced
    /// payloads survive, so this can never break a readable Conversation.
    async fn sweep_under_pressure(&self, now_ms: i64) -> Result<CasSweepReport> {
        let report = self
            .sweep_objects(&super::SweepCutoffs {
                image_grace_ms: now_ms - PRESSURE_IMAGE_GRACE_MS,
                trace_cutoff_ms: now_ms,
                cache_cutoff_ms: now_ms,
            })
            .await?;
        if !report.is_empty() {
            tracing::info!(
                removed_objects = report.removed_objects,
                removed_bytes = report.removed_bytes,
                "quota pressure reclaimed disposable objects"
            );
        }
        Ok(report)
    }

    /// Deletes expired call detail bodies (keeping `llm_calls` summaries) as
    /// well as trace and call summaries past their TTL.
    async fn prune_expired_records(&self, now_ms: i64) -> Result<RecordPruneReport> {
        let _write = self.writes.lock_low().await;
        let call_detail_cutoff_ms = now_ms - CALL_DETAIL_RETENTION_MS;
        let trace_cutoff_ms = now_ms - TRACE_SUMMARY_RETENTION_MS;
        let expired_objects = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT DISTINCT a.digest FROM cursor_run_trace_artifacts a
             JOIN cursor_run_traces t ON t.request_id = a.request_id
             WHERE t.received_at_ms < ?",
        )
        .bind(trace_cutoff_ms)
        .fetch_all(&self.pool)
        .await?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let (expired_req_bytes, expired_chunk_bytes): (i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT COALESCE(SUM(r.byte_count), 0)
                 FROM llm_call_requests r
                 JOIN llm_calls c ON c.call_id = r.call_id
                 WHERE c.created_at_ms < ?1),
                (SELECT COALESCE(SUM(ch.byte_count), 0)
                 FROM llm_call_response_chunks ch
                 JOIN llm_calls c ON c.call_id = ch.call_id
                 WHERE c.created_at_ms < ?1)",
        )
        .bind(call_detail_cutoff_ms)
        .fetch_one(&mut *tx)
        .await?;
        let removed_reqs = sqlx::query(
            "DELETE FROM llm_call_requests
             WHERE call_id IN (SELECT call_id FROM llm_calls WHERE created_at_ms < ?)",
        )
        .bind(call_detail_cutoff_ms)
        .execute(&mut *tx)
        .await?
        .rows_affected() as i64;
        let removed_chunks = sqlx::query(
            "DELETE FROM llm_call_response_chunks
             WHERE call_id IN (SELECT call_id FROM llm_calls WHERE created_at_ms < ?)",
        )
        .bind(call_detail_cutoff_ms)
        .execute(&mut *tx)
        .await?
        .rows_affected() as i64;
        let trace_summaries = sqlx::query("DELETE FROM cursor_run_traces WHERE received_at_ms < ?")
            .bind(trace_cutoff_ms)
            .execute(&mut *tx)
            .await?
            .rows_affected() as i64;
        for statement in [
            "DELETE FROM route_requests WHERE started_at_ms < ?",
            "DELETE FROM route_bindings WHERE updated_at_ms < ?",
        ] {
            sqlx::query(statement)
                .bind(now_ms - CALL_SUMMARY_RETENTION_MS)
                .execute(&mut *tx)
                .await?;
        }
        let call_summaries = sqlx::query("DELETE FROM llm_calls WHERE created_at_ms < ?")
            .bind(now_ms - CALL_SUMMARY_RETENTION_MS)
            .execute(&mut *tx)
            .await?
            .rows_affected() as i64;
        if call_summaries > 0 {
            super::overview::aggregate::expired(&mut tx, now_ms - CALL_SUMMARY_RETENTION_MS)
                .await?;
        }
        tx.commit().await?;
        let objects = expired_objects
            .into_iter()
            .filter_map(|raw| super::BlobId::from_bytes(&raw).ok())
            .collect::<Vec<_>>();
        self.reclaim_objects(&objects).await?;
        let call_details = removed_reqs.max(if removed_chunks > 0 { 1 } else { 0 });
        Ok(RecordPruneReport {
            call_details,
            call_detail_bytes: expired_req_bytes.saturating_add(expired_chunk_bytes),
            trace_summaries,
            call_summaries,
        })
    }

    /// Current footprint against the effective limit.
    ///
    /// The limit is the confirmed one when the user set it, and the suggestion
    /// otherwise, so a fresh install is bounded before anyone opens settings.
    pub async fn quota_status(&self) -> Result<QuotaStatus> {
        let quota = self.storage_quota().await?;
        let (_, object_bytes) = self.object_usage().await?;
        let global = self.global_disk_usage().await?;
        if self.is_memory() {
            return Ok(QuotaStatus {
                enabled: false,
                configured_limit_bytes: quota.limit_bytes,
                limit_bytes: 0,
                used_bytes: object_bytes,
                object_bytes,
                cache_bytes: global.disposable_cache_bytes,
                database_bytes: 0,
                local_models_bytes: global.local_models_bytes,
                plugins_bytes: global.plugins_bytes,
                logs_bytes: global.logs_bytes,
                config_bytes: global.config_bytes,
                reclaimable_bytes: global.disposable_cache_bytes,
                free_bytes: None,
                suggested_limit_bytes: 0,
                level: QuotaLevel::Normal,
            });
        }
        let database = self.storage_report().await?;
        let unreferenced_cas_bytes = self.unreferenced_object_bytes().await?;
        let expired_call_detail_bytes = self
            .expired_call_detail_bytes(super::now_ms() - CALL_DETAIL_RETENTION_MS)
            .await?;
        let freelist_bytes = database.freelist_count.saturating_mul(database.page_size);
        let reclaimable_bytes = freelist_bytes
            .saturating_add(unreferenced_cas_bytes)
            .saturating_add(expired_call_detail_bytes)
            .saturating_add(global.disposable_cache_bytes);
        let directory = self
            .database_path()
            .parent()
            .unwrap_or_else(|| ".".as_ref());
        let free = available_bytes(directory).map(|bytes| bytes as i64);
        let total = total_bytes(directory).map(|bytes| bytes as i64);
        let suggested = suggested_limit_bytes(total, free);
        let limit = quota.limit_bytes.unwrap_or(suggested);
        let used = database
            .file_bytes
            .saturating_add(object_bytes)
            .saturating_add(global.disposable_cache_bytes);
        Ok(QuotaStatus {
            enabled: limit > 0,
            configured_limit_bytes: quota.limit_bytes,
            limit_bytes: limit,
            used_bytes: used,
            object_bytes,
            cache_bytes: global.disposable_cache_bytes,
            database_bytes: database.file_bytes,
            local_models_bytes: global.local_models_bytes,
            plugins_bytes: global.plugins_bytes,
            logs_bytes: global.logs_bytes,
            config_bytes: global.config_bytes,
            reclaimable_bytes,
            free_bytes: free,
            suggested_limit_bytes: suggested,
            level: quota_level(limit, used, free),
        })
    }

    /// Removes historical `crbyok.*.log` files while preserving today's active
    /// log file (both local and UTC dates to stay safe across daily rollover).
    pub async fn clear_old_logs(&self) -> Result<ClearLogsReport> {
        let Some(logs_dir) = self.logs_root() else {
            return Ok(ClearLogsReport::default());
        };
        let local_today = format!("crbyok.{}.log", chrono::Local::now().format("%Y-%m-%d"));
        let utc_today = format!("crbyok.{}.log", chrono::Utc::now().format("%Y-%m-%d"));
        let report = tokio::task::spawn_blocking(move || {
            clear_old_logs_in(&logs_dir, &[local_today.as_str(), utc_today.as_str()])
        })
        .await
        .map_err(|error| Error::Store(format!("clear logs task failed: {error}")))?;
        if report.removed_files > 0 {
            let _ = self
                .record_storage_event(
                    super::now_ms(),
                    "manual",
                    "clear_logs",
                    "logs",
                    report.removed_bytes,
                    &report,
                )
                .await;
        }
        Ok(report)
    }

    async fn expired_call_detail_bytes(&self, cutoff_ms: i64) -> Result<i64> {
        let (req_bytes, chunk_bytes): (i64, i64) = sqlx::query_as(
            "SELECT
                (SELECT COALESCE(SUM(r.byte_count), 0)
                 FROM llm_call_requests r
                 JOIN llm_calls c ON c.call_id = r.call_id
                 WHERE c.created_at_ms < ?1),
                (SELECT COALESCE(SUM(ch.byte_count), 0)
                 FROM llm_call_response_chunks ch
                 JOIN llm_calls c ON c.call_id = ch.call_id
                 WHERE c.created_at_ms < ?1)",
        )
        .bind(cutoff_ms)
        .fetch_one(&self.pool)
        .await?;
        Ok(req_bytes.saturating_add(chunk_bytes))
    }

    async fn sweep_expired_logs(&self, now_ms: i64) -> Result<ClearLogsReport> {
        let Some(logs_dir) = self.logs_root() else {
            return Ok(ClearLogsReport::default());
        };
        let local_today = format!("crbyok.{}.log", chrono::Local::now().format("%Y-%m-%d"));
        let utc_today = format!("crbyok.{}.log", chrono::Utc::now().format("%Y-%m-%d"));
        let cutoff_ms = now_ms - LOG_RETENTION_DAYS * 24 * 60 * 60 * 1000;
        tokio::task::spawn_blocking(move || {
            sweep_expired_logs_in(
                &logs_dir,
                &[local_today.as_str(), utc_today.as_str()],
                cutoff_ms,
            )
        })
        .await
        .map_err(|error| Error::Store(format!("log sweep task failed: {error}")))
    }

    async fn unreferenced_object_bytes(&self) -> Result<i64> {
        // Use a single compound `NOT IN` list subquery so SQLite builds an
        // ephemeral B-tree in O(N + M) instead of scanning
        // `cursor_run_trace_artifacts` (which has no `digest` index) per row.
        let bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(c.byte_count), 0) FROM cas_objects c
             WHERE c.state = 'live'
               AND c.digest NOT IN (
                   SELECT digest FROM message_attachments
                   UNION ALL
                   SELECT digest FROM cursor_run_trace_artifacts
               )",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(bytes)
    }

    fn storage_root(&self) -> Option<PathBuf> {
        if !self.is_memory() {
            let runtime = self.database_path.parent()?;
            if runtime.file_name()? != crate::config::RUNTIME_DIR_NAME {
                return None;
            }
            return runtime.parent().map(Path::to_path_buf);
        }
        if cfg!(test) {
            return None;
        }
        crate::config::managed_data_dir()
            .ok()
            .map(|dir| dir.join(crate::config::STORAGE_DIRECTORY_NAME))
    }

    fn data_root(&self) -> Option<PathBuf> {
        if let Some(storage_root) = self.storage_root() {
            return storage_root.parent().map(Path::to_path_buf);
        }
        if cfg!(test) {
            return None;
        }
        crate::config::managed_data_dir().ok()
    }

    fn logs_root(&self) -> Option<PathBuf> {
        self.data_root().map(|root| root.join("logs"))
    }

    /// Directory that holds rebuildable caches for this runtime.
    ///
    /// The cache lives next to the runtime database inside the storage root
    /// (`storage-v1/runtime/…` → `storage-v1/cache`). A database opened through
    /// a custom URL does not imply a cache location, so it is reported as
    /// absent rather than guessed.
    fn cache_root(&self) -> Option<PathBuf> {
        self.storage_root().map(|root| root.join("cache"))
    }

    async fn global_disk_usage(&self) -> Result<GlobalDiskUsage> {
        let cache_root = self.cache_root();
        let config_root = self.storage_root().map(|root| root.join("config"));
        let plugins_root = self.data_root().map(|root| root.join("plugins"));
        let logs_root = self.logs_root();
        tokio::task::spawn_blocking(move || {
            let (disposable_cache_bytes, local_models_bytes) = cache_root
                .as_deref()
                .map(cache_directory_breakdown)
                .unwrap_or((0, 0));
            let config_bytes = config_root
                .as_deref()
                .map(|root| directory_usage(root).1)
                .unwrap_or(0);
            let plugins_bytes = plugins_root
                .as_deref()
                .map(|root| directory_usage(root).1)
                .unwrap_or(0);
            let logs_bytes = logs_root
                .as_deref()
                .map(|root| directory_usage(root).1)
                .unwrap_or(0);
            GlobalDiskUsage {
                disposable_cache_bytes,
                local_models_bytes,
                config_bytes,
                plugins_bytes,
                logs_bytes,
            }
        })
        .await
        .map_err(|error| Error::Store(format!("disk usage task failed: {error}")))
    }

    /// Removes expired cache files, or every cache file under pressure.
    ///
    /// `models/` is excluded from the TTL pass because the embedding model is
    /// excluded from the runtime quota, even under pressure.
    pub async fn sweep_cache(&self, now_ms: i64, pressure: bool) -> Result<CacheSweepReport> {
        let Some(root) = self.cache_root() else {
            return Ok(CacheSweepReport::default());
        };
        if !root.is_dir() {
            return Ok(CacheSweepReport::default());
        }
        tokio::task::spawn_blocking(move || sweep_cache_directory(&root, now_ms, pressure))
            .await
            .map_err(|error| Error::Store(format!("cache sweep task failed: {error}")))
    }

    /// Appends one cleanup audit row.
    pub(super) async fn record_storage_event<T: Serialize>(
        &self,
        at_ms: i64,
        trigger: &str,
        action: &str,
        category: &str,
        bytes: i64,
        detail: &T,
    ) -> Result<()> {
        let detail_json = serde_json::to_string(detail)?;
        sqlx::query(
            "INSERT INTO storage_events(at_ms, trigger, action, category, bytes, detail_json)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(at_ms)
        .bind(trigger)
        .bind(action)
        .bind(category)
        .bind(bytes)
        .bind(detail_json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

struct RecordPruneReport {
    call_details: i64,
    call_detail_bytes: i64,
    trace_summaries: i64,
    call_summaries: i64,
}

#[derive(Clone, Copy, Default)]
struct GlobalDiskUsage {
    disposable_cache_bytes: i64,
    local_models_bytes: i64,
    config_bytes: i64,
    plugins_bytes: i64,
    logs_bytes: i64,
}

/// Splits `storage-v1/cache` into disposable derived caches vs local AI models
/// (`redaction/` and `models/`).
fn cache_directory_breakdown(root: &Path) -> (i64, i64) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return (0, 0);
    };
    let mut disposable = 0_i64;
    let mut local_models = 0_i64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            let is_local_model = entry.file_name().to_str().is_some_and(|name| {
                name == REDACTION_MODEL_CACHE_DIRECTORY || name == MODEL_CACHE_DIRECTORY
            });
            let (_, bytes) = directory_usage(&path);
            if is_local_model {
                local_models = local_models.saturating_add(bytes);
            } else {
                disposable = disposable.saturating_add(bytes);
            }
        } else if file_type.is_file() {
            if let Ok(metadata) = entry.metadata() {
                disposable = disposable.saturating_add(metadata.len() as i64);
            }
        }
    }
    (disposable, local_models)
}

fn clear_old_logs_in(root: &Path, keep_names: &[&str]) -> ClearLogsReport {
    sweep_expired_logs_in(root, keep_names, i64::MAX)
}

fn sweep_expired_logs_in(root: &Path, keep_names: &[&str], cutoff_ms: i64) -> ClearLogsReport {
    let Ok(entries) = std::fs::read_dir(root) else {
        return ClearLogsReport::default();
    };
    let mut report = ClearLogsReport::default();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !(name.starts_with("crbyok.") && name.ends_with(".log")) {
            continue;
        }
        if keep_names.contains(&name) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if cutoff_ms < i64::MAX {
            let file_ms = log_file_timestamp_ms(name, &metadata);
            if file_ms >= cutoff_ms {
                continue;
            }
        }
        let size = metadata.len() as i64;
        if std::fs::remove_file(entry.path()).is_ok() {
            report.removed_files += 1;
            report.removed_bytes = report.removed_bytes.saturating_add(size);
        }
    }
    report
}

fn log_file_timestamp_ms(name: &str, metadata: &std::fs::Metadata) -> i64 {
    if let Some(date_str) = name
        .strip_prefix("crbyok.")
        .and_then(|rest| rest.strip_suffix(".log"))
    {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(date_str, "%Y-%m-%d") {
            if let Some(dt) = date.and_hms_opt(23, 59, 59) {
                return dt.and_utc().timestamp_millis();
            }
        }
    }
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// File count and byte size of a directory tree, without following symlinks.
fn directory_usage(root: &Path) -> (i64, i64) {
    let mut files = 0_i64;
    let mut bytes = 0_i64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(entry.path());
            } else if file_type.is_file() {
                if let Ok(metadata) = entry.metadata() {
                    files += 1;
                    bytes = bytes.saturating_add(metadata.len() as i64);
                }
            }
        }
    }
    (files, bytes)
}

/// Deletes expired cache files under `root`.
///
/// `pressure` switches disposable categories to the staging cutoff.
fn sweep_cache_directory(root: &Path, now_ms: i64, pressure: bool) -> CacheSweepReport {
    let mut report = CacheSweepReport::default();
    let mut directories = vec![root.to_path_buf()];
    let mut visited = Vec::new();
    while let Some(directory) = directories.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        visited.push(directory.clone());
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_dir() {
                if directory == root
                    && path
                        .file_name()
                        .is_some_and(|name| name == REDACTION_MODEL_CACHE_DIRECTORY)
                {
                    continue;
                }
                if path
                    .file_name()
                    .is_some_and(|name| name == MODEL_CACHE_DIRECTORY)
                {
                    continue;
                }
                directories.push(path);
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .unwrap_or(path.as_path())
                .to_string_lossy()
                .replace('\\', "/");
            let cutoff = cache_file_cutoff(&relative, now_ms, pressure);
            let age = cache_file_mtime_ms(&path);
            if age.is_none_or(|mtime| mtime >= cutoff) {
                continue;
            }
            let bytes = entry.metadata().map_or(0, |metadata| metadata.len() as i64);
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    report.removed_files += 1;
                    report.removed_bytes = report.removed_bytes.saturating_add(bytes);
                }
                Err(error) => {
                    // Windows sharing violations and files that vanished
                    // between the scan and the delete are retried next pass.
                    report.failed_deletes += 1;
                    tracing::debug!(path = %path.display(), %error, "cache file could not be removed");
                }
            }
        }
    }
    // Remove directories that became empty, deepest first.
    visited.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in visited.into_iter().skip(1) {
        let _ = std::fs::remove_dir(&directory);
    }
    if report.removed_files > 0 {
        tracing::info!(
            removed_files = report.removed_files,
            removed_bytes = report.removed_bytes,
            failed_deletes = report.failed_deletes,
            pressure,
            "cache sweep finished"
        );
    }
    report
}

/// Cutoff for one relative cache path.
fn cache_file_cutoff(relative: &str, now_ms: i64, pressure: bool) -> i64 {
    let staging = now_ms - CACHE_STAGING_RETENTION_MS;
    let name = relative.rsplit('/').next().unwrap_or(relative);
    if name.starts_with('.') || name.ends_with(".tmp") || relative.contains("/.") {
        return staging;
    }
    if pressure {
        return staging;
    }
    let root = relative.split('/').next().unwrap_or(relative);
    match root {
        "web" => now_ms - WEB_CACHE_RETENTION_MS,
        "ads" => now_ms - AD_CACHE_RETENTION_MS,
        _ => now_ms - INDEX_CACHE_RETENTION_MS,
    }
}

fn cache_file_mtime_ms(path: &Path) -> Option<i64> {
    let modified = std::fs::symlink_metadata(path).ok()?.modified().ok()?;
    modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_millis().min(i64::MAX as u128) as i64)
}

/// First-launch suggestion: `clamp(min(2% of capacity, 10% of free), 2 GiB, 20 GiB)`.
///
/// The clamp matters in both directions: a percentage alone lets a 4 TB disk
/// reserve 80 GB, and the floor stops a tiny disk from reserving nothing at all.
pub fn suggested_limit_bytes(total: Option<i64>, free: Option<i64>) -> i64 {
    const MIN_BYTES: i64 = 2 * 1024 * 1024 * 1024;
    const MAX_BYTES: i64 = 20 * 1024 * 1024 * 1024;
    let (Some(total), Some(free)) = (total, free) else {
        return MIN_BYTES;
    };
    let by_capacity = total / 50;
    let by_free = free / 10;
    by_capacity.min(by_free).clamp(MIN_BYTES, MAX_BYTES)
}

/// Band for the current footprint.
///
/// The 90% / 80% pair are the plan's high and low watermarks: reclamation starts
/// at the high one and has headroom until the low one. Free space below the
/// protected reserve is critical whatever the percentage says, because SQLite
/// cannot commit without room for the WAL.
fn quota_level(limit: i64, used: i64, free: Option<i64>) -> QuotaLevel {
    if limit <= 0 {
        return QuotaLevel::Normal;
    }
    if free.is_some_and(|free| free < PROTECTED_FREE_SPACE_RESERVE_BYTES) || used >= limit {
        return QuotaLevel::Critical;
    }
    // Widen before multiplying: `i64` would overflow near `i64::MAX`, and
    // saturating there makes half of a huge limit look like 100% usage.
    let used = i128::from(used) * 100;
    let limit = i128::from(limit);
    if used >= limit * 90 {
        QuotaLevel::High
    } else if used >= limit * 80 {
        QuotaLevel::Elevated
    } else {
        QuotaLevel::Normal
    }
}

/// Rejects a configured limit that cannot hold a usable runtime.
///
/// The plan's 2 GiB floor applies to the *suggestion*; a user who customizes the
/// limit may go smaller, but a limit below this cannot hold a single large trace
/// and would leave the runtime permanently under pressure.
pub fn validate_quota(quota: StorageQuota) -> Result<StorageQuota> {
    const MIN_CONFIGURED_BYTES: i64 = 64 * 1024 * 1024;
    if let Some(limit_bytes) = quota.limit_bytes {
        if limit_bytes < MIN_CONFIGURED_BYTES {
            return Err(Error::Store(format!(
                "storage quota must be at least {MIN_CONFIGURED_BYTES} bytes"
            )));
        }
    }
    Ok(quota)
}

#[cfg(test)]
mod tests {
    use super::{
        cache_directory_breakdown, cache_file_cutoff, clear_old_logs_in, quota_level,
        suggested_limit_bytes, sweep_cache_directory, sweep_expired_logs_in, AD_CACHE_RETENTION_MS,
        CACHE_STAGING_RETENTION_MS, CALL_DETAIL_RETENTION_MS, INDEX_CACHE_RETENTION_MS,
        LOG_RETENTION_DAYS, WEB_CACHE_RETENTION_MS,
    };
    use crate::storage::{QuotaLevel, Store};

    const GIB: i64 = 1024 * 1024 * 1024;

    #[test]
    fn cache_categories_use_their_own_ttls_and_pressure_reclaims_everything() {
        let now = 1_700_000_000_000_i64;
        assert_eq!(
            cache_file_cutoff("web/page.txt", now, false),
            now - WEB_CACHE_RETENTION_MS
        );
        assert_eq!(
            cache_file_cutoff("ads/image.png", now, false),
            now - AD_CACHE_RETENTION_MS
        );
        assert_eq!(
            cache_file_cutoff("semble/snapshot.bin", now, false),
            now - INDEX_CACHE_RETENTION_MS
        );
        // Abandoned writes are reclaimed on the short staging window whatever
        // their category.
        assert_eq!(
            cache_file_cutoff("semble/.cache-1", now, false),
            now - CACHE_STAGING_RETENTION_MS
        );
        // Under pressure every category is disposable.
        assert_eq!(
            cache_file_cutoff("web/page.txt", now, true),
            now - CACHE_STAGING_RETENTION_MS
        );
    }

    #[test]
    fn the_suggestion_is_clamped_from_both_ends() {
        // A 4 TB disk must not reserve 80 GB.
        assert_eq!(
            suggested_limit_bytes(Some(4000 * GIB), Some(1000 * GIB)),
            20 * GIB
        );
        // A nearly full disk reserves a tenth of what is left, but never less
        // than the floor.
        assert_eq!(
            suggested_limit_bytes(Some(500 * GIB), Some(5 * GIB)),
            2 * GIB
        );
    }

    #[test]
    fn the_suggestion_is_the_smaller_of_the_two_percentages() {
        // 2% of 100 GiB is 2 GiB, 10% of 30 GiB free is 3 GiB: capacity wins.
        assert_eq!(
            suggested_limit_bytes(Some(100 * GIB), Some(30 * GIB)),
            2 * GIB
        );
        // 2% of 400 GiB is 8 GiB, 10% of 40 GiB free is 4 GiB: free space wins.
        assert_eq!(
            suggested_limit_bytes(Some(400 * GIB), Some(40 * GIB)),
            4 * GIB
        );
    }

    #[test]
    fn the_watermarks_follow_the_plan() {
        let limit = 10 * GIB;
        assert_eq!(
            quota_level(limit, 7 * GIB, Some(100 * GIB)),
            QuotaLevel::Normal
        );
        assert_eq!(
            quota_level(limit, 8 * GIB, Some(100 * GIB)),
            QuotaLevel::Elevated
        );
        assert_eq!(
            quota_level(limit, 9 * GIB, Some(100 * GIB)),
            QuotaLevel::High
        );
        assert_eq!(
            quota_level(limit, 10 * GIB, Some(100 * GIB)),
            QuotaLevel::Critical
        );
    }

    #[test]
    fn low_free_space_is_critical_whatever_the_usage_ratio() {
        assert_eq!(
            quota_level(20 * GIB, GIB, Some(64 * 1024 * 1024)),
            QuotaLevel::Critical
        );
    }

    #[test]
    fn sweep_cache_directory_preserves_redaction_models_even_under_pressure() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let redaction_model = root.join("redaction/astrlink-guard/abc123/model.onnx");
        let embedding_model = root.join("models/embed.onnx");
        let web_cache = root.join("web/page.txt");
        for path in [&redaction_model, &embedding_model, &web_cache] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"payload").unwrap();
        }

        // Advance clock far beyond every cache TTL (60 days).
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
            + 60 * 24 * 60 * 60 * 1000;

        let normal = sweep_cache_directory(root, now_ms, false);
        assert_eq!(normal.removed_files, 1);
        assert!(!web_cache.exists());
        assert!(embedding_model.exists());
        assert!(redaction_model.exists());

        let pressure = sweep_cache_directory(root, now_ms, true);
        assert_eq!(normal.removed_bytes, 7);
        assert_eq!(pressure.removed_files, 0);
        assert!(embedding_model.exists());
        assert!(
            redaction_model.exists(),
            "user-managed local privacy redaction model must not be auto-swept"
        );
    }

    #[test]
    fn a_huge_limit_cannot_overflow_the_comparison() {
        assert_eq!(
            quota_level(i64::MAX, i64::MAX / 2, Some(100 * GIB)),
            QuotaLevel::Normal
        );
    }

    #[test]
    fn cache_breakdown_separates_local_ai_models_from_disposable_caches() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let redaction = root.join("redaction/guard/model.onnx");
        let embed = root.join("models/embed.onnx");
        let web = root.join("web/page.html");
        let semble = root.join("semble/index.bin");
        for (path, payload) in [
            (&redaction, vec![1u8; 100]),
            (&embed, vec![2u8; 50]),
            (&web, vec![3u8; 20]),
            (&semble, vec![4u8; 30]),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, payload).unwrap();
        }

        let (disposable, local_models) = cache_directory_breakdown(root);
        assert_eq!(disposable, 50);
        assert_eq!(local_models, 150);
    }

    #[test]
    fn clear_old_logs_removes_historical_files_and_preserves_active_day() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("crbyok.2026-12-15.log"), "old-1").unwrap();
        std::fs::write(root.join("crbyok.2026-12-16.log"), "old-two").unwrap();
        std::fs::write(root.join("crbyok.2026-12-17.log"), "today-active").unwrap();
        std::fs::write(root.join("unrelated.txt"), "keep").unwrap();

        let report = clear_old_logs_in(root, &["crbyok.2026-12-17.log"]);
        assert_eq!(report.removed_files, 2);
        assert_eq!(report.removed_bytes, 12);
        assert!(!root.join("crbyok.2026-12-15.log").exists());
        assert!(!root.join("crbyok.2026-12-16.log").exists());
        assert!(root.join("crbyok.2026-12-17.log").exists());
        assert!(root.join("unrelated.txt").exists());
    }

    #[test]
    fn sweep_expired_logs_respects_retention_cutoff_and_keeps_recent_days() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("crbyok.2026-11-20.log"), "very-old").unwrap();
        std::fs::write(root.join("crbyok.2026-12-10.log"), "recent").unwrap();
        std::fs::write(root.join("crbyok.2026-12-17.log"), "today").unwrap();

        let now_ms = chrono::NaiveDate::from_ymd_opt(2026, 12, 17)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();
        let cutoff_ms = now_ms - LOG_RETENTION_DAYS * 24 * 60 * 60 * 1000;

        let report = sweep_expired_logs_in(root, &["crbyok.2026-12-17.log"], cutoff_ms);
        assert_eq!(report.removed_files, 1);
        assert_eq!(report.removed_bytes, 8);
        assert!(!root.join("crbyok.2026-11-20.log").exists());
        assert!(root.join("crbyok.2026-12-10.log").exists());
        assert!(root.join("crbyok.2026-12-17.log").exists());
    }

    #[tokio::test]
    async fn prune_expired_records_drops_old_call_details_but_keeps_summaries() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let now_ms = 100 * 24 * 60 * 60 * 1000_i64;
        let old_ms = now_ms - CALL_DETAIL_RETENTION_MS - 1_000;
        let recent_ms = now_ms - 60_000;

        for (call_id, created_at_ms) in [("old-call", old_ms), ("new-call", recent_ms)] {
            sqlx::query(
                "INSERT INTO llm_calls (
                    call_id, run_id, conversation_id, provider_call_index,
                    provider_type, provider_url, request_type, request_url,
                    model_id, display_name, status, created_at_ms,
                    message_count, tool_count, detailed
                 ) VALUES (?, 'r1', 'c1', 0, 'openai', 'https://api.example.com',
                    'responses', 'https://api.example.com/v1/responses',
                    'gpt-5', 'GPT-5', 'ok', ?, 1, 0, 1)",
            )
            .bind(call_id)
            .bind(created_at_ms)
            .execute(&store.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO llm_call_requests(call_id, headers_json, body_json, byte_count)
                 VALUES (?, '{}', '{\"big\":true}', 4096)",
            )
            .bind(call_id)
            .execute(&store.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO llm_call_response_chunks(call_id, seq, received_offset_ms, data, byte_count)
                 VALUES (?, 1, 10, X'6162', 1024)",
            )
            .bind(call_id)
            .execute(&store.pool)
            .await
            .unwrap();
        }

        let report = store.prune_expired_records(now_ms).await.unwrap();
        assert_eq!(report.call_details, 1);
        assert_eq!(report.call_detail_bytes, 5120);
        assert_eq!(report.call_summaries, 0);

        let stats = store.statistics_storage().await.unwrap();
        assert_eq!(stats.call_count, 2);
        assert_eq!(stats.detailed_call_count, 1);
        assert_eq!(stats.detail_bytes, 5120);
    }
}
