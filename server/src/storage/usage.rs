//! Row accounting, on-disk reporting, and cleanup for disposable observability data.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Sqlite};

use crate::Result;

use super::{BlobId, Store};

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct StatisticsStorage {
    pub call_count: i64,
    pub trace_count: i64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StatisticsStorageScope {
    #[default]
    Details,
    All,
}

/// Actual on-disk footprint of the SQLite database.
///
/// The statistics counters above describe only disposable observability rows;
/// conversation history and free pages dominate the real file size and are
/// reported here instead.
#[derive(Clone, Debug, Default, Serialize)]
pub struct StorageReport {
    /// `database` + `-wal` + `-shm`, as the OS reports it.
    pub file_bytes: i64,
    pub database_bytes: i64,
    pub wal_bytes: i64,
    pub shm_bytes: i64,
    pub page_size: i64,
    /// Nominal database size in pages, including free pages.
    pub page_count: i64,
    /// Pages freed by DELETE but not yet returned to the filesystem.
    pub freelist_count: i64,
    /// 0 = none, 1 = full, 2 = incremental.
    pub auto_vacuum: i64,
}

/// Outcome of the per-table breakdown, which is only computed on request.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TableUsageReport {
    /// Computed within the size budget.
    Ready { tables: Vec<TableUsage> },
    /// The database is too large for `dbstat` to finish in reasonable time.
    TooLarge { page_count: i64, page_bytes: i64 },
    /// The running SQLite build has no `dbstat` virtual table.
    Unsupported,
}

#[derive(Clone, Debug, Serialize)]
pub struct TableUsage {
    pub name: String,
    pub bytes: i64,
}

/// Per-conversation history size, for the cleanup picker.
#[derive(Clone, Debug, Serialize)]
pub struct ConversationUsage {
    pub conversation_id: String,
    /// Non-null while a Run holds the conversation.
    pub active_run_id: Option<String>,
    /// True when the user pinned this conversation to protect it from auto-prune.
    pub pinned: bool,
    pub message_count: i64,
    pub payload_bytes: i64,
    pub run_count: i64,
    pub last_active_ms: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConversationSize {
    pub conversation_id: String,
    pub bytes: i64,
}

/// Page count beyond which the `dbstat` walk is skipped.
///
/// 400_000 pages is about 1.6 GB at the default 4 KiB page size, which still
/// completes in a couple of seconds; the 19 GB case would take minutes.
const TABLE_USAGE_PAGE_BUDGET: i64 = 400_000;

impl Store {
    pub async fn statistics_storage(&self) -> Result<StatisticsStorage> {
        let (call_count, trace_count) = sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT COUNT(*) FROM llm_calls), (SELECT COUNT(*) FROM cursor_run_traces)",
        )
        .fetch_one(&self.pool)
        .await?;

        Ok(StatisticsStorage {
            call_count,
            trace_count,
        })
    }

    pub async fn storage_report(&self) -> Result<StorageReport> {
        let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
            .fetch_one(&self.pool)
            .await?;
        let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
            .fetch_one(&self.pool)
            .await?;
        let freelist_count: i64 = sqlx::query_scalar("PRAGMA freelist_count")
            .fetch_one(&self.pool)
            .await?;
        let (auto_vacuum, database_bytes, wal_bytes, shm_bytes) = if self.is_memory() {
            (0, 0, 0, 0)
        } else {
            let auto_vacuum: i64 = sqlx::query_scalar("PRAGMA auto_vacuum")
                .fetch_one(&self.pool)
                .await?;
            let database_bytes = super::sqlite::file_size_bytes(&self.database_path);
            let wal_bytes = super::sqlite::file_size_bytes(&super::sqlite::sidecar(
                &self.database_path,
                "-wal",
            ));
            let shm_bytes = super::sqlite::file_size_bytes(&super::sqlite::sidecar(
                &self.database_path,
                "-shm",
            ));
            (auto_vacuum, database_bytes, wal_bytes, shm_bytes)
        };
        Ok(StorageReport {
            file_bytes: database_bytes + wal_bytes + shm_bytes,
            database_bytes,
            wal_bytes,
            shm_bytes,
            page_size,
            page_count,
            freelist_count,
            auto_vacuum,
        })
    }

    /// Exact per-object page usage.
    ///
    /// `dbstat` walks every page of the file, so the cost grows with the database
    /// size rather than the row count: a 19 GB database takes minutes and cannot
    /// be allowed to block a request. Above [`TABLE_USAGE_PAGE_BUDGET`] the walk
    /// is skipped and the caller is told why, instead of hanging.
    pub async fn table_usage(&self) -> Result<TableUsageReport> {
        let page_size: i64 = sqlx::query_scalar("PRAGMA page_size")
            .fetch_one(&self.pool)
            .await?;
        let page_count: i64 = sqlx::query_scalar("PRAGMA page_count")
            .fetch_one(&self.pool)
            .await?;
        if page_count > TABLE_USAGE_PAGE_BUDGET {
            return Ok(TableUsageReport::TooLarge {
                page_count,
                page_bytes: page_count.saturating_mul(page_size),
            });
        }

        let rows = sqlx::query_as::<_, (String, i64)>(
            "SELECT name, SUM(pgsize) FROM dbstat GROUP BY name ORDER BY 2 DESC",
        )
        .fetch_all(&self.pool)
        .await;

        match rows {
            Ok(rows) => Ok(TableUsageReport::Ready {
                tables: rows
                    .into_iter()
                    .map(|(name, bytes)| TableUsage { name, bytes })
                    .collect(),
            }),
            // The bundled SQLite always has SQLITE_ENABLE_DBSTAT_VTAB, but a
            // system build may not.
            Err(sqlx::Error::Database(error)) if error.message().contains("dbstat") => {
                tracing::warn!(%error, "dbstat is unavailable; reporting no per-table usage");
                Ok(TableUsageReport::Unsupported)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub async fn conversation_usage(&self, limit: i64) -> Result<Vec<ConversationUsage>> {
        let rows = sqlx::query_as::<_, (String, Option<String>, i64, i64, i64, i64, i64)>(
            "SELECT
                c.conversation_id,
                l.run_id,
                c.pinned,
                c.updated_at_ms,
                CASE WHEN c.message_count > 0 THEN c.message_count
                     ELSE (SELECT COUNT(*) FROM messages m WHERE m.conversation_id = c.conversation_id)
                END,
                c.payload_bytes,
                CASE WHEN c.run_count > 0 THEN c.run_count
                     ELSE (SELECT COUNT(*) FROM runs r WHERE r.conversation_id = c.conversation_id)
                END
             FROM conversations c
             LEFT JOIN conversation_leases l USING(conversation_id)
             ORDER BY c.pinned DESC, c.updated_at_ms DESC
             LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .into_iter()
            .map(
                |(
                    conversation_id,
                    active_run_id,
                    pinned,
                    last_active_ms,
                    message_count,
                    payload_bytes,
                    run_count,
                )| {
                    ConversationUsage {
                        conversation_id,
                        active_run_id,
                        pinned: pinned != 0,
                        message_count,
                        payload_bytes,
                        run_count,
                        last_active_ms,
                    }
                },
            )
            .collect())
    }

    /// Pins or unpins a conversation so automatic retention never prunes it.
    pub async fn set_conversation_pinned(
        &self,
        conversation_id: &str,
        pinned: bool,
    ) -> Result<ConversationUsage> {
        let _write = self.writes.lock().await;
        let updated = sqlx::query("UPDATE conversations SET pinned = ? WHERE conversation_id = ?")
            .bind(if pinned { 1_i64 } else { 0_i64 })
            .bind(conversation_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if updated == 0 {
            return Err(crate::Error::RunNotFound(format!(
                "conversation {conversation_id}"
            )));
        }
        drop(_write);
        let row = sqlx::query_as::<_, (String, Option<String>, i64, i64, i64, i64, i64)>(
            "SELECT
                c.conversation_id,
                l.run_id,
                c.pinned,
                c.updated_at_ms,
                CASE WHEN c.message_count > 0 THEN c.message_count
                     ELSE (SELECT COUNT(*) FROM messages m WHERE m.conversation_id = c.conversation_id)
                END,
                c.payload_bytes,
                CASE WHEN c.run_count > 0 THEN c.run_count
                     ELSE (SELECT COUNT(*) FROM runs r WHERE r.conversation_id = c.conversation_id)
                END
             FROM conversations c
             LEFT JOIN conversation_leases l USING(conversation_id)
             WHERE c.conversation_id = ?",
        )
        .bind(conversation_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(ConversationUsage {
            conversation_id: row.0,
            active_run_id: row.1,
            pinned: row.2 != 0,
            last_active_ms: row.3,
            message_count: row.4,
            payload_bytes: row.5,
            run_count: row.6,
        })
    }

    /// Message payload bytes for each requested conversation.
    ///
    /// This is intentionally opt-in: requesting every conversation can scan most
    /// of a large database, so the cleanup picker loads it only for size sorting.
    pub async fn conversation_sizes(
        &self,
        conversation_ids: &[String],
    ) -> Result<Vec<ConversationSize>> {
        if conversation_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut query = QueryBuilder::<Sqlite>::new(
            "SELECT conversation_id, COALESCE(SUM(LENGTH(CAST(payload_json AS BLOB))), 0) \
             FROM messages WHERE conversation_id IN (",
        );
        let mut ids = query.separated(", ");
        for conversation_id in conversation_ids {
            ids.push_bind(conversation_id);
        }
        ids.push_unseparated(") GROUP BY conversation_id");
        let measured = query
            .build_query_as::<(String, i64)>()
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .collect::<HashMap<_, _>>();

        Ok(conversation_ids
            .iter()
            .map(|conversation_id| ConversationSize {
                conversation_id: conversation_id.clone(),
                bytes: measured.get(conversation_id).copied().unwrap_or(0),
            })
            .collect())
    }

    /// Total message payload bytes of the given conversations.
    pub async fn conversation_bytes(&self, conversation_ids: &[String]) -> Result<i64> {
        Ok(self
            .conversation_sizes(conversation_ids)
            .await?
            .into_iter()
            .fold(0_i64, |total, item| total.saturating_add(item.bytes)))
    }

    pub async fn clear_statistics_storage(&self) -> Result<StatisticsStorage> {
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin().await?;
        let objects = Self::clear_detail_storage_tx(&mut transaction).await?;
        transaction.commit().await?;
        self.reclaim_objects(&objects).await?;
        self.statistics_storage().await
    }

    pub async fn clear_all_statistics_storage(&self) -> Result<StatisticsStorage> {
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin().await?;
        let objects = Self::clear_trace_artifacts_tx(&mut transaction).await?;
        sqlx::query("DELETE FROM llm_calls")
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM cursor_run_traces")
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        self.reclaim_objects(&objects).await?;
        self.statistics_storage().await
    }

    /// Deletes disposable call detail rows and returns the trace payload objects
    /// they owned, so the caller can reclaim them once the transaction commits.
    async fn clear_detail_storage_tx(
        transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ) -> Result<Vec<BlobId>> {
        sqlx::query("DELETE FROM llm_call_requests")
            .execute(&mut **transaction)
            .await?;
        sqlx::query("DELETE FROM llm_call_response_chunks")
            .execute(&mut **transaction)
            .await?;
        Self::clear_trace_artifacts_tx(transaction).await
    }

    async fn clear_trace_artifacts_tx(
        transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ) -> Result<Vec<BlobId>> {
        let rows = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT DISTINCT digest FROM cursor_run_trace_artifacts",
        )
        .fetch_all(&mut **transaction)
        .await?;
        let objects = rows
            .into_iter()
            .filter_map(|raw| BlobId::from_bytes(&raw).ok())
            .collect::<Vec<_>>();
        sqlx::query("DELETE FROM cursor_run_trace_artifacts")
            .execute(&mut **transaction)
            .await?;
        Ok(objects)
    }
}
