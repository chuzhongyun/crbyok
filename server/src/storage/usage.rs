//! Row accounting, on-disk reporting, and cleanup for disposable observability data.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Sqlite};

use crate::{
    model::{CanonicalMessage, ContentPart, ConversationId, MessageContent, Role},
    Error, Result,
};

use super::{now_ms, BlobId, Store};

const STALE_CONVERSATION_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const DEFAULT_CONVERSATION_LIMIT: usize = 100;
const MAX_CONVERSATION_LIMIT: usize = 200;
const MAX_PREVIEW_CHARS: usize = 80;
const MAX_PREVIEW_MESSAGES: usize = 60;
const MAX_PREVIEW_MESSAGE_CHARS: usize = 2_000;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct StatisticsStorage {
    pub call_count: i64,
    pub trace_count: i64,
    pub detailed_call_count: i64,
    pub detail_bytes: i64,
    pub trace_artifact_bytes: i64,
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

/// Sorting modes for listing persisted conversations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConversationSort {
    #[default]
    UpdatedDesc,
    SizeDesc,
}

/// Quick filter modes for listing persisted conversations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConversationFilter {
    #[default]
    All,
    Unpinned,
    Pinned,
    Stale30d,
}

/// Query options for server-side conversation filtering, sorting, and paging.
#[derive(Clone, Debug, Default)]
pub struct ConversationListQuery {
    pub sort: ConversationSort,
    pub filter: ConversationFilter,
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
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
    /// Total bytes of CAS image attachments referenced by this conversation.
    pub attachment_bytes: i64,
    pub run_count: i64,
    pub last_active_ms: i64,
    pub preview: Option<String>,
    pub workspace_name: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConversationUsageList {
    pub items: Vec<ConversationUsage>,
    pub total_count: i64,
    pub filtered_count: i64,
    pub total_bytes: i64,
    pub total_attachment_bytes: i64,
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConversationPreviewMessage {
    pub role: String,
    pub text: String,
    pub tool_call_count: usize,
    pub image_count: usize,
    pub image_bytes: usize,
    pub truncated_text: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConversationPreview {
    pub conversation_id: String,
    pub active_run_id: Option<String>,
    pub pinned: bool,
    pub message_count: i64,
    pub payload_bytes: i64,
    pub attachment_bytes: i64,
    pub run_count: i64,
    pub last_active_ms: i64,
    pub workspace_name: Option<String>,
    pub workspace_path: Option<String>,
    pub total_checkpoint_messages: usize,
    pub messages: Vec<ConversationPreviewMessage>,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CursorUserMetadata {
    preview: Option<String>,
    workspace_name: Option<String>,
    workspace_path: Option<String>,
}

impl Store {
    pub async fn statistics_storage(&self) -> Result<StatisticsStorage> {
        let (
            call_count,
            trace_count,
            detailed_call_count,
            req_bytes,
            chunk_bytes,
            trace_artifact_bytes,
        ) = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(
            "SELECT
                    (SELECT COUNT(*) FROM llm_calls),
                    (SELECT COUNT(*) FROM cursor_run_traces),
                    (SELECT COUNT(*) FROM llm_call_requests),
                    (SELECT COALESCE(SUM(byte_count), 0) FROM llm_call_requests),
                    (SELECT COALESCE(SUM(byte_count), 0) FROM llm_call_response_chunks),
                    (SELECT COALESCE(SUM(byte_count), 0) FROM cas_objects
                     WHERE digest IN (SELECT digest FROM cursor_run_trace_artifacts))",
        )
        .fetch_one(&self.pool)
        .await?;

        Ok(StatisticsStorage {
            call_count,
            trace_count,
            detailed_call_count,
            detail_bytes: req_bytes.saturating_add(chunk_bytes),
            trace_artifact_bytes,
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
        Ok(self
            .conversation_usage_list(&ConversationListQuery {
                sort: ConversationSort::UpdatedDesc,
                limit: Some(limit),
                ..ConversationListQuery::default()
            })
            .await?
            .items)
    }

    pub async fn conversation_usage_list(
        &self,
        query: &ConversationListQuery,
    ) -> Result<ConversationUsageList> {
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
             LEFT JOIN conversation_leases l USING(conversation_id)",
        )
        .fetch_all(&self.pool)
        .await?;

        let attachment_map = self.conversation_attachment_bytes_map().await?;
        let total_count = rows.len() as i64;
        let mut total_bytes = 0_i64;
        let mut total_attachment_bytes = 0_i64;

        let mut all_items = Vec::with_capacity(rows.len());
        for (
            conversation_id,
            active_run_id,
            pinned,
            last_active_ms,
            message_count,
            payload_bytes,
            run_count,
        ) in rows
        {
            let attachment_bytes = attachment_map.get(&conversation_id).copied().unwrap_or(0);
            total_bytes = total_bytes.saturating_add(payload_bytes);
            total_attachment_bytes = total_attachment_bytes.saturating_add(attachment_bytes);
            all_items.push(ConversationUsage {
                conversation_id,
                active_run_id,
                pinned: pinned != 0,
                message_count,
                payload_bytes,
                attachment_bytes,
                run_count,
                last_active_ms,
                preview: None,
                workspace_name: None,
            });
        }

        let stale_cutoff = now_ms() - STALE_CONVERSATION_MS;
        let mut filtered: Vec<ConversationUsage> = all_items
            .into_iter()
            .filter(|item| match query.filter {
                ConversationFilter::All => true,
                ConversationFilter::Unpinned => !item.pinned,
                ConversationFilter::Pinned => item.pinned,
                ConversationFilter::Stale30d => item.last_active_ms < stale_cutoff,
            })
            .collect();

        let search = query
            .q
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_lowercase);

        let mut metadata_loaded = false;
        if let Some(needle) = search {
            let ids: Vec<String> = filtered
                .iter()
                .map(|item| item.conversation_id.clone())
                .collect();
            let metadata = self.conversation_metadata(&ids).await?;
            for item in &mut filtered {
                if let Some(meta) = metadata.get(&item.conversation_id) {
                    item.preview = meta.preview.clone();
                    item.workspace_name = meta.workspace_name.clone();
                }
            }
            metadata_loaded = true;
            filtered.retain(|item| {
                item.conversation_id.to_lowercase().contains(&needle)
                    || item
                        .preview
                        .as_deref()
                        .is_some_and(|p| p.to_lowercase().contains(&needle))
                    || item
                        .workspace_name
                        .as_deref()
                        .is_some_and(|w| w.to_lowercase().contains(&needle))
            });
        }

        match query.sort {
            ConversationSort::SizeDesc => filtered.sort_by(|a, b| {
                let total_a = a.payload_bytes.saturating_add(a.attachment_bytes);
                let total_b = b.payload_bytes.saturating_add(b.attachment_bytes);
                total_b
                    .cmp(&total_a)
                    .then_with(|| b.last_active_ms.cmp(&a.last_active_ms))
            }),
            ConversationSort::UpdatedDesc => filtered.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then_with(|| b.last_active_ms.cmp(&a.last_active_ms))
            }),
        }

        let filtered_count = filtered.len() as i64;
        let limit = query
            .limit
            .map(|value| value.clamp(1, MAX_CONVERSATION_LIMIT as i64) as usize)
            .unwrap_or(DEFAULT_CONVERSATION_LIMIT);
        let offset = query.offset.unwrap_or(0).max(0) as usize;
        let has_more = offset.saturating_add(limit) < filtered.len();

        let mut page: Vec<ConversationUsage> =
            filtered.into_iter().skip(offset).take(limit).collect();

        if !metadata_loaded && !page.is_empty() {
            let ids: Vec<String> = page
                .iter()
                .map(|item| item.conversation_id.clone())
                .collect();
            let metadata = self.conversation_metadata(&ids).await?;
            for item in &mut page {
                if let Some(meta) = metadata.get(&item.conversation_id) {
                    item.preview = meta.preview.clone();
                    item.workspace_name = meta.workspace_name.clone();
                }
            }
        }

        Ok(ConversationUsageList {
            items: page,
            total_count,
            filtered_count,
            total_bytes,
            total_attachment_bytes,
            has_more,
        })
    }

    pub async fn conversation_preview(&self, conversation_id: &str) -> Result<ConversationPreview> {
        let conv_id = ConversationId(conversation_id.to_owned());
        let Some(conversation) = self.conversation(&conv_id).await? else {
            return Err(Error::RunNotFound(format!(
                "conversation {conversation_id} not found"
            )));
        };
        let row = sqlx::query_as::<_, (Option<String>, i64, i64, i64, i64, i64)>(
            "SELECT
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

        let attachment_bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(c.byte_count), 0)
             FROM message_attachments ma
             JOIN cas_objects c ON c.digest = ma.digest
             WHERE ma.conversation_id = ?",
        )
        .bind(conversation_id)
        .fetch_one(&self.pool)
        .await?;

        let checkpoint_messages = self
            .load_checkpoint_messages(conversation.current_checkpoint_id)
            .await?;
        let total_checkpoint_messages = checkpoint_messages.len();

        let mut workspace_name = None;
        let mut workspace_path = None;
        for message in &checkpoint_messages {
            if message.role == Role::User {
                let meta = extract_cursor_user_metadata_from_message(message);
                if meta.workspace_path.is_some() {
                    workspace_name = meta.workspace_name;
                    workspace_path = meta.workspace_path;
                    break;
                }
            }
        }

        let start = total_checkpoint_messages.saturating_sub(MAX_PREVIEW_MESSAGES);
        let messages = checkpoint_messages[start..]
            .iter()
            .map(format_preview_message)
            .collect();

        Ok(ConversationPreview {
            conversation_id: conversation_id.to_owned(),
            active_run_id: row.0,
            pinned: row.1 != 0,
            last_active_ms: row.2,
            message_count: row.3,
            payload_bytes: row.4,
            attachment_bytes,
            run_count: row.5,
            workspace_name,
            workspace_path,
            total_checkpoint_messages,
            messages,
        })
    }

    async fn conversation_attachment_bytes_map(&self) -> Result<HashMap<String, i64>> {
        let rows = sqlx::query_as::<_, (String, i64)>(
            "SELECT ma.conversation_id, COALESCE(SUM(c.byte_count), 0)
             FROM message_attachments ma
             JOIN cas_objects c ON c.digest = ma.digest
             GROUP BY ma.conversation_id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }

    async fn conversation_metadata(
        &self,
        conversation_ids: &[String],
    ) -> Result<HashMap<String, CursorUserMetadata>> {
        if conversation_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut out = HashMap::with_capacity(conversation_ids.len());
        // Chunk `IN (...)` binds so large databases stay well below SQLite's
        // variable limit (999 / 32766).
        for chunk in conversation_ids.chunks(400) {
            let mut query = QueryBuilder::<Sqlite>::new(
                "SELECT m.conversation_id, m.payload_json
                 FROM messages m
                 INNER JOIN (
                     SELECT conversation_id, MIN(rowid) AS first_rowid
                     FROM messages
                     WHERE role = 'user' AND conversation_id IN (",
            );
            let mut ids = query.separated(", ");
            for id in chunk {
                ids.push_bind(id);
            }
            ids.push_unseparated(
                ") GROUP BY conversation_id
                 ) first_msg ON m.rowid = first_msg.first_rowid",
            );
            let rows = query
                .build_query_as::<(String, String)>()
                .fetch_all(&self.pool)
                .await?;
            for (conversation_id, payload_json) in rows {
                let meta = extract_cursor_user_metadata(&payload_json);
                if meta.preview.is_some() || meta.workspace_name.is_some() {
                    out.insert(conversation_id, meta);
                }
            }
        }
        Ok(out)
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
            return Err(Error::RunNotFound(format!(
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
        let attachment_bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(c.byte_count), 0)
             FROM message_attachments ma
             JOIN cas_objects c ON c.digest = ma.digest
             WHERE ma.conversation_id = ?",
        )
        .bind(conversation_id)
        .fetch_one(&self.pool)
        .await?;
        let meta = self
            .conversation_metadata(std::slice::from_ref(&row.0))
            .await?
            .remove(&row.0)
            .unwrap_or_default();
        Ok(ConversationUsage {
            conversation_id: row.0,
            active_run_id: row.1,
            pinned: row.2 != 0,
            last_active_ms: row.3,
            message_count: row.4,
            payload_bytes: row.5,
            attachment_bytes,
            run_count: row.6,
            preview: meta.preview,
            workspace_name: meta.workspace_name,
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
        let before = self.statistics_storage().await?;
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin().await?;
        let objects = Self::clear_detail_storage_tx(&mut transaction).await?;
        transaction.commit().await?;
        let reclaimed_objects = self.reclaim_objects(&objects).await?;
        let _ = self.reclaim_free_pages().await;
        drop(_write);
        let freed_bytes = before
            .detail_bytes
            .saturating_add(before.trace_artifact_bytes);
        let _ = self
            .record_storage_event(
                now_ms(),
                "manual",
                "clear_statistics_details",
                "statistics",
                freed_bytes,
                &serde_json::json!({
                    "detail_bytes": before.detail_bytes,
                    "trace_artifact_bytes": before.trace_artifact_bytes,
                    "reclaimed_objects": reclaimed_objects,
                }),
            )
            .await;
        self.statistics_storage().await
    }

    pub async fn clear_all_statistics_storage(&self) -> Result<StatisticsStorage> {
        let before = self.statistics_storage().await?;
        let _write = self.writes.lock().await;
        let mut transaction = self.pool.begin().await?;
        let objects = Self::clear_trace_artifacts_tx(&mut transaction).await?;
        sqlx::query("DELETE FROM route_requests")
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM route_bindings WHERE scope='preference'")
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM llm_calls")
            .execute(&mut *transaction)
            .await?;
        super::overview::aggregate::clear(&mut transaction).await?;
        sqlx::query("DELETE FROM cursor_run_traces")
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        let reclaimed_objects = self.reclaim_objects(&objects).await?;
        let _ = self.reclaim_free_pages().await;
        drop(_write);
        let freed_bytes = before
            .detail_bytes
            .saturating_add(before.trace_artifact_bytes);
        let _ = self
            .record_storage_event(
                now_ms(),
                "manual",
                "clear_statistics_all",
                "statistics",
                freed_bytes,
                &serde_json::json!({
                    "removed_calls": before.call_count,
                    "removed_traces": before.trace_count,
                    "detail_bytes": before.detail_bytes,
                    "trace_artifact_bytes": before.trace_artifact_bytes,
                    "reclaimed_objects": reclaimed_objects,
                }),
            )
            .await;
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

fn format_preview_message(message: &CanonicalMessage) -> ConversationPreviewMessage {
    let role = match message.role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
    .to_owned();
    let mut tool_call_count = 0usize;
    let mut image_count = 0usize;
    let mut image_bytes = 0usize;
    let raw_text = match &message.content {
        MessageContent::Parts { parts } => {
            let mut texts = Vec::new();
            for part in parts {
                match part {
                    ContentPart::Text { text } => {
                        let cleaned = if message.role == Role::User {
                            clean_cursor_user_text(text)
                        } else {
                            text.trim().to_owned()
                        };
                        if !cleaned.is_empty() {
                            texts.push(cleaned);
                        }
                    }
                    ContentPart::Image { data, .. } => {
                        image_count += 1;
                        image_bytes = image_bytes.saturating_add(data.len());
                    }
                }
            }
            texts.join("\n\n")
        }
        MessageContent::Assistant {
            text, tool_calls, ..
        } => {
            tool_call_count = tool_calls.len();
            text.trim().to_owned()
        }
        MessageContent::ToolResult(result) => {
            if result.image.is_some() {
                image_count += 1;
            }
            result.content.trim().to_owned()
        }
    };

    let (text, truncated_text) = truncate_chars(&raw_text, MAX_PREVIEW_MESSAGE_CHARS);
    ConversationPreviewMessage {
        role,
        text,
        tool_call_count,
        image_count,
        image_bytes,
        truncated_text,
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> (String, bool) {
    let mut iter = input.chars();
    let prefix: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        (format!("{prefix}…"), true)
    } else {
        (prefix, false)
    }
}

fn extract_cursor_user_metadata(payload_json: &str) -> CursorUserMetadata {
    let Ok(message) = serde_json::from_str::<CanonicalMessage>(payload_json) else {
        return CursorUserMetadata::default();
    };
    extract_cursor_user_metadata_from_message(&message)
}

fn extract_cursor_user_metadata_from_message(message: &CanonicalMessage) -> CursorUserMetadata {
    let mut joined = String::new();
    match &message.content {
        MessageContent::Parts { parts } => {
            for part in parts {
                if let ContentPart::Text { text } = part {
                    if !joined.is_empty() {
                        joined.push('\n');
                    }
                    joined.push_str(text);
                }
            }
        }
        MessageContent::Assistant { text, .. } => joined.push_str(text),
        MessageContent::ToolResult(_) => return CursorUserMetadata::default(),
    }

    let workspace_path = extract_workspace_path(&joined);
    let workspace_name = workspace_path.as_deref().and_then(workspace_basename);

    let cleaned = clean_cursor_user_text(&joined);
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let preview = if collapsed.is_empty() {
        None
    } else {
        let (short, _) = truncate_chars(&collapsed, MAX_PREVIEW_CHARS);
        Some(short)
    };

    CursorUserMetadata {
        preview,
        workspace_name,
        workspace_path,
    }
}

fn extract_tag_inner<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let rest = &text[start..];
    let end = rest.find(&close)?;
    Some(rest[..end].trim())
}

fn strip_xml_block(mut text: String, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    while let Some(start) = text.find(&open) {
        if let Some(rel_end) = text[start + open.len()..].find(&close) {
            let end = start + open.len() + rel_end + close.len();
            text.replace_range(start..end, "\n");
        } else {
            break;
        }
    }
    text
}

fn clean_cursor_user_text(raw: &str) -> String {
    if let Some(query) = extract_tag_inner(raw, "user_query") {
        if !query.is_empty() {
            return query.to_owned();
        }
    }
    let mut cleaned = raw.to_owned();
    for tag in [
        "timestamp",
        "user_info",
        "open_and_recently_viewed_files",
        "attached_files",
        "system_reminder",
        "cursor_commands",
        "rules",
        "git_status",
        "project_layout",
    ] {
        cleaned = strip_xml_block(cleaned, tag);
    }
    cleaned.trim().to_owned()
}

fn extract_workspace_path(raw: &str) -> Option<String> {
    let source = extract_tag_inner(raw, "user_info").unwrap_or(raw);
    for line in source.lines() {
        if let Some(value) = line.trim().strip_prefix("Workspace Path:") {
            let trimmed = value.trim();
            if !trimmed.is_empty() && trimmed != "/" && trimmed != "\\" {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn workspace_basename(path: &str) -> Option<String> {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .find(|segment| !segment.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{
        extract_cursor_user_metadata, ConversationFilter, ConversationListQuery, ConversationSort,
    };
    use crate::{
        model::{CanonicalMessage, ContentPart, ConversationId, MessageContent, Origin, Role},
        storage::Store,
    };

    #[test]
    fn extract_cursor_user_metadata_strips_xml_wrappers_and_reads_workspace() {
        let text = concat!(
            "<timestamp>2026-12-17T12:00:00Z</timestamp>\n",
            "<user_info>\nOS Version: macOS\n\nWorkspace Path: /Users/macos/Desktop/cursor-byok\n</user_info>\n",
            "<open_and_recently_viewed_files>src/main.rs</open_and_recently_viewed_files>\n",
            "<user_query>\n帮我重构存储管理并加上对话预览\n</user_query>"
        );
        let msg = CanonicalMessage {
            message_id: "m1".into(),
            role: Role::User,
            origin: Origin::User,
            content: MessageContent::Parts {
                parts: vec![ContentPart::Text { text: text.into() }],
            },
            runtime_event_id: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let meta = extract_cursor_user_metadata(&json);
        assert_eq!(
            meta.preview.as_deref(),
            Some("帮我重构存储管理并加上对话预览")
        );
        assert_eq!(meta.workspace_name.as_deref(), Some("cursor-byok"));
        assert_eq!(
            meta.workspace_path.as_deref(),
            Some("/Users/macos/Desktop/cursor-byok")
        );
    }

    #[test]
    fn extract_message_preview_collapses_whitespace_and_truncates() {
        let long_text = format!("  First line\n\t{}  ", "a".repeat(120));
        let msg = CanonicalMessage {
            message_id: "m1".into(),
            role: Role::User,
            origin: Origin::User,
            content: MessageContent::Parts {
                parts: vec![ContentPart::Text { text: long_text }],
            },
            runtime_event_id: None,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let meta = extract_cursor_user_metadata(&json);
        let preview = meta.preview.unwrap();
        assert!(preview.starts_with("First line aaaa"));
        assert!(preview.ends_with('…'));
        assert_eq!(preview.chars().count(), 81);
    }

    #[tokio::test]
    async fn conversation_usage_list_supports_attachments_search_filter_and_preview() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let conv_a = ConversationId::new("conv-alpha");
        let conv_b = ConversationId::new("conv-beta");

        let msg_a = CanonicalMessage {
            message_id: "ma1".into(),
            role: Role::User,
            origin: Origin::User,
            content: MessageContent::Parts {
                parts: vec![ContentPart::Text {
                    text: "<user_info>\nWorkspace Path: /work/demo-app\n</user_info>\n<user_query>Fix auth timeout</user_query>".into(),
                }],
            },
            runtime_event_id: None,
        };
        let msg_b = CanonicalMessage {
            message_id: "mb1".into(),
            role: Role::User,
            origin: Origin::User,
            content: MessageContent::Parts {
                parts: vec![ContentPart::Text {
                    text: "<user_query>Optimize sqlite vacuum</user_query>".into(),
                }],
            },
            runtime_event_id: None,
        };

        let cp_a = store.import_checkpoint(&conv_a, &[msg_a]).await.unwrap();
        sqlx::query("UPDATE conversations SET current_checkpoint_id = ? WHERE conversation_id = ?")
            .bind(cp_a.0)
            .bind("conv-alpha")
            .execute(&store.pool)
            .await
            .unwrap();

        let cp_b = store.import_checkpoint(&conv_b, &[msg_b]).await.unwrap();
        sqlx::query("UPDATE conversations SET current_checkpoint_id = ? WHERE conversation_id = ?")
            .bind(cp_b.0)
            .bind("conv-beta")
            .execute(&store.pool)
            .await
            .unwrap();
        store
            .set_conversation_pinned("conv-beta", true)
            .await
            .unwrap();

        // Attach a large CAS blob to conv-alpha so it ranks #1 by total size.
        let blob = store.put_image_blob(&vec![7u8; 50_000]).await.unwrap();
        sqlx::query(
            "INSERT INTO message_attachments(conversation_id, message_id, digest) VALUES ('conv-alpha', 'ma1', ?)",
        )
        .bind(blob.as_bytes().as_slice())
        .execute(&store.pool)
        .await
        .unwrap();

        let by_size = store
            .conversation_usage_list(&ConversationListQuery {
                sort: ConversationSort::SizeDesc,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(by_size.total_count, 2);
        assert_eq!(by_size.items[0].conversation_id, "conv-alpha");
        assert_eq!(by_size.items[0].attachment_bytes, 50_000);
        assert_eq!(by_size.items[0].workspace_name.as_deref(), Some("demo-app"));
        assert_eq!(
            by_size.items[0].preview.as_deref(),
            Some("Fix auth timeout")
        );

        let pinned_only = store
            .conversation_usage_list(&ConversationListQuery {
                filter: ConversationFilter::Pinned,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(pinned_only.filtered_count, 1);
        assert_eq!(pinned_only.items[0].conversation_id, "conv-beta");

        let searched = store
            .conversation_usage_list(&ConversationListQuery {
                q: Some("demo-app".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(searched.filtered_count, 1);
        assert_eq!(searched.items[0].conversation_id, "conv-alpha");

        let preview = store.conversation_preview("conv-alpha").await.unwrap();
        assert_eq!(preview.workspace_name.as_deref(), Some("demo-app"));
        assert_eq!(preview.attachment_bytes, 50_000);
        assert_eq!(preview.messages.len(), 1);
        assert_eq!(preview.messages[0].text, "Fix auth timeout");
    }
}
