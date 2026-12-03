//! Persists immutable internal Conversation checkpoints.
//!
//! A checkpoint digest is folded from its parent digest plus the digests of the
//! messages it adds, so appending costs the new messages only. See
//! `docs/2.0-plan.md` section 3 ("Store a digest per message...") and
//! `docs/2.0-baselines.md` for why the previous full-history digest was the
//! 110x append regression.
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, Transaction};

use crate::{
    model::{CanonicalMessage, CheckpointId, ConversationId, RunId},
    Error, Result,
};

use super::{now_ms, Store};

/// Domain separator for a root digest. A root commits to no messages, so it is
/// a constant; separating it from child digests keeps the two unforgeable.
const ROOT_DOMAIN: u8 = 0x00;
/// Domain separator for a child digest.
const CHILD_DOMAIN: u8 = 0x01;

impl Store {
    pub async fn ensure_conversation(
        &self,
        conversation_id: &ConversationId,
    ) -> Result<CheckpointId> {
        let _write = self.writes.lock().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let checkpoint = Self::ensure_conversation_tx(&mut tx, conversation_id).await?;
        tx.commit().await?;
        Ok(checkpoint)
    }

    pub async fn load_checkpoint_messages(
        &self,
        checkpoint_id: CheckpointId,
    ) -> Result<Vec<CanonicalMessage>> {
        let mut tx = self.pool.begin().await?;
        let messages = Self::load_checkpoint_messages_tx(&mut tx, checkpoint_id.0).await?;
        tx.commit().await?;
        Ok(messages)
    }

    pub async fn checkpoint_parent(
        &self,
        checkpoint_id: CheckpointId,
    ) -> Result<Option<CheckpointId>> {
        let parent = sqlx::query_scalar::<_, Option<i64>>(
            "SELECT parent_checkpoint_id FROM conversation_checkpoints WHERE checkpoint_id = ?",
        )
        .bind(checkpoint_id.0)
        .fetch_optional(&self.pool)
        .await?
        .flatten()
        .map(CheckpointId);
        Ok(parent)
    }

    pub async fn load_current_messages(
        &self,
        conversation_id: &ConversationId,
    ) -> Result<Vec<CanonicalMessage>> {
        let Some(checkpoint_id) = sqlx::query_scalar::<_, i64>(
            "SELECT current_checkpoint_id FROM conversations WHERE conversation_id = ?",
        )
        .bind(conversation_id.as_str())
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(Vec::new());
        };
        self.load_checkpoint_messages(CheckpointId(checkpoint_id))
            .await
    }

    /// Rewinds `base_checkpoint_id` through already-committed children.
    ///
    /// The walk follows child checkpoints and compares each child's additions in
    /// order. Checkpoints may contain one message or a batch, so the checkpoint
    /// boundary — not the message count — is what advances. A commit barrier
    /// guarantees the client has observed every message of a checkpoint before
    /// the next one is written, so a request it resends covers whole
    /// checkpoints. Matching a partial checkpoint would let the retry append
    /// messages that already exist as a sibling and reuse its digest, so the
    /// walk deliberately stops before one.
    ///
    /// The cost is the number of checkpoints the additions cover, not the size
    /// of the stored history. The earlier per-message digest lookup forced one
    /// checkpoint per message; batching initial and tool updates needs the
    /// boundary form.
    pub async fn match_checkpoint_prefix(
        &self,
        conversation_id: &ConversationId,
        base_checkpoint_id: CheckpointId,
        additions: &[CanonicalMessage],
    ) -> Result<(CheckpointId, usize)> {
        let mut checkpoint = base_checkpoint_id;
        let mut consumed = 0;
        while consumed < additions.len() {
            let children: Vec<i64> = sqlx::query_scalar(
                "SELECT checkpoint_id FROM conversation_checkpoints
                 WHERE conversation_id = ? AND parent_checkpoint_id = ?
                 ORDER BY checkpoint_id",
            )
            .bind(conversation_id.as_str())
            .bind(checkpoint.0)
            .fetch_all(&self.pool)
            .await?;
            let mut advanced = false;
            for child in children {
                let messages = self.checkpoint_additions(CheckpointId(child)).await?;
                if messages.is_empty() || !additions[consumed..].starts_with(&messages) {
                    continue;
                }
                consumed += messages.len();
                checkpoint = CheckpointId(child);
                advanced = true;
                break;
            }
            if !advanced {
                break;
            }
        }
        Ok((checkpoint, consumed))
    }

    /// Messages added by exactly one checkpoint, in commit order.
    async fn checkpoint_additions(
        &self,
        checkpoint: CheckpointId,
    ) -> Result<Vec<CanonicalMessage>> {
        let payloads: Vec<String> = sqlx::query_scalar(
            "SELECT m.payload_json
             FROM checkpoint_messages cm
             JOIN messages m
               ON m.conversation_id = cm.conversation_id AND m.message_id = cm.message_id
             WHERE cm.checkpoint_id = ?
             ORDER BY cm.ordinal",
        )
        .bind(checkpoint.0)
        .fetch_all(&self.pool)
        .await?;
        payloads
            .into_iter()
            .map(|payload| Ok(serde_json::from_str(&payload)?))
            .collect()
    }

    pub async fn import_checkpoint(
        &self,
        conversation_id: &ConversationId,
        messages: &[CanonicalMessage],
    ) -> Result<CheckpointId> {
        let _write = self.writes.lock().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = Self::ensure_conversation_tx(&mut tx, conversation_id).await?;
        let current_digest = Self::checkpoint_digest_tx(&mut tx, current.0).await?;
        // The stored history is needed exactly once per request: the incoming
        // client history has to be compared against it to find the shared
        // prefix. Everything after that step is digest arithmetic.
        let current_messages = Self::load_checkpoint_messages_tx(&mut tx, current.0).await?;
        let (parent, additions, digest) = if messages.starts_with(&current_messages) {
            let additions = &messages[current_messages.len()..];
            if additions.is_empty() {
                tx.commit().await?;
                return Ok(current);
            }
            let digest = roll_digest(&current_digest, additions)?;
            (current, additions, digest)
        } else {
            let root: i64 = sqlx::query_scalar(
                "SELECT checkpoint_id FROM conversation_checkpoints
                 WHERE conversation_id = ? AND parent_checkpoint_id IS NULL",
            )
            .bind(conversation_id.as_str())
            .fetch_one(&mut *tx)
            .await?;
            (CheckpointId(root), messages, history_digest(messages)?)
        };
        if let Some(existing) = sqlx::query_scalar::<_, i64>(
            "SELECT checkpoint_id FROM conversation_checkpoints
             WHERE conversation_id = ? AND state_digest = ?",
        )
        .bind(conversation_id.as_str())
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(CheckpointId(existing));
        }
        let checkpoint =
            Self::insert_checkpoint_tx(&mut tx, conversation_id, parent, additions, digest).await?;
        tx.commit().await?;
        Ok(checkpoint)
    }

    #[tracing::instrument(
        name = "store.checkpoint_append",
        skip_all,
        fields(
            conversation_id = %conversation_id,
            run_id = %run_id,
            expected_checkpoint_id = expected.0,
            added_messages = additions.len(),
        )
    )]
    pub async fn append_checkpoint(
        &self,
        conversation_id: &ConversationId,
        run_id: &RunId,
        expected: CheckpointId,
        additions: &[CanonicalMessage],
    ) -> Result<CheckpointId> {
        if additions.is_empty() {
            return Ok(expected);
        }
        let parent_digest = self.checkpoint_digest(expected).await?;
        let digest = roll_digest(&parent_digest, additions)?;
        let _write = self.writes.lock().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let checkpoint = Self::append_checkpoint_with_digest_tx(
            &mut tx,
            conversation_id,
            run_id,
            expected,
            additions,
            digest,
        )
        .await?;
        tx.commit().await?;
        Ok(checkpoint)
    }

    pub async fn replace_checkpoint(
        &self,
        conversation_id: &ConversationId,
        run_id: &RunId,
        expected: CheckpointId,
        messages: &[CanonicalMessage],
    ) -> Result<CheckpointId> {
        let digest = history_digest(messages)?;
        let _write = self.writes.lock().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        Self::require_active_head_tx(&mut tx, conversation_id, run_id, expected).await?;
        let root: i64 = sqlx::query_scalar(
            "SELECT checkpoint_id FROM conversation_checkpoints
             WHERE conversation_id = ? AND parent_checkpoint_id IS NULL",
        )
        .bind(conversation_id.as_str())
        .fetch_one(&mut *tx)
        .await?;
        let checkpoint = Self::insert_checkpoint_tx(
            &mut tx,
            conversation_id,
            CheckpointId(root),
            messages,
            digest,
        )
        .await?;
        let updated = sqlx::query(
            "UPDATE conversations SET current_checkpoint_id = ?, updated_at_ms = ?
             WHERE conversation_id = ? AND current_checkpoint_id = ?
               AND EXISTS (
                    SELECT 1 FROM conversation_leases l
                    WHERE l.conversation_id = conversations.conversation_id AND l.run_id = ?
               )",
        )
        .bind(checkpoint.0)
        .bind(now_ms())
        .bind(conversation_id.as_str())
        .bind(expected.0)
        .bind(run_id.as_str())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if updated != 1 {
            return Err(Error::Store(format!(
                "lost active ownership while replacing checkpoint for run {run_id}"
            )));
        }
        sqlx::query("UPDATE runs SET head_checkpoint_id = ?, updated_at_ms = ? WHERE run_id = ?")
            .bind(checkpoint.0)
            .bind(now_ms())
            .bind(run_id.as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(checkpoint)
    }

    /// Appends `message` unless the live history already holds it.
    ///
    /// Convenience wrapper over [`Self::append_messages_once`] for callers that
    /// commit a single message.
    pub async fn append_message_once(
        &self,
        conversation_id: &ConversationId,
        run_id: &RunId,
        expected: CheckpointId,
        message: &CanonicalMessage,
    ) -> Result<(CheckpointId, bool)> {
        let (checkpoint, inserted) = self
            .append_messages_once(
                conversation_id,
                run_id,
                expected,
                std::slice::from_ref(message),
            )
            .await?;
        Ok((checkpoint, !inserted.is_empty()))
    }

    /// Appends the messages `expected` does not already hold as one checkpoint.
    ///
    /// "Already holds it" is scoped to the lineage of `expected`, not the whole
    /// conversation. A retried background completion resends a runtime message
    /// that an earlier Run committed, so it must be recognised as a duplicate.
    /// A pruned or abandoned branch, on the other hand, keeps its `messages`
    /// rows until the next prune, so a conversation-wide lookup would report
    /// that message as present and silently skip a legitimate append.
    ///
    /// Both lookups are indexed: the message identity is resolved on the
    /// primary key and the runtime event index, then confirmed against the
    /// checkpoint lineage, whose length is the number of checkpoints rather
    /// than the number of messages.
    ///
    /// Returns the new head and the messages that were actually inserted, in
    /// order, so the caller can apply exactly those to its in-memory snapshot.
    pub async fn append_messages_once(
        &self,
        conversation_id: &ConversationId,
        run_id: &RunId,
        expected: CheckpointId,
        messages: &[CanonicalMessage],
    ) -> Result<(CheckpointId, Vec<CanonicalMessage>)> {
        if messages.is_empty() {
            return Ok((expected, Vec::new()));
        }
        let _write = self.writes.lock().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut seen = std::collections::HashMap::<&str, usize>::new();
        let mut additions = Vec::with_capacity(messages.len());
        for (index, message) in messages.iter().enumerate() {
            if let Some(&first) = seen.get(message.message_id.as_str()) {
                // Repeating an identity inside one checkpoint would insert the
                // same message twice. Identical content is a duplicate; a
                // different body is the same conflict a stored row would raise.
                if messages[first] != *message {
                    return Err(Error::Store(format!(
                        "message id or runtime event reused with different content: {}",
                        message.message_id
                    )));
                }
                continue;
            }
            seen.insert(message.message_id.as_str(), index);
            let mut duplicate = false;
            for message_id in Self::message_identities_tx(
                &mut tx,
                conversation_id,
                &message.message_id,
                &message.runtime_event_id,
            )
            .await?
            {
                let Some(payload) =
                    Self::lineage_payload_tx(&mut tx, expected.0, &message_id).await?
                else {
                    continue;
                };
                let existing: CanonicalMessage = serde_json::from_str(&payload)?;
                if existing != *message {
                    return Err(Error::Store(format!(
                        "message id or runtime event reused with different content: {}",
                        message.message_id
                    )));
                }
                duplicate = true;
            }
            if !duplicate {
                additions.push(message.clone());
            }
        }
        if additions.is_empty() {
            tx.commit().await?;
            return Ok((expected, additions));
        }
        let parent_digest = Self::checkpoint_digest_tx(&mut tx, expected.0).await?;
        let digest = roll_digest(&parent_digest, &additions)?;
        let checkpoint = Self::append_checkpoint_with_digest_tx(
            &mut tx,
            conversation_id,
            run_id,
            expected,
            &additions,
            digest,
        )
        .await?;
        tx.commit().await?;
        Ok((checkpoint, additions))
    }

    /// Message ids that `message` could collide with: the same id, or the same
    /// runtime event under a different id. Both are indexed lookups.
    async fn message_identities_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        message_id: &str,
        runtime_event_id: &Option<String>,
    ) -> Result<Vec<String>> {
        sqlx::query_scalar(
            "SELECT message_id FROM messages
             WHERE conversation_id = ? AND (message_id = ? OR runtime_event_id = ?)",
        )
        .bind(conversation_id.as_str())
        .bind(message_id)
        .bind(runtime_event_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(Into::into)
    }

    /// The stored payload of `message_id`, but only when the checkpoint lineage
    /// rooted at `checkpoint_id` contains it.
    async fn lineage_payload_tx(
        tx: &mut Transaction<'_, Sqlite>,
        checkpoint_id: i64,
        message_id: &str,
    ) -> Result<Option<String>> {
        sqlx::query_scalar(
            "WITH RECURSIVE lineage(checkpoint_id, parent_checkpoint_id) AS (
                 SELECT checkpoint_id, parent_checkpoint_id
                 FROM conversation_checkpoints WHERE checkpoint_id = ?
                 UNION ALL
                 SELECT c.checkpoint_id, c.parent_checkpoint_id
                 FROM conversation_checkpoints c
                 JOIN lineage ON c.checkpoint_id = lineage.parent_checkpoint_id
             )
             SELECT m.payload_json
             FROM lineage
             JOIN checkpoint_messages cm ON cm.checkpoint_id = lineage.checkpoint_id
             JOIN messages m
               ON m.conversation_id = cm.conversation_id AND m.message_id = cm.message_id
             WHERE cm.message_id = ?
             LIMIT 1",
        )
        .bind(checkpoint_id)
        .bind(message_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(Into::into)
    }

    pub(crate) async fn append_checkpoint_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        run_id: &RunId,
        expected: CheckpointId,
        additions: &[CanonicalMessage],
    ) -> Result<CheckpointId> {
        let parent_digest = Self::checkpoint_digest_tx(tx, expected.0).await?;
        let digest = roll_digest(&parent_digest, additions)?;
        Self::append_checkpoint_with_digest_tx(
            tx,
            conversation_id,
            run_id,
            expected,
            additions,
            digest,
        )
        .await
    }

    async fn checkpoint_digest(&self, checkpoint: CheckpointId) -> Result<[u8; 32]> {
        let digest: Vec<u8> = sqlx::query_scalar(
            "SELECT state_digest FROM conversation_checkpoints WHERE checkpoint_id = ?",
        )
        .bind(checkpoint.0)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| Error::Store(format!("checkpoint not found: {}", checkpoint.0)))?;
        digest.try_into().map_err(|_| {
            Error::Store(format!(
                "checkpoint {} has a malformed digest",
                checkpoint.0
            ))
        })
    }

    pub(super) async fn checkpoint_digest_tx(
        tx: &mut Transaction<'_, Sqlite>,
        checkpoint_id: i64,
    ) -> Result<[u8; 32]> {
        let digest: Vec<u8> = sqlx::query_scalar(
            "SELECT state_digest FROM conversation_checkpoints WHERE checkpoint_id = ?",
        )
        .bind(checkpoint_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| Error::Store(format!("checkpoint not found: {checkpoint_id}")))?;
        digest
            .try_into()
            .map_err(|_| Error::Store(format!("checkpoint {checkpoint_id} has a malformed digest")))
    }

    async fn append_checkpoint_with_digest_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        run_id: &RunId,
        expected: CheckpointId,
        additions: &[CanonicalMessage],
        digest: [u8; 32],
    ) -> Result<CheckpointId> {
        Self::require_active_head_tx(tx, conversation_id, run_id, expected).await?;
        if sqlx::query_scalar::<_, i64>(
            "SELECT checkpoint_id FROM conversation_checkpoints
             WHERE conversation_id = ? AND state_digest = ?",
        )
        .bind(conversation_id.as_str())
        .bind(digest.as_slice())
        .fetch_optional(&mut **tx)
        .await?
        .is_some()
        {
            return Err(Error::Store(
                "active append would reuse an existing checkpoint instead of creating a child"
                    .into(),
            ));
        }
        let checkpoint =
            Self::insert_checkpoint_tx(tx, conversation_id, expected, additions, digest).await?;
        let updated = sqlx::query(
            "UPDATE conversations SET current_checkpoint_id = ?, updated_at_ms = ?
             WHERE conversation_id = ? AND current_checkpoint_id = ?
               AND EXISTS (
                    SELECT 1 FROM conversation_leases l
                    WHERE l.conversation_id = conversations.conversation_id AND l.run_id = ?
               )",
        )
        .bind(checkpoint.0)
        .bind(now_ms())
        .bind(conversation_id.as_str())
        .bind(expected.0)
        .bind(run_id.as_str())
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if updated != 1 {
            return Err(Error::Store(format!(
                "lost active ownership while appending checkpoint for run {run_id}"
            )));
        }
        sqlx::query("UPDATE runs SET head_checkpoint_id = ?, updated_at_ms = ? WHERE run_id = ?")
            .bind(checkpoint.0)
            .bind(now_ms())
            .bind(run_id.as_str())
            .execute(&mut **tx)
            .await?;
        Ok(checkpoint)
    }

    pub(super) async fn insert_checkpoint_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        parent: CheckpointId,
        additions: &[CanonicalMessage],
        digest: [u8; 32],
    ) -> Result<CheckpointId> {
        for message in additions {
            Self::put_message_tx(tx, conversation_id, message).await?;
        }
        let checkpoint = sqlx::query(
            "INSERT INTO conversation_checkpoints
             (conversation_id, parent_checkpoint_id, state_digest, created_at_ms)
             VALUES (?, ?, ?, ?)",
        )
        .bind(conversation_id.as_str())
        .bind(parent.0)
        .bind(digest.as_slice())
        .bind(now_ms())
        .execute(&mut **tx)
        .await?
        .last_insert_rowid();
        for (ordinal, message) in additions.iter().enumerate() {
            sqlx::query(
                "INSERT INTO checkpoint_messages(checkpoint_id, ordinal, conversation_id, message_id)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(checkpoint)
            .bind(ordinal as i64)
            .bind(conversation_id.as_str())
            .bind(&message.message_id)
            .execute(&mut **tx)
            .await?;
        }
        Ok(CheckpointId(checkpoint))
    }

    pub(super) async fn append_checkpoint_unchecked_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        parent: CheckpointId,
        additions: &[CanonicalMessage],
    ) -> Result<CheckpointId> {
        let parent_digest = Self::checkpoint_digest_tx(tx, parent.0).await?;
        let digest = roll_digest(&parent_digest, additions)?;
        Self::insert_checkpoint_tx(tx, conversation_id, parent, additions, digest).await
    }
}

/// Digest of an empty history: the root checkpoint every lineage starts from.
pub(crate) fn root_digest() -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update([ROOT_DOMAIN]);
    hasher.finalize().into()
}

/// Digest of `parent` extended by `additions`, in order.
///
/// This is the whole reason an append is O(new messages): the parent digest
/// already commits to everything before it, so only the additions are hashed.
fn roll_digest(parent: &[u8; 32], additions: &[CanonicalMessage]) -> Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    hasher.update([CHILD_DOMAIN]);
    hasher.update(parent);
    for message in additions {
        let bytes = serde_json::to_vec(message)?;
        hasher.update((bytes.len() as u64).to_be_bytes());
        hasher.update(bytes);
    }
    Ok(hasher.finalize().into())
}

/// Digest of a complete history that hangs directly off the root.
///
/// Used where the caller already holds every message: imports, replacements,
/// and maintenance rewrites.
pub(crate) fn history_digest(messages: &[CanonicalMessage]) -> Result<[u8; 32]> {
    roll_digest(&root_digest(), messages)
}
