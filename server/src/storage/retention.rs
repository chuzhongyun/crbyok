//! Expiry policy for disposable data: TTLs, the disk quota, and the pass that
//! applies both.
//!
//! Conversation history is bounded by `prune`; this module bounds everything
//! else — unreferenced CAS objects, staging leftovers, diagnostic traces, call
//! summaries — and reacts when the runtime footprint approaches the configured
//! disk budget.
use std::{path::Path, time::SystemTime};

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
/// counted against the quota but only a pressure pass may remove it.
const MODEL_CACHE_DIRECTORY: &str = "models";
/// Cache subdirectory holding user-managed local privacy redaction models
/// (for example AstrLink Guard). Counted against the quota, never auto-swept;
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
    pub removed_trace_summaries: i64,
    pub removed_call_summaries: i64,
}

impl RetentionReport {
    pub fn is_empty(self) -> bool {
        self.objects.is_empty()
            && self.pressure_objects.is_empty()
            && self.cache.removed_files == 0
            && self.cache.failed_deletes == 0
            && self.removed_trace_summaries == 0
            && self.removed_call_summaries == 0
    }

    pub fn removed_bytes(self) -> i64 {
        self.objects
            .removed_bytes
            .saturating_add(self.pressure_objects.removed_bytes)
            .saturating_add(self.cache.removed_bytes)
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
    /// Derived caches under `storage-v1/cache` (Semble indexes, web content).
    pub cache_bytes: i64,
    pub database_bytes: i64,
    pub free_bytes: Option<i64>,
    /// The limit this machine would be offered on first launch.
    pub suggested_limit_bytes: i64,
    pub level: QuotaLevel,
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
        let records = self.prune_expired_records(now_ms).await?;
        report.removed_trace_summaries = records.trace_summaries;
        report.removed_call_summaries = records.call_summaries;

        let quota = self.quota_status().await?;
        if quota.level >= QuotaLevel::High {
            report.pressure_objects = self.sweep_under_pressure(now_ms).await?;
            report.cache.merge(self.sweep_cache(now_ms, true).await?);
        }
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

    /// Deletes trace and call summaries past their TTL.
    async fn prune_expired_records(&self, now_ms: i64) -> Result<RecordPruneReport> {
        let _write = self.writes.lock_low().await;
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
        let trace_summaries = sqlx::query("DELETE FROM cursor_run_traces WHERE received_at_ms < ?")
            .bind(trace_cutoff_ms)
            .execute(&mut *tx)
            .await?
            .rows_affected() as i64;
        let call_summaries = sqlx::query("DELETE FROM llm_calls WHERE created_at_ms < ?")
            .bind(now_ms - CALL_SUMMARY_RETENTION_MS)
            .execute(&mut *tx)
            .await?
            .rows_affected() as i64;
        tx.commit().await?;
        let objects = expired_objects
            .into_iter()
            .filter_map(|raw| super::BlobId::from_bytes(&raw).ok())
            .collect::<Vec<_>>();
        self.reclaim_objects(&objects).await?;
        Ok(RecordPruneReport {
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
        if self.is_memory() {
            return Ok(QuotaStatus {
                enabled: false,
                configured_limit_bytes: quota.limit_bytes,
                limit_bytes: 0,
                used_bytes: object_bytes,
                object_bytes,
                cache_bytes: 0,
                database_bytes: 0,
                free_bytes: None,
                suggested_limit_bytes: 0,
                level: QuotaLevel::Normal,
            });
        }
        let cache_bytes = self.cache_bytes().await?;
        let database = self.storage_report().await?;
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
            .saturating_add(cache_bytes);
        Ok(QuotaStatus {
            enabled: limit > 0,
            configured_limit_bytes: quota.limit_bytes,
            limit_bytes: limit,
            used_bytes: used,
            object_bytes,
            cache_bytes,
            database_bytes: database.file_bytes,
            free_bytes: free,
            suggested_limit_bytes: suggested,
            level: quota_level(limit, used, free),
        })
    }

    /// Directory that holds rebuildable caches for this runtime.
    ///
    /// The cache lives next to the runtime database inside the storage root
    /// (`storage-v1/runtime/…` → `storage-v1/cache`). A database opened through
    /// a custom URL does not imply a cache location, so it is reported as
    /// absent rather than guessed.
    fn cache_root(&self) -> Option<std::path::PathBuf> {
        let runtime = self.database_path.parent()?;
        if runtime.file_name()? != crate::config::RUNTIME_DIR_NAME {
            return None;
        }
        runtime.parent().map(|root| root.join("cache"))
    }

    async fn cache_bytes(&self) -> Result<i64> {
        let Some(root) = self.cache_root() else {
            return Ok(0);
        };
        let (_, bytes) = tokio::task::spawn_blocking(move || directory_usage(&root))
            .await
            .map_err(|error| Error::Store(format!("cache usage task failed: {error}")))?;
        Ok(bytes)
    }

    /// Removes expired cache files, or every cache file under pressure.
    ///
    /// `models/` is excluded from the TTL pass because the embedding model is
    /// large and checksum-verified; it is still reclaimed when the quota is
    /// over its high watermark.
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
    trace_summaries: i64,
    call_summaries: i64,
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
/// `pressure` switches every category to the staging cutoff and also reclaims
/// the embedding model, which the normal TTL pass keeps.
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
                    && !pressure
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
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    report.removed_files += 1;
                    if let Ok(metadata) = entry.metadata() {
                        report.removed_bytes =
                            report.removed_bytes.saturating_add(metadata.len() as i64);
                    }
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
        cache_file_cutoff, quota_level, suggested_limit_bytes, sweep_cache_directory,
        AD_CACHE_RETENTION_MS, CACHE_STAGING_RETENTION_MS, INDEX_CACHE_RETENTION_MS,
        WEB_CACHE_RETENTION_MS,
    };
    use crate::storage::QuotaLevel;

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
        assert_eq!(pressure.removed_files, 1);
        assert!(!embedding_model.exists());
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
}
