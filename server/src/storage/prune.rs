//! Bounds local Conversation storage by deleting or truncating idle history.
//!
//! History is a derived cache: Cursor resends `conversation_state` on every
//! request, so a removed Conversation is rebuilt from the client payload when it
//! is opened again. The guards below therefore only need to protect Conversations
//! that are in use right now, and to refuse rows we cannot read back.
use serde::{Deserialize, Serialize};
use sqlx::{Row, Sqlite, Transaction};

use crate::{
    model::{
        CanonicalMessage, CheckpointId, ContentPart, ConversationId, MessageContent, Origin, Role,
    },
    Error, Result,
};

use super::{now_ms, BlobId, Store};

/// Messages kept by `truncate_conversation`, before the marker.
const KEEP_RECENT_MESSAGES: usize = 20;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PruneMode {
    /// Remove the whole Conversation and everything owned by it.
    Delete,
    /// Keep the recent tail plus a marker that states how much was removed.
    Truncate,
}

#[derive(Clone, Copy, Debug, Serialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PruneDisposition {
    Deleted,
    Truncated,
    SkippedActiveRun,
    SkippedNotExpired,
    SkippedPendingToolRound,
    SkippedMissingBlob,
    SkippedUnreadable,
    SkippedMissing,
}

impl PruneDisposition {
    pub fn is_skipped(self) -> bool {
        !matches!(self, Self::Deleted | Self::Truncated)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PruneOutcome {
    pub conversation_id: String,
    pub disposition: PruneDisposition,
    pub removed_messages: i64,
    pub removed_checkpoints: i64,
    pub removed_runs: i64,
    pub removed_objects: i64,
}

impl PruneOutcome {
    fn skipped(conversation_id: &str, disposition: PruneDisposition) -> Self {
        Self {
            conversation_id: conversation_id.to_owned(),
            disposition,
            removed_messages: 0,
            removed_checkpoints: 0,
            removed_runs: 0,
            removed_objects: 0,
        }
    }
}

/// Why a Conversation is or is not eligible for cleanup.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    Ready,
    Missing,
    ActiveRun,
    NotExpired,
    PendingToolRound,
    MissingBlob,
    Unreadable,
}

impl Verdict {
    fn disposition(self) -> Option<PruneDisposition> {
        match self {
            Self::Ready => None,
            Self::Missing => Some(PruneDisposition::SkippedMissing),
            Self::ActiveRun => Some(PruneDisposition::SkippedActiveRun),
            Self::NotExpired => Some(PruneDisposition::SkippedNotExpired),
            Self::PendingToolRound => Some(PruneDisposition::SkippedPendingToolRound),
            Self::MissingBlob => Some(PruneDisposition::SkippedMissingBlob),
            Self::Unreadable => Some(PruneDisposition::SkippedUnreadable),
        }
    }
}

/// What one cleanup pass removed, before object reclamation is counted.
struct Removal {
    disposition: PruneDisposition,
    messages: i64,
    checkpoints: i64,
    runs: i64,
    /// Objects the removed Messages owned; they are only deleted once the
    /// transaction committed and nothing else references them.
    objects: Vec<BlobId>,
}

impl Store {
    /// Conversations eligible for age-based cleanup, oldest first.
    ///
    /// Pinned Conversations are never candidates: the user asked to keep them,
    /// and automatic retention must not override that. The remaining guards
    /// (pending tool rounds, blob integrity) are applied per Conversation inside
    /// `prune_conversations`.
    pub async fn expired_conversation_ids(&self, cutoff_ms: i64) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT conversation_id FROM conversations
             WHERE pinned = 0
               AND NOT EXISTS (
                SELECT 1 FROM conversation_leases l
                WHERE l.conversation_id = conversations.conversation_id
             ) AND updated_at_ms < ?
             ORDER BY updated_at_ms ASC",
        )
        .bind(cutoff_ms)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Applies `mode` to each Conversation that passes every guard.
    ///
    /// `cutoff_ms` bounds `updated_at_ms`; pass `None` for an explicit manual
    /// selection that should ignore age.
    pub async fn prune_conversations(
        &self,
        conversation_ids: &[String],
        cutoff_ms: Option<i64>,
        mode: PruneMode,
    ) -> Result<Vec<PruneOutcome>> {
        // One lock for the whole batch: a Run must not start between the guard
        // check and the write, and `activate()` takes the same lock.
        let _write = self.writes.lock_low().await;
        let mut outcomes = Vec::with_capacity(conversation_ids.len());
        let mut any_changed = false;
        let mut removed_messages = 0_i64;
        let mut removed_objects = 0_i64;
        for conversation_id in conversation_ids {
            let outcome = self
                .prune_conversation(conversation_id, cutoff_ms, mode)
                .await?;
            if !outcome.disposition.is_skipped() {
                any_changed = true;
                removed_messages = removed_messages.saturating_add(outcome.removed_messages);
                removed_objects = removed_objects.saturating_add(outcome.removed_objects);
            }
            outcomes.push(outcome);
        }
        if any_changed {
            let _ = self.reclaim_free_pages().await;
            let action = match mode {
                PruneMode::Delete => "prune_delete",
                PruneMode::Truncate => "prune_truncate",
            };
            let trigger = if cutoff_ms.is_some() {
                "automatic"
            } else {
                "manual"
            };
            let detail = serde_json::json!({
                "conversations": outcomes.iter().filter(|o| !o.disposition.is_skipped()).count(),
                "removed_messages": removed_messages,
                "removed_objects": removed_objects,
            });
            let _ = self
                .record_storage_event(now_ms(), trigger, action, "conversations", 0, &detail)
                .await;
        }
        Ok(outcomes)
    }

    async fn prune_conversation(
        &self,
        conversation_id: &str,
        cutoff_ms: Option<i64>,
        mode: PruneMode,
    ) -> Result<PruneOutcome> {
        let verdict = self.guard_conversation(conversation_id, cutoff_ms).await?;
        if let Some(disposition) = verdict.disposition() {
            tracing::info!(
                conversation_id,
                ?disposition,
                "skipping Conversation cleanup"
            );
            return Ok(PruneOutcome::skipped(conversation_id, disposition));
        }

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Guards ran against the pool; re-check inside the write transaction so
        // a Run that started meanwhile cannot lose its history.
        if !Self::guard_active_run_tx(&mut tx, conversation_id).await? {
            tx.rollback().await?;
            return Ok(PruneOutcome::skipped(
                conversation_id,
                PruneDisposition::SkippedActiveRun,
            ));
        }

        let removal = match mode {
            PruneMode::Delete => Self::delete_conversation_tx(&mut tx, conversation_id).await?,
            PruneMode::Truncate => Self::truncate_conversation_tx(&mut tx, conversation_id).await?,
        };
        tx.commit().await?;
        // Only now, with the rows gone, can an object be proven unreferenced.
        // A shared image stays because its other owner still has a row.
        let removed_objects = self.reclaim_objects(&removal.objects).await?;

        Ok(PruneOutcome {
            conversation_id: conversation_id.to_owned(),
            disposition: removal.disposition,
            removed_messages: removal.messages,
            removed_checkpoints: removal.checkpoints,
            removed_runs: removal.runs,
            removed_objects,
        })
    }

    /// Full eligibility check, including the local blob integrity of the
    /// Conversation. `missing_blob` and `unreadable` Conversations are left for
    /// the user to inspect instead of being deleted blindly.
    async fn guard_conversation(
        &self,
        conversation_id: &str,
        cutoff_ms: Option<i64>,
    ) -> Result<Verdict> {
        let row = sqlx::query(
            "SELECT updated_at_ms, EXISTS(
                SELECT 1 FROM conversation_leases l
                WHERE l.conversation_id = conversations.conversation_id
             ) AS leased
             FROM conversations WHERE conversation_id = ?",
        )
        .bind(conversation_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(Verdict::Missing);
        };
        let updated_at_ms: i64 = row.get(0);
        let leased: i64 = row.get(1);
        if leased != 0 {
            return Ok(Verdict::ActiveRun);
        }
        if let Some(cutoff_ms) = cutoff_ms {
            if updated_at_ms >= cutoff_ms {
                return Ok(Verdict::NotExpired);
            }
        }
        let pending: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM tool_rounds r
             JOIN runs x ON x.run_id = r.run_id
             WHERE x.conversation_id = ? AND r.status = 'pending'",
        )
        .bind(conversation_id)
        .fetch_one(&self.pool)
        .await?;
        if pending > 0 {
            return Ok(Verdict::PendingToolRound);
        }
        self.verify_conversation_recoverable(conversation_id).await
    }

    /// Confirms the local copy is complete enough to be rebuilt from.
    ///
    /// This proves only that *our* rows are readable: the blob set Cursor still
    /// holds cannot be inspected from here, because reading a remote blob needs
    /// an active transport.
    async fn verify_conversation_recoverable(&self, conversation_id: &str) -> Result<Verdict> {
        let conversation = ConversationId::new(conversation_id.to_owned());
        let messages = match self.load_current_messages(&conversation).await {
            Ok(messages) => messages,
            Err(error) => {
                tracing::warn!(%error, conversation_id, "Conversation history is unreadable");
                return Ok(Verdict::Unreadable);
            }
        };
        if messages.is_empty() {
            return Ok(Verdict::Unreadable);
        }
        if crate::model::project_messages(&messages).is_err() {
            return Ok(Verdict::Unreadable);
        }
        for message in &messages {
            let MessageContent::ToolResult(result) = &message.content else {
                continue;
            };
            let Some(image) = &result.image else {
                continue;
            };
            let Ok(blob) = BlobId::from_base64(&image.blob_id) else {
                return Ok(Verdict::MissingBlob);
            };
            if self.get_blob(&blob).await?.is_none() {
                return Ok(Verdict::MissingBlob);
            }
        }
        Ok(Verdict::Ready)
    }

    async fn guard_active_run_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &str,
    ) -> Result<bool> {
        let leased: i64 = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM conversation_leases WHERE conversation_id = ?
             )",
        )
        .bind(conversation_id)
        .fetch_one(&mut **tx)
        .await?;
        Ok(leased == 0)
    }

    async fn delete_conversation_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &str,
    ) -> Result<Removal> {
        let objects = Self::conversation_attachment_digests_tx(tx, conversation_id).await?;
        // Referencing rows go first: `checkpoint_messages` and `input_anchors`
        // hold foreign keys into `messages`, and there are no cascade rules on
        // the conversation tables.
        let mut checkpoints = affected(
            sqlx::query("DELETE FROM checkpoint_messages WHERE conversation_id = ?")
                .bind(conversation_id)
                .execute(&mut **tx)
                .await?,
        );
        affected(
            sqlx::query("DELETE FROM input_anchors WHERE conversation_id = ?")
                .bind(conversation_id)
                .execute(&mut **tx)
                .await?,
        );
        affected(
            sqlx::query(
                "DELETE FROM tool_round_calls WHERE round_id IN (
                    SELECT r.round_id FROM tool_rounds r
                    JOIN runs x ON x.run_id = r.run_id
                    WHERE x.conversation_id = ?)",
            )
            .bind(conversation_id)
            .execute(&mut **tx)
            .await?,
        );
        affected(
            sqlx::query(
                "DELETE FROM tool_rounds WHERE run_id IN (
                    SELECT run_id FROM runs WHERE conversation_id = ?)",
            )
            .bind(conversation_id)
            .execute(&mut **tx)
            .await?,
        );
        let runs = affected(
            sqlx::query("DELETE FROM runs WHERE conversation_id = ?")
                .bind(conversation_id)
                .execute(&mut **tx)
                .await?,
        );
        let messages = affected(
            sqlx::query("DELETE FROM messages WHERE conversation_id = ?")
                .bind(conversation_id)
                .execute(&mut **tx)
                .await?,
        );
        checkpoints += affected(
            sqlx::query("DELETE FROM conversation_checkpoints WHERE conversation_id = ?")
                .bind(conversation_id)
                .execute(&mut **tx)
                .await?,
        );
        affected(
            sqlx::query("DELETE FROM conversation_leases WHERE conversation_id = ?")
                .bind(conversation_id)
                .execute(&mut **tx)
                .await?,
        );
        affected(
            sqlx::query("DELETE FROM conversations WHERE conversation_id = ?")
                .bind(conversation_id)
                .execute(&mut **tx)
                .await?,
        );
        Ok(Removal {
            disposition: PruneDisposition::Deleted,
            messages,
            checkpoints,
            runs,
            objects,
        })
    }

    /// Replaces the Conversation's history with the recent tail plus a marker.
    ///
    /// The new checkpoint hangs off the root, exactly like `replace_checkpoint`,
    /// so the previous lineage becomes unreachable and its messages are
    /// reclaimed. Unlike `replace_checkpoint` this is a maintenance path and
    /// deliberately skips `require_active_head_tx`: the caller already holds the
    /// write lock and has verified that no Run owns the Conversation.
    async fn truncate_conversation_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &str,
    ) -> Result<Removal> {
        let current = sqlx::query_scalar::<_, Option<i64>>(
            "SELECT current_checkpoint_id FROM conversations WHERE conversation_id = ?",
        )
        .bind(conversation_id)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
        let Some(current) = current else {
            return Err(Error::Store(format!(
                "Conversation {conversation_id} has no current checkpoint"
            )));
        };
        let messages = Self::load_checkpoint_messages_tx(tx, current).await?;
        if messages.len() <= KEEP_RECENT_MESSAGES {
            return Ok(Removal {
                disposition: PruneDisposition::Truncated,
                messages: 0,
                checkpoints: 0,
                runs: 0,
                objects: Vec::new(),
            });
        }

        let split = messages.len() - KEEP_RECENT_MESSAGES;
        // Re-running on an already truncated Conversation would only shuffle the
        // marker itself, so treat a prefix made entirely of markers as nothing to
        // do. Without this the marker id would be reused with new content.
        if messages[..split].iter().all(&is_truncation_marker) {
            return Ok(Removal {
                disposition: PruneDisposition::Truncated,
                messages: 0,
                checkpoints: 0,
                runs: 0,
                objects: Vec::new(),
            });
        }
        let owned_before = Self::conversation_attachment_digests_tx(tx, conversation_id).await?;
        // The id embeds the checkpoint being replaced, so a later truncation of
        // the same Conversation gets a fresh marker instead of colliding with the
        // previous one.
        let marker = CanonicalMessage {
            message_id: truncation_marker_id(conversation_id, current),
            role: Role::User,
            origin: Origin::Runtime,
            content: MessageContent::Parts {
                parts: vec![ContentPart::Text {
                    text: format!(
                        "Conversation history truncated: {split} earlier messages removed."
                    ),
                }],
            },
            runtime_event_id: Some(format!("truncated:{conversation_id}:{current}")),
        };
        let mut replacement = Vec::with_capacity(KEEP_RECENT_MESSAGES + 1);
        replacement.push(marker);
        replacement.extend(messages[split..].iter().cloned());

        let root: i64 = sqlx::query_scalar(
            "SELECT checkpoint_id FROM conversation_checkpoints
             WHERE conversation_id = ? AND parent_checkpoint_id IS NULL",
        )
        .bind(conversation_id)
        .fetch_one(&mut **tx)
        .await?;
        let digest = super::checkpoints::history_digest(&replacement)?;
        let checkpoint = Self::insert_checkpoint_tx(
            tx,
            &ConversationId::new(conversation_id.to_owned()),
            CheckpointId(root),
            &replacement,
            digest,
        )
        .await?;
        sqlx::query(
            "UPDATE conversations SET current_checkpoint_id = ?, updated_at_ms = ?
             WHERE conversation_id = ?",
        )
        .bind(checkpoint.0)
        .bind(now_ms())
        .bind(conversation_id)
        .execute(&mut **tx)
        .await?;

        let messages =
            Self::reclaim_unreachable_history_tx(tx, conversation_id, checkpoint).await?;
        // Recalculate denormalized counters so list views immediately reflect
        // the truncated size instead of displaying the pre-truncation bytes.
        sqlx::query(
            "UPDATE conversations
             SET message_count = (SELECT COUNT(*) FROM messages WHERE conversation_id = ?1),
                 payload_bytes = (
                     SELECT COALESCE(SUM(LENGTH(CAST(payload_json AS BLOB))), 0)
                     FROM messages WHERE conversation_id = ?1
                 )
             WHERE conversation_id = ?1",
        )
        .bind(conversation_id)
        .execute(&mut **tx)
        .await?;
        // Objects owned only by the dropped lineage: whatever the surviving
        // history no longer references.
        let owned_after = Self::conversation_attachment_digests_tx(tx, conversation_id).await?;
        let objects = owned_before
            .into_iter()
            .filter(|digest| !owned_after.iter().any(|kept| kept == digest))
            .collect();
        Ok(Removal {
            disposition: PruneDisposition::Truncated,
            messages,
            checkpoints: 0,
            runs: 0,
            objects,
        })
    }

    /// Drops every checkpoint outside the current lineage and the messages that
    /// only they referenced.
    ///
    /// Order matters, because the conversation tables carry no cascade rules and
    /// `runs` points back into `conversation_checkpoints`:
    ///
    /// 1. repoint `runs` at the surviving checkpoint, so the old rows are free
    ///    to delete;
    /// 2. delete the `checkpoint_messages` rows of the dropped checkpoints (they
    ///    reference both `messages` and `conversation_checkpoints`);
    /// 3. delete the dropped checkpoints;
    /// 4. delete messages no `checkpoint_messages` row references any more.
    async fn reclaim_unreachable_history_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &str,
        surviving: CheckpointId,
    ) -> Result<i64> {
        sqlx::query(
            "UPDATE runs SET base_checkpoint_id = ?1, head_checkpoint_id = ?1
             WHERE conversation_id = ?2",
        )
        .bind(surviving.0)
        .bind(conversation_id)
        .execute(&mut **tx)
        .await?;

        // The surviving lineage is the parent chain of `surviving`, which
        // includes the root. SQLite requires `WITH RECURSIVE` at the start of the
        // statement, so the CTE is repeated in each DELETE rather than nested in
        // a subquery.
        let lineage = "WITH RECURSIVE lineage(checkpoint_id, parent_checkpoint_id) AS (
                 SELECT checkpoint_id, parent_checkpoint_id
                 FROM conversation_checkpoints WHERE checkpoint_id = ?1
                 UNION ALL
                 SELECT parent.checkpoint_id, parent.parent_checkpoint_id
                 FROM conversation_checkpoints parent
                 JOIN lineage ON parent.checkpoint_id = lineage.parent_checkpoint_id
             )";

        sqlx::query(&format!(
            "{lineage} DELETE FROM checkpoint_messages
             WHERE conversation_id = ?2 AND checkpoint_id NOT IN (SELECT checkpoint_id FROM lineage)"
        ))
        .bind(surviving.0)
        .bind(conversation_id)
        .execute(&mut **tx)
        .await?;
        sqlx::query(&format!(
            "{lineage} DELETE FROM conversation_checkpoints
             WHERE conversation_id = ?2 AND checkpoint_id NOT IN (SELECT checkpoint_id FROM lineage)"
        ))
        .bind(surviving.0)
        .bind(conversation_id)
        .execute(&mut **tx)
        .await?;

        Ok(affected(
            sqlx::query(
                "DELETE FROM messages
                 WHERE conversation_id = ?1
                   AND NOT EXISTS (
                       SELECT 1 FROM checkpoint_messages cm
                       WHERE cm.conversation_id = ?1 AND cm.message_id = messages.message_id
                   )",
            )
            .bind(conversation_id)
            .execute(&mut **tx)
            .await?,
        ))
    }

    /// Objects the Conversation's Messages own, as recorded when they were
    /// written. Reading the typed owner table avoids parsing message payloads.
    async fn conversation_attachment_digests_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &str,
    ) -> Result<Vec<BlobId>> {
        let rows = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT digest FROM message_attachments WHERE conversation_id = ?",
        )
        .bind(conversation_id)
        .fetch_all(&mut **tx)
        .await?;
        let mut digests = Vec::with_capacity(rows.len());
        for raw in rows {
            let Ok(blob) = BlobId::from_bytes(&raw) else {
                continue;
            };
            if !digests.contains(&blob) {
                digests.push(blob);
            }
        }
        Ok(digests)
    }
}

fn affected(result: sqlx::sqlite::SqliteQueryResult) -> i64 {
    result.rows_affected() as i64
}

/// Marker id for the truncation that replaced `checkpoint`.
fn truncation_marker_id(conversation_id: &str, checkpoint: i64) -> String {
    format!("runtime:truncated:{conversation_id}:{checkpoint}")
}

fn is_truncation_marker(message: &CanonicalMessage) -> bool {
    message.message_id.starts_with("runtime:truncated:") && message.origin == Origin::Runtime
}
