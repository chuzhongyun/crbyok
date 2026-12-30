//! Runtime database maintenance: vacuum strategy, cleanup indexes, object TTLs.
//!
//! None of this runs during startup migrations. A multi-gigabyte `VACUUM` or an
//! index build over tens of millions of rows takes far longer than the 30 second
//! per-stage migration timeout (`migrations::MIGRATION_STAGE_TIMEOUT`), and a
//! timeout there aborts startup. Everything here is therefore idempotent and
//! driven from the storage screen and the retention task instead.
use serde::Serialize;

use crate::Result;

use super::{available_bytes, CasSweepReport, Store};

/// `PRAGMA auto_vacuum` values.
const AUTO_VACUUM_NONE: i64 = 0;
pub(super) const AUTO_VACUUM_INCREMENTAL: i64 = 2;
/// Headroom the rewrite needs beyond the live pages it copies.
const VACUUM_SPACE_MARGIN_BYTES: i64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, Default, Serialize)]
pub struct MaintenanceStatus {
    pub auto_vacuum: i64,
    /// What the object sweep deleted during this pass.
    pub objects: CasSweepReport,
    pub page_count_before: i64,
    pub page_count_after: i64,
    pub freelist_before: i64,
    pub freelist_after: i64,
    /// Present when the rows were removed but the file was not rewritten.
    pub vacuum_skipped: Option<VacuumSkip>,
}

impl MaintenanceStatus {
    /// Bytes the file shrank by, which is 0 unless a `VACUUM` ran.
    pub fn released_bytes(&self, page_size: i64) -> i64 {
        (self.page_count_before - self.page_count_after).max(0) * page_size
    }
}

/// Why the file rewrite was skipped once the rows were gone.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum VacuumSkip {
    /// The filesystem cannot hold the rewritten copy right now.
    DiskSpace {
        required_bytes: i64,
        available_bytes: i64,
    },
    /// `auto_vacuum` is off and the caller did not ask to switch it on.
    NotRequested,
}

impl Store {
    /// Sweeps expired CAS objects, truncates the WAL, and reclaims free pages
    /// and completes any deferred recovery indexes.
    pub async fn maintain(&self, convert_auto_vacuum: bool) -> Result<MaintenanceStatus> {
        // Holds off Run writes for the duration; the conversion below rewrites
        // the entire file.
        let _write = self.writes.lock_low().await;
        super::migrations::recovery_indexes(&mut *self.pool.acquire().await?).await?;
        let before = self.storage_report().await?;
        let mut status = MaintenanceStatus {
            auto_vacuum: before.auto_vacuum,
            page_count_before: before.page_count,
            freelist_before: before.freelist_count,
            ..MaintenanceStatus::default()
        };

        status.objects = self.sweep_expired_objects(super::now_ms()).await?;
        // The drops above freed pages into the WAL and the freelist. Bounding the
        // WAL here keeps an interrupted run from leaving hundreds of megabytes of
        // it behind, and makes the next report show the real file size.
        self.truncate_wal().await?;
        // The rewrite only copies what survives the drops, so the space check has
        // to run against the file as it is now, not as it was before them.
        let remaining = self.storage_report().await?;

        let rewritten = if self.is_memory() {
            false
        } else if remaining.auto_vacuum == AUTO_VACUUM_INCREMENTAL {
            self.reclaim_free_pages().await?;
            true
        } else if convert_auto_vacuum && remaining.auto_vacuum == AUTO_VACUUM_NONE {
            match self.rewrite_space_check(&remaining) {
                Some(skip) => {
                    status.vacuum_skipped = Some(skip);
                    false
                }
                None => self.convert_to_incremental_vacuum().await?,
            }
        } else {
            status.vacuum_skipped = Some(VacuumSkip::NotRequested);
            false
        };

        let after = self.storage_report().await?;
        status.auto_vacuum = after.auto_vacuum;
        status.page_count_after = after.page_count;
        status.freelist_after = after.freelist_count;
        tracing::info!(
            rewritten,
            ?status.vacuum_skipped,
            released_bytes = status.released_bytes(after.page_size),
            "database maintenance finished"
        );
        Ok(status)
    }

    /// Free space the `VACUUM` rewrite needs, or the reason to skip it.
    fn rewrite_space_check(&self, before: &super::StorageReport) -> Option<VacuumSkip> {
        rewrite_space(
            before.page_count,
            before.freelist_count,
            before.page_size,
            available_bytes(&self.database_path),
        )
    }

    /// Truncates the WAL so freed pages stop occupying it.
    pub(super) async fn truncate_wal(&self) -> Result<()> {
        if self.is_memory() {
            return Ok(());
        }
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Switches the file to `incremental` auto-vacuum.
    ///
    /// `PRAGMA auto_vacuum` is a connection-level setting and `VACUUM` is what
    /// actually rewrites the file, so both must run on the *same* pinned
    /// connection. The pool has 8 connections and the two statements would
    /// otherwise land on different ones, silently discarding the setting.
    async fn convert_to_incremental_vacuum(&self) -> Result<bool> {
        // VACUUM may renumber rowids. Complete the pending rebuild before rewriting.
        if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM overview_rebuild)")
            .fetch_one(&self.pool)
            .await?
        {
            return Err(crate::Error::Store(
                "overview rebuild in progress; retry maintenance when complete".into(),
            ));
        }
        let mut connection = self.pool.acquire().await?;
        sqlx::query(&format!("PRAGMA auto_vacuum = {AUTO_VACUUM_INCREMENTAL}"))
            .execute(&mut *connection)
            .await?;
        // `VACUUM` cannot run inside a transaction, so this stays outside one.
        sqlx::query("VACUUM").execute(&mut *connection).await?;
        let mode: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .fetch_one(&mut *connection)
            .await?;
        if mode != AUTO_VACUUM_INCREMENTAL {
            return Err(crate::Error::Store(format!(
                "auto_vacuum conversion did not take effect (mode={mode}); the file was not switched"
            )));
        }
        tracing::info!("database converted to incremental auto-vacuum");
        Ok(true)
    }

    /// Hands free pages back to the filesystem.
    ///
    /// `incremental_vacuum` is a no-op unless the file already uses
    /// `incremental` auto-vacuum, so the mode is checked rather than reporting a
    /// success that did nothing.
    pub(super) async fn reclaim_free_pages(&self) -> Result<bool> {
        let mode: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
            .fetch_one(&self.pool)
            .await?;
        if mode != AUTO_VACUUM_INCREMENTAL {
            tracing::warn!(
                mode,
                "skipping incremental_vacuum: the database is not in incremental auto-vacuum mode"
            );
            return Ok(false);
        }
        self.truncate_wal().await?;
        sqlx::query("PRAGMA incremental_vacuum")
            .execute(&self.pool)
            .await?;
        // The vacuum itself writes a WAL transaction. Return its pages to
        // the filesystem before reporting the new physical footprint.
        self.truncate_wal().await?;
        Ok(true)
    }
}

/// Bytes the rewrite needs, or the reason it must be skipped.
///
/// `VACUUM` builds the whole file again beside the original, so it needs roughly
/// the live pages on top of what is already in use. Running out of space
/// mid-rewrite leaves an unusable database; the rows are already gone by then, so
/// skipping is the safe outcome and the pages stay reclaimable next time.
fn rewrite_space(
    page_count: i64,
    freelist_count: i64,
    page_size: i64,
    available: Option<u64>,
) -> Option<VacuumSkip> {
    let available_bytes = i64::try_from(available?).unwrap_or(i64::MAX);
    let live_pages = (page_count - freelist_count).max(0);
    let required_bytes = live_pages
        .saturating_mul(page_size)
        .saturating_add(VACUUM_SPACE_MARGIN_BYTES);
    (available_bytes < required_bytes).then_some(VacuumSkip::DiskSpace {
        required_bytes,
        available_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::{rewrite_space, VacuumSkip};

    #[test]
    fn a_rewrite_is_skipped_when_free_space_cannot_hold_the_copy() {
        // 1 GiB live data needs 1 GiB plus the margin beside the original.
        let skip = rewrite_space(262_144, 0, 4096, Some(1024 * 1024 * 1024))
            .expect("1 GiB of free space cannot rewrite 1 GiB of live pages");
        let VacuumSkip::DiskSpace {
            required_bytes,
            available_bytes,
        } = skip
        else {
            panic!("expected a disk space skip");
        };
        assert_eq!(
            required_bytes,
            1024 * 1024 * 1024 + super::VACUUM_SPACE_MARGIN_BYTES
        );
        assert_eq!(available_bytes, 1024 * 1024 * 1024);
    }

    #[test]
    fn a_rewrite_goes_ahead_when_the_copy_fits() {
        assert!(rewrite_space(262_144, 0, 4096, Some(4 * 1024 * 1024 * 1024)).is_none());
    }

    #[test]
    fn free_pages_do_not_count_as_live_data() {
        // 1 GiB of pages, all free, still needs only the margin.
        assert!(rewrite_space(262_144, 262_144, 4096, Some(512 * 1024 * 1024)).is_none());
    }
}
