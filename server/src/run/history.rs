//! Keeps one Run generation's history in memory and projects it for providers.

use std::sync::Arc;

use crate::{
    model::{CanonicalMessage, CheckpointId, ProjectedMessage},
    storage::Store,
};

pub(super) use run_core::user_terminated;

/// The committed history of one Run generation, loaded once after the claim.
///
/// Appends are applied in memory instead of reloading the checkpoint: the Run
/// only needs the messages it is about to commit, and the provider projection
/// is derived by the pure reducer in `run-core`. `projected` is a shared
/// immutable snapshot, so handing it to a provider request does not copy the
/// messages.
pub(super) struct HistorySnapshot {
    checkpoint: CheckpointId,
    history: run_core::ProjectedHistory,
    projected: Arc<[ProjectedMessage]>,
}

impl HistorySnapshot {
    pub(super) async fn load(store: &Store, checkpoint: CheckpointId) -> crate::Result<Self> {
        let messages = store.load_checkpoint_messages(checkpoint).await?;
        let history = run_core::ProjectedHistory::new(messages)?;
        let projected = history.projected_owned().into();
        Ok(Self {
            checkpoint,
            history,
            projected,
        })
    }

    pub(super) fn checkpoint(&self) -> CheckpointId {
        self.checkpoint
    }

    pub(super) fn messages(&self) -> &[CanonicalMessage] {
        self.history.messages()
    }

    pub(super) fn projected(&self) -> Arc<[ProjectedMessage]> {
        self.projected.clone()
    }

    /// Applies a checkpoint that extends the current one by `additions`.
    pub(super) fn append(
        &mut self,
        checkpoint: CheckpointId,
        additions: &[CanonicalMessage],
    ) -> crate::Result<()> {
        self.history.append(additions)?;
        self.checkpoint = checkpoint;
        self.projected = self.history.projected_owned().into();
        Ok(())
    }

    /// Replaces the whole history, as compaction does.
    pub(super) fn replace(
        &mut self,
        checkpoint: CheckpointId,
        messages: &[CanonicalMessage],
    ) -> crate::Result<()> {
        self.history.replace(messages)?;
        self.checkpoint = checkpoint;
        self.projected = self.history.projected_owned().into();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        ConversationId, ModelSpec, Origin, PreparedRun, PromptSpec, Role, RunAction, RunId, RunKind,
    };

    fn prepared(conversation: &ConversationId, run: &str, base: CheckpointId) -> PreparedRun {
        PreparedRun {
            run_id: RunId::new(run),
            cursor_request_id: None,
            cursor_http_version: None,
            conversation_id: conversation.clone(),
            kind: RunKind::Root,
            model: ModelSpec::new("test-model"),
            prompt: PromptSpec {
                instructions: String::new(),
                tools: Vec::new(),
            },
            initial_messages: Vec::new(),
            action: RunAction::Start,
            base_checkpoint_id: base,
        }
    }

    fn user(id: &str) -> CanonicalMessage {
        CanonicalMessage::text(id, Role::User, Origin::User, id)
    }

    #[tokio::test]
    async fn in_memory_appends_match_reloading_the_committed_checkpoint() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let conversation = ConversationId::new("history-snapshot");
        let head = store.ensure_conversation(&conversation).await.unwrap();
        let run = prepared(&conversation, "snapshot-run", head);
        store.claim_run(&run).await.unwrap();

        let additions = [user("m1"), user("m2")];
        let committed = store
            .append_checkpoint(&conversation, &run.run_id, head, &additions)
            .await
            .unwrap();

        let mut snapshot = HistorySnapshot::load(&store, head).await.unwrap();
        snapshot.append(committed, &additions).unwrap();
        let reloaded = HistorySnapshot::load(&store, committed).await.unwrap();

        assert_eq!(snapshot.checkpoint(), committed);
        assert_eq!(snapshot.messages(), reloaded.messages());
        assert_eq!(snapshot.projected().as_ref(), reloaded.projected().as_ref());
    }

    #[tokio::test]
    async fn in_memory_replacement_matches_reloading_a_compacted_checkpoint() {
        let store = Store::connect("sqlite::memory:").await.unwrap();
        let conversation = ConversationId::new("history-compaction");
        let head = store.ensure_conversation(&conversation).await.unwrap();
        let run = prepared(&conversation, "compaction-run", head);
        store.claim_run(&run).await.unwrap();
        let original = [user("m1"), user("m2")];
        let appended = store
            .append_checkpoint(&conversation, &run.run_id, head, &original)
            .await
            .unwrap();

        let mut snapshot = HistorySnapshot::load(&store, appended).await.unwrap();
        let summary = [user("summary")];
        let compacted = store
            .replace_checkpoint(&conversation, &run.run_id, appended, &summary)
            .await
            .unwrap();
        snapshot.replace(compacted, &summary).unwrap();
        let reloaded = HistorySnapshot::load(&store, compacted).await.unwrap();

        assert_eq!(snapshot.messages(), reloaded.messages());
        assert_eq!(snapshot.projected().as_ref(), reloaded.projected().as_ref());
    }
}
