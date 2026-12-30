//! Owns Conversation leases and converges Runs left by a previous process.
//!
//! A lease is the authoritative answer to "which Run may write this
//! Conversation". `conversations` no longer stores a run id, so there is no
//! circular ownership: the lease row names the Conversation as its primary key
//! and points at the Run only as data. The heartbeat proves the owning process
//! is alive; startup deletes every lease because no Run survives a restart.

use sqlx::{Row, Sqlite, Transaction};

use crate::{
    model::{ConversationId, RunId},
    Result,
};

use super::{now_ms, Store};

/// How often a live Run renews its lease.
pub const LEASE_HEARTBEAT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);

/// How long a lease stays valid without a heartbeat.
///
/// Three missed renewals absorb one slow write while still bounding how long a
/// crashed owner can block a Conversation. Claims replace an existing lease
/// unconditionally, so expiry is a diagnostic guard, not the takeover path.
pub const LEASE_TTL_MS: i64 = 45_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationLease {
    pub conversation_id: ConversationId,
    pub run_id: RunId,
    pub owner_id: String,
    pub heartbeat_at_ms: i64,
    pub expires_at_ms: i64,
}

/// What startup convergence changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    pub interrupted_runs: u64,
    pub interrupted_llm_calls: u64,
    pub interrupted_tool_rounds: u64,
    pub cleared_leases: u64,
}

impl RecoveryReport {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

impl Store {
    /// Identity of this process in lease rows.
    pub fn instance_id(&self) -> &str {
        &self.integrity.generation
    }

    /// Claims the Conversation for `run_id`, replacing and cancelling the
    /// previous owner.
    ///
    /// Must run inside the claim transaction so ownership and Run creation are
    /// one atomic step.
    pub(crate) async fn claim_lease_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        run_id: &RunId,
        instance_id: &str,
        now: i64,
    ) -> Result<Option<RunId>> {
        let replaced: Option<String> =
            sqlx::query_scalar("SELECT run_id FROM conversation_leases WHERE conversation_id = ?")
                .bind(conversation_id.as_str())
                .fetch_optional(&mut **tx)
                .await?;
        if let Some(replaced) = replaced.as_deref() {
            if replaced != run_id.as_str() {
                sqlx::query(
                    "UPDATE runs SET status = 'cancelled', updated_at_ms = ?
                     WHERE run_id = ? AND status = 'running'",
                )
                .bind(now)
                .bind(replaced)
                .execute(&mut **tx)
                .await?;
                super::overview::aggregate::finish(
                    tx,
                    super::overview::aggregate::Running::Run(replaced),
                    "cancelled",
                )
                .await?;
                sqlx::query(
                    "UPDATE llm_calls SET status = 'cancelled', finished_at_ms = ?,
                     duration_ms = MAX(0, ? - created_at_ms)
                     WHERE run_id = ? AND status = 'running'",
                )
                .bind(now)
                .bind(now)
                .bind(replaced)
                .execute(&mut **tx)
                .await?;
            }
        }
        sqlx::query(
            "INSERT INTO conversation_leases
             (conversation_id, run_id, owner_id, heartbeat_at_ms, expires_at_ms)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(conversation_id) DO UPDATE SET
                run_id = excluded.run_id,
                owner_id = excluded.owner_id,
                heartbeat_at_ms = excluded.heartbeat_at_ms,
                expires_at_ms = excluded.expires_at_ms",
        )
        .bind(conversation_id.as_str())
        .bind(run_id.as_str())
        .bind(instance_id)
        .bind(now)
        .bind(now + LEASE_TTL_MS)
        .execute(&mut **tx)
        .await?;
        Ok(replaced
            .filter(|replaced| replaced != run_id.as_str())
            .map(RunId))
    }

    /// Fails unless `run_id` still owns the Conversation.
    pub(crate) async fn require_lease_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        run_id: &RunId,
    ) -> Result<()> {
        let owned: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM conversation_leases
                WHERE conversation_id = ? AND run_id = ?
             )",
        )
        .bind(conversation_id.as_str())
        .bind(run_id.as_str())
        .fetch_one(&mut **tx)
        .await?;
        if !owned {
            return Err(crate::Error::Store(format!(
                "run {run_id} no longer leases conversation {conversation_id}"
            )));
        }
        Ok(())
    }

    /// Releases the lease if this Run still owns it.
    pub(crate) async fn release_lease_tx(
        tx: &mut Transaction<'_, Sqlite>,
        conversation_id: &ConversationId,
        run_id: &RunId,
    ) -> Result<bool> {
        Ok(sqlx::query(
            "DELETE FROM conversation_leases
             WHERE conversation_id = ? AND run_id = ?",
        )
        .bind(conversation_id.as_str())
        .bind(run_id.as_str())
        .execute(&mut **tx)
        .await?
        .rows_affected()
            == 1)
    }

    /// Renews a live lease. A missing row means the Run lost ownership.
    pub async fn heartbeat_lease(&self, run_id: &RunId) -> Result<bool> {
        let now = now_ms();
        let updated = sqlx::query(
            "UPDATE conversation_leases
             SET heartbeat_at_ms = ?, expires_at_ms = ?
             WHERE run_id = ?",
        )
        .bind(now)
        .bind(now + LEASE_TTL_MS)
        .bind(run_id.as_str())
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(updated == 1)
    }

    pub async fn lease(
        &self,
        conversation_id: &ConversationId,
    ) -> Result<Option<ConversationLease>> {
        let row = sqlx::query(
            "SELECT conversation_id, run_id, owner_id, heartbeat_at_ms, expires_at_ms
             FROM conversation_leases WHERE conversation_id = ?",
        )
        .bind(conversation_id.as_str())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| ConversationLease {
            conversation_id: ConversationId(row.get(0)),
            run_id: RunId(row.get(1)),
            owner_id: row.get(2),
            heartbeat_at_ms: row.get(3),
            expires_at_ms: row.get(4),
        }))
    }

    /// Converges state left behind by a previous process.
    ///
    /// No Run can survive a restart, so every `running` row is stale. Marking
    /// it `interrupted` (instead of `failed` or `cancelled`) keeps the reason
    /// distinguishable in history, and clearing the leases is what allows the
    /// next claim to make progress without waiting for a heartbeat timeout.
    #[tracing::instrument(name = "store.recover", skip_all)]
    pub async fn recover_interrupted_runs(&self) -> Result<RecoveryReport> {
        let _write = self.writes.lock().await;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let now = now_ms();
        let interrupted_runs = sqlx::query(
            "UPDATE runs
             SET status = 'interrupted',
                 failure_category = 'interrupted',
                 failure_summary = 'process restarted before the Run finished',
                 updated_at_ms = ?
             WHERE status = 'running'",
        )
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        super::overview::aggregate::finish(
            &mut tx,
            super::overview::aggregate::Running::All,
            "error",
        )
        .await?;
        let interrupted_llm_calls = sqlx::query(
            "UPDATE llm_calls
             SET status = 'error',
                 error_kind = 'interrupted',
                 error_message = 'process restarted while the call was running',
                 finished_at_ms = ?,
                 duration_ms = MAX(0, ? - created_at_ms)
             WHERE status = 'running'",
        )
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        // Pending rounds belong to a Run that can never resume locally. Cursor
        // resends its own conversation state, so keeping them "pending" would
        // only block retention with state nothing can settle.
        let interrupted_tool_rounds = sqlx::query(
            "UPDATE tool_rounds SET status = 'interrupted', updated_at_ms = ?
             WHERE status = 'pending'",
        )
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        sqlx::query(
            "UPDATE tool_round_calls SET status = 'interrupted'
             WHERE status = 'pending'",
        )
        .execute(&mut *tx)
        .await?;
        let cleared_leases = sqlx::query("DELETE FROM conversation_leases")
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        let report = RecoveryReport {
            interrupted_runs,
            interrupted_llm_calls,
            interrupted_tool_rounds,
            cleared_leases,
        };
        if !report.is_empty() {
            tracing::warn!(
                interrupted_runs,
                interrupted_llm_calls,
                interrupted_tool_rounds,
                cleared_leases,
                "converged Runs left by a previous process"
            );
        }
        Ok(report)
    }
}
