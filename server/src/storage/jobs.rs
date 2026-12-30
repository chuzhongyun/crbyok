//! Persisted background storage jobs and cleanup audit log reads.
//!
//! Jobs are written to `storage_jobs` before execution begins so they survive
//! window close/reopen. Each running job registers a `CancellationToken` on the
//! `Store` so callers can cancel cleanly at safe checkpoints.
use std::{collections::HashMap, sync::Arc};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use tokio_util::sync::CancellationToken;

use crate::{Error, Result};

use super::{now_ms, Store};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageJobKind {
    Cleanup,
    Maintain,
    Verify,
    ResetRuntime,
}

impl StorageJobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cleanup => "cleanup",
            Self::Maintain => "maintain",
            Self::Verify => "verify",
            Self::ResetRuntime => "reset_runtime",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "cleanup" => Ok(Self::Cleanup),
            "maintain" => Ok(Self::Maintain),
            "verify" => Ok(Self::Verify),
            "reset_runtime" => Ok(Self::ResetRuntime),
            other => Err(Error::Store(format!("unknown storage job kind: {other}"))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageJobStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl StorageJobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "pending" => Ok(Self::Pending),
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(Error::Store(format!("unknown storage job status: {other}"))),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StorageJob {
    pub job_id: String,
    pub kind: StorageJobKind,
    pub status: StorageJobStatus,
    pub progress_percent: i64,
    pub summary: String,
    pub result_json: Option<serde_json::Value>,
    pub error_message: Option<String>,
    pub created_at_ms: i64,
    pub started_at_ms: Option<i64>,
    pub finished_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StorageAuditEvent {
    pub event_id: i64,
    pub at_ms: i64,
    pub trigger: String,
    pub action: String,
    pub category: String,
    pub bytes: i64,
    pub detail: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub config_ok: bool,
    pub runtime_ok: bool,
    pub foreign_key_violations: i64,
    pub cas_orphans_removed: i64,
    pub detail: String,
}

/// Active cancellation tokens for in-flight storage jobs.
#[derive(Clone, Default)]
pub(crate) struct JobRegistry {
    active: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl JobRegistry {
    fn register(&self, job_id: &str) -> CancellationToken {
        let token = CancellationToken::new();
        self.active.lock().insert(job_id.to_owned(), token.clone());
        token
    }

    fn cancel(&self, job_id: &str) -> bool {
        if let Some(token) = self.active.lock().get(job_id) {
            token.cancel();
            true
        } else {
            false
        }
    }

    fn remove(&self, job_id: &str) {
        self.active.lock().remove(job_id);
    }
}

impl Store {
    /// Marks any `pending` or `running` jobs from a previous process as failed.
    pub async fn recover_interrupted_storage_jobs(&self) -> Result<u64> {
        let _write = self.writes.lock_low().await;
        let updated = sqlx::query(
            "UPDATE storage_jobs
             SET status = 'failed',
                 error_message = COALESCE(error_message, 'interrupted by application restart'),
                 finished_at_ms = COALESCE(finished_at_ms, ?)
             WHERE status IN ('pending', 'running')",
        )
        .bind(now_ms())
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(updated)
    }

    /// Lists recent persisted storage jobs, newest first.
    pub async fn list_storage_jobs(&self, limit: i64) -> Result<Vec<StorageJob>> {
        let rows = sqlx::query(
            "SELECT job_id, kind, status, progress_percent, summary, result_json, error_message,
                    created_at_ms, started_at_ms, finished_at_ms
             FROM storage_jobs
             ORDER BY created_at_ms DESC
             LIMIT ?",
        )
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(job_from_row).collect()
    }

    /// Reads one persisted storage job.
    pub async fn storage_job(&self, job_id: &str) -> Result<Option<StorageJob>> {
        let row = sqlx::query(
            "SELECT job_id, kind, status, progress_percent, summary, result_json, error_message,
                    created_at_ms, started_at_ms, finished_at_ms
             FROM storage_jobs
             WHERE job_id = ?",
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(job_from_row).transpose()
    }

    /// Lists recent storage cleanup audit events, newest first.
    pub async fn storage_events(&self, limit: i64) -> Result<Vec<StorageAuditEvent>> {
        let rows = sqlx::query(
            "SELECT event_id, at_ms, trigger, action, category, bytes, detail_json
             FROM storage_events
             ORDER BY at_ms DESC, event_id DESC
             LIMIT ?",
        )
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                let raw: String = row.try_get("detail_json")?;
                let detail = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
                Ok(StorageAuditEvent {
                    event_id: row.try_get("event_id")?,
                    at_ms: row.try_get("at_ms")?,
                    trigger: row.try_get("trigger")?,
                    action: row.try_get("action")?,
                    category: row.try_get("category")?,
                    bytes: row.try_get("bytes")?,
                    detail,
                })
            })
            .collect()
    }

    /// Creates a persisted background storage job and spawns its execution.
    ///
    /// If an active (`pending` or `running`) job of the same `kind` already
    /// exists, returns that job instead of spawning a duplicate worker.
    pub async fn start_storage_job(&self, kind: StorageJobKind) -> Result<StorageJob> {
        let existing_id: Option<String> = sqlx::query_scalar(
            "SELECT job_id FROM storage_jobs
             WHERE kind = ? AND status IN ('pending', 'running')
             ORDER BY created_at_ms DESC
             LIMIT 1",
        )
        .bind(kind.as_str())
        .fetch_optional(&self.pool)
        .await?;
        if let Some(existing_id) = existing_id {
            if let Some(job) = self.storage_job(&existing_id).await? {
                return Ok(job);
            }
        }
        let job_id = uuid::Uuid::new_v4().to_string();
        let created_at_ms = now_ms();
        {
            let _write = self.writes.lock_low().await;
            sqlx::query(
                "INSERT INTO storage_jobs
                 (job_id, kind, status, progress_percent, summary, created_at_ms)
                 VALUES (?, ?, 'pending', 0, '', ?)",
            )
            .bind(&job_id)
            .bind(kind.as_str())
            .bind(created_at_ms)
            .execute(&self.pool)
            .await?;
        }
        let token = self.jobs.register(&job_id);
        let store = self.clone();
        let run_job_id = job_id.clone();
        tokio::spawn(async move {
            store.execute_storage_job(&run_job_id, kind, token).await;
            store.jobs.remove(&run_job_id);
        });
        self.storage_job(&job_id)
            .await?
            .ok_or_else(|| Error::Store(format!("storage job {job_id} vanished after insert")))
    }

    /// Requests cancellation of an active storage job.
    pub async fn cancel_storage_job(&self, job_id: &str) -> Result<Option<StorageJob>> {
        let Some(existing) = self.storage_job(job_id).await? else {
            return Ok(None);
        };
        if matches!(
            existing.status,
            StorageJobStatus::Succeeded | StorageJobStatus::Failed | StorageJobStatus::Cancelled
        ) {
            return Ok(Some(existing));
        }
        self.jobs.cancel(job_id);
        let _write = self.writes.lock_low().await;
        sqlx::query(
            "UPDATE storage_jobs
             SET status = 'cancelled',
                 finished_at_ms = COALESCE(finished_at_ms, ?),
                 summary = CASE WHEN summary = '' THEN 'cancelled by user' ELSE summary END
             WHERE job_id = ? AND status IN ('pending', 'running')",
        )
        .bind(now_ms())
        .bind(job_id)
        .execute(&self.pool)
        .await?;
        drop(_write);
        self.storage_job(job_id).await
    }

    async fn execute_storage_job(
        &self,
        job_id: &str,
        kind: StorageJobKind,
        cancel: CancellationToken,
    ) {
        let started_at = now_ms();
        let _ = self
            .update_job_state(
                job_id,
                StorageJobStatus::Running,
                10,
                "running",
                Some(started_at),
                None,
                None,
                None,
            )
            .await;

        if cancel.is_cancelled() {
            let _ = self
                .update_job_state(
                    job_id,
                    StorageJobStatus::Cancelled,
                    100,
                    "cancelled before execution",
                    Some(started_at),
                    Some(now_ms()),
                    None,
                    None,
                )
                .await;
            return;
        }

        let outcome: Result<(String, serde_json::Value)> = match kind {
            StorageJobKind::Cleanup => self.run_cleanup_job(job_id, &cancel).await,
            StorageJobKind::Maintain => self.run_maintain_job(job_id, &cancel).await,
            StorageJobKind::Verify => self.run_verify_job(job_id, &cancel).await,
            StorageJobKind::ResetRuntime => self.run_reset_job().await,
        };

        if cancel.is_cancelled() {
            let _ = self
                .update_job_state(
                    job_id,
                    StorageJobStatus::Cancelled,
                    100,
                    "cancelled at safe checkpoint",
                    Some(started_at),
                    Some(now_ms()),
                    None,
                    None,
                )
                .await;
            return;
        }

        match outcome {
            Ok((summary, result)) => {
                let _ = self
                    .update_job_state(
                        job_id,
                        StorageJobStatus::Succeeded,
                        100,
                        &summary,
                        Some(started_at),
                        Some(now_ms()),
                        Some(result),
                        None,
                    )
                    .await;
            }
            Err(error) => {
                let message = error.to_string();
                let _ = self
                    .update_job_state(
                        job_id,
                        StorageJobStatus::Failed,
                        100,
                        "failed",
                        Some(started_at),
                        Some(now_ms()),
                        None,
                        Some(&message),
                    )
                    .await;
            }
        }
    }

    async fn run_cleanup_job(
        &self,
        job_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(String, serde_json::Value)> {
        let now = now_ms();
        let _ = self
            .update_job_progress(
                job_id,
                20,
                "sweeping expired caches, call details, and logs",
            )
            .await;
        let report = self.retention_pass(now).await?;
        if cancel.is_cancelled() {
            return Ok(("cancelled".into(), serde_json::json!({})));
        }
        let _ = self
            .update_job_progress(job_id, 65, "reclaiming database freelist")
            .await;
        let maintain = self.maintain(false).await?;
        let page_size = self
            .storage_report()
            .await
            .map(|r| r.page_size)
            .unwrap_or(4096);
        let freelist_released = maintain.released_bytes(page_size);
        let reclaimed_bytes = report.removed_bytes().saturating_add(freelist_released);
        let payload = serde_json::json!({
            "retention": report,
            "maintenance": maintain,
            "reclaimed_bytes": reclaimed_bytes,
            "freelist_released_bytes": freelist_released,
            "removed_call_details": report.removed_call_details,
            "removed_call_detail_bytes": report.removed_call_detail_bytes,
            "removed_log_files": report.logs.removed_files,
            "removed_log_bytes": report.logs.removed_bytes,
        });
        let _ = self
            .record_storage_event(
                now_ms(),
                "manual",
                "safe_cleanup_job",
                "all",
                reclaimed_bytes,
                &payload,
            )
            .await;
        Ok((format!("reclaimed {reclaimed_bytes} bytes"), payload))
    }

    async fn run_maintain_job(
        &self,
        job_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(String, serde_json::Value)> {
        let _ = self
            .update_job_progress(job_id, 40, "running incremental vacuum and WAL checkpoint")
            .await;
        if cancel.is_cancelled() {
            return Ok(("cancelled".into(), serde_json::json!({})));
        }
        let status = self.maintain(true).await?;
        let page_size = self
            .storage_report()
            .await
            .map(|r| r.page_size)
            .unwrap_or(4096);
        let released = status.released_bytes(page_size);
        let payload = serde_json::to_value(&status)?;
        let _ = self
            .record_storage_event(
                now_ms(),
                "manual",
                "maintain_job",
                "database",
                released,
                &payload,
            )
            .await;
        Ok((format!("released {released} bytes"), payload))
    }

    async fn run_verify_job(
        &self,
        job_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(String, serde_json::Value)> {
        let _ = self
            .update_job_progress(job_id, 30, "checking database integrity and foreign keys")
            .await;
        if cancel.is_cancelled() {
            return Ok(("cancelled".into(), serde_json::json!({})));
        }
        let report = self.verify_integrity().await?;
        let payload = serde_json::to_value(&report)?;
        let _ = self
            .record_storage_event(
                now_ms(),
                "manual",
                "verify_integrity",
                "database",
                0,
                &payload,
            )
            .await;
        Ok((report.detail.clone(), payload))
    }

    async fn run_reset_job(&self) -> Result<(String, serde_json::Value)> {
        let scheduled = if self.is_memory() {
            false
        } else {
            let url = format!("sqlite://{}", self.database_path.display());
            super::request_runtime_reset(&url).await?
        };
        let payload = serde_json::json!({ "scheduled": scheduled });
        let _ = self
            .record_storage_event(
                now_ms(),
                "manual",
                "schedule_runtime_reset",
                "runtime",
                0,
                &payload,
            )
            .await;
        let summary = if scheduled {
            "runtime reset scheduled for next startup".to_owned()
        } else {
            "lite mode uses in-memory runtime; nothing to reset on disk".to_owned()
        };
        Ok((summary, payload))
    }

    async fn update_job_progress(&self, job_id: &str, progress: i64, summary: &str) -> Result<()> {
        let _write = self.writes.lock_low().await;
        sqlx::query(
            "UPDATE storage_jobs
             SET progress_percent = ?, summary = ?
             WHERE job_id = ? AND status = 'running'",
        )
        .bind(progress.clamp(0, 100))
        .bind(summary)
        .bind(job_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn update_job_state(
        &self,
        job_id: &str,
        status: StorageJobStatus,
        progress: i64,
        summary: &str,
        started_at_ms: Option<i64>,
        finished_at_ms: Option<i64>,
        result: Option<serde_json::Value>,
        error_message: Option<&str>,
    ) -> Result<()> {
        let result_json = result
            .map(|value| serde_json::to_string(&value))
            .transpose()?;
        let _write = self.writes.lock_low().await;
        sqlx::query(
            "UPDATE storage_jobs
             SET status = ?,
                 progress_percent = ?,
                 summary = ?,
                 started_at_ms = COALESCE(started_at_ms, ?),
                 finished_at_ms = ?,
                 result_json = ?,
                 error_message = ?
             WHERE job_id = ?",
        )
        .bind(status.as_str())
        .bind(progress.clamp(0, 100))
        .bind(summary)
        .bind(started_at_ms)
        .bind(finished_at_ms)
        .bind(result_json)
        .bind(error_message)
        .bind(job_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn job_from_row(row: sqlx::sqlite::SqliteRow) -> Result<StorageJob> {
    let kind = StorageJobKind::parse(&row.try_get::<String, _>("kind")?)?;
    let status = StorageJobStatus::parse(&row.try_get::<String, _>("status")?)?;
    let result_json = row
        .try_get::<Option<String>, _>("result_json")?
        .map(|raw| serde_json::from_str(&raw))
        .transpose()?;
    Ok(StorageJob {
        job_id: row.try_get("job_id")?,
        kind,
        status,
        progress_percent: row.try_get("progress_percent")?,
        summary: row.try_get("summary")?,
        result_json,
        error_message: row.try_get("error_message")?,
        created_at_ms: row.try_get("created_at_ms")?,
        started_at_ms: row.try_get("started_at_ms")?,
        finished_at_ms: row.try_get("finished_at_ms")?,
    })
}
