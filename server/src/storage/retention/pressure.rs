//! Short quota checks are independent of conversation and diagnostic TTLs.
use super::{
    cache_directory_breakdown, quota_level, suggested_limit_bytes, QuotaLevel, RetentionReport,
    Store,
};
use crate::{
    storage::{available_bytes, total_bytes},
    Error, Result,
};

impl Store {
    pub(crate) async fn check_storage_pressure(&self, now_ms: i64) -> Result<()> {
        let mut report = RetentionReport::default();
        self.relieve_pressure(now_ms, &mut report).await?;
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
        Ok(())
    }

    // Avoid quota_status here: it also scans expired payloads, plugins and logs.
    async fn quota_footprint(&self) -> Result<(i64, i64, QuotaLevel)> {
        let root = self
            .database_path()
            .parent()
            .unwrap_or_else(|| ".".as_ref());
        let free = available_bytes(root).map(|n| n as i64);
        let limit =
            self.storage_quota().await?.limit_bytes.unwrap_or_else(|| {
                suggested_limit_bytes(total_bytes(root).map(|n| n as i64), free)
            });
        let cache_root = self.cache_root();
        let cache = tokio::task::spawn_blocking(move || {
            cache_root
                .as_deref()
                .map(cache_directory_breakdown)
                .unwrap_or_default()
                .0
        })
        .await
        .map_err(|error| Error::Store(format!("cache size check failed: {error}")))?;
        let external = self.object_usage().await?.1.saturating_add(cache);
        let used = self
            .storage_report()
            .await?
            .file_bytes
            .saturating_add(external);
        let level = quota_level(limit, used, free);
        self.quota_signals.pause_details.store(
            level == QuotaLevel::Critical,
            std::sync::atomic::Ordering::Relaxed,
        );
        Ok((limit, external, level))
    }

    pub(super) async fn relieve_pressure(
        &self,
        now_ms: i64,
        report: &mut RetentionReport,
    ) -> Result<()> {
        if self.is_memory() || self.quota_footprint().await?.2 < QuotaLevel::High {
            return Ok(());
        }
        // A large WAL can temporarily duplicate live pages. Fold it back before
        // deciding to evict anything, including cache files.
        {
            let _write = self.writes.lock_low().await;
            self.compact_runtime().await?;
        }
        if self.quota_footprint().await?.2 < QuotaLevel::High {
            return Ok(());
        }
        report.pressure_objects = self.sweep_under_pressure(now_ms).await?;
        report.cache.merge(self.sweep_cache(now_ms, true).await?);
        let configured = self.storage_quota().await?.limit_bytes;
        let (limit, external, level) = self.quota_footprint().await?;
        if limit <= 0 || level != QuotaLevel::Critical {
            return Ok(());
        }
        // Never delete recent payloads for WAL, free pages, or low host disk
        // space alone. Leave 5% headroom after crossing the actual quota.
        let mut target = limit;
        for _ in 0..32 {
            let _write = self.writes.lock_low().await;
            if self.storage_quota().await?.limit_bytes != configured {
                break;
            }
            let db = self.storage_report().await?;
            let live = (db.page_count - db.freelist_count)
                .saturating_mul(db.page_size)
                .saturating_add(external);
            if live <= target {
                break;
            }
            target = limit - limit / 20;
            let removed = self
                .trim_finished_calls((live - target).min(32 * 1024 * 1024))
                .await?;
            if removed.0 == 0 {
                break;
            }
            report.removed_call_details += removed.0;
            report.removed_call_detail_bytes += removed.1;
            self.compact_runtime().await?;
        }
        self.quota_footprint().await?;
        Ok(())
    }

    async fn compact_runtime(&self) -> Result<()> {
        let db = self.storage_report().await?;
        if db.freelist_count > 0
            && db.auto_vacuum == crate::storage::maintenance::AUTO_VACUUM_INCREMENTAL
        {
            self.reclaim_free_pages().await?;
        } else if db.wal_bytes > 0 {
            self.truncate_wal().await?;
        }
        Ok(())
    }

    async fn trim_finished_calls(&self, budget: i64) -> Result<(i64, i64)> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let calls: Vec<(String, i64)> = sqlx::query_as(
            "SELECT c.call_id, COALESCE(r.byte_count,0) +
                COALESCE((SELECT SUM(byte_count) FROM llm_call_response_chunks WHERE call_id = c.call_id),0)
             FROM llm_calls c LEFT JOIN llm_call_requests r ON r.call_id = c.call_id
             WHERE c.finished_at_ms IS NOT NULL AND (r.call_id IS NOT NULL OR
                EXISTS (SELECT 1 FROM llm_call_response_chunks WHERE call_id = c.call_id))
             ORDER BY c.created_at_ms, c.call_id LIMIT 128"
        ).fetch_all(&mut *tx).await?;
        let mut total = 0_i64;
        let mut count = 0;
        for (id, bytes) in calls {
            sqlx::query("DELETE FROM llm_call_requests WHERE call_id = ?")
                .bind(&id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM llm_call_response_chunks WHERE call_id = ?")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            count += 1;
            total = total.saturating_add(bytes);
            if total >= budget {
                break;
            }
        }
        tx.commit().await?;
        Ok((count, total))
    }
}
