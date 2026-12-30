//! Each transaction advances the same prefix that it adds to the hourly table.
//! Rows beyond that prefix are read directly until their batch commits.
use super::{aggregate, Store};
use crate::Result;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

impl Store {
    pub async fn reset_overview_summary(&self) -> Result<()> {
        let _permit = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        aggregate::clear(&mut tx).await?;
        sqlx::query("INSERT INTO overview_rebuild(singleton,through_row) VALUES(1,0)")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Returns true when the summary covers all facts.
    pub async fn rebuild_overview_batch(&self) -> Result<bool> {
        let _permit = self.writes.lock_low().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let Some(cursor): Option<i64> =
            sqlx::query_scalar("SELECT through_row FROM overview_rebuild")
                .fetch_optional(&mut *tx)
                .await?
        else {
            tx.commit().await?;
            return Ok(true);
        };
        let end:Option<i64>=sqlx::query_scalar("SELECT max(id) FROM (SELECT rowid AS id FROM llm_calls WHERE rowid>? ORDER BY rowid LIMIT 2048)").bind(cursor).fetch_one(&mut *tx).await?;
        if let Some(end) = end {
            sqlx::query(&aggregate::insert_groups("rowid>? AND rowid<=?"))
                .bind(cursor)
                .bind(end)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE overview_rebuild SET through_row=?")
                .bind(end)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query("DELETE FROM overview_rebuild")
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(end.is_none())
    }

    pub(crate) async fn backfill_overview(&self, stop: CancellationToken) {
        let started = std::time::Instant::now();
        let mut batches = 0_u64;
        loop {
            tokio::select! { _=stop.cancelled()=>return, _=tokio::time::sleep(Duration::from_millis(if batches==0 {300}else{5}))=>() }
            match self.rebuild_overview_batch().await {
                Ok(true) => break,
                Ok(false) => batches += 1,
                Err(error) => {
                    tracing::warn!(%error,"overview backfill paused until restart");
                    return;
                }
            }
        }
        tracing::debug!(
            phase = "backfill",
            elapsed_ms = started.elapsed().as_millis() as u64,
            batches,
            "overview ready"
        );
    }
}
