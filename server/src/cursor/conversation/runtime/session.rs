//! Terminates one transport and reports its end to the registry.
//!
//! `TransportActorGuard` runs on every actor exit path, including panic-free
//! early returns and transport replacement, so a transport is never left
//! registered after its actor stopped. The `finish_*` helpers write the Connect
//! end-stream frame that Cursor expects when a Bidi session ends.

use tokio_util::sync::CancellationToken;

use crate::{
    cursor::conversation::{finish_cancelled, finish_failed, finish_success},
    cursor::{protocol::proto::agent::v1 as pb, transport::TransportHandle},
    storage::Store,
};

use super::generation::RunGeneration;
use crate::cursor::conversation::{ConversationRegistry, RunFinish, TransportFinish};

pub(super) struct FinishGeneration(pub(super) CancellationToken);

impl Drop for FinishGeneration {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(super) struct TransportActorGuard {
    pub(super) handle: TransportHandle,
    pub(super) registry: ConversationRegistry,
    pub(super) id: u64,
}

impl Drop for TransportActorGuard {
    fn drop(&mut self) {
        self.registry.child_finished(
            &self.handle,
            &RunFinish::Transport(TransportFinish::Cancelled),
        );
        self.registry
            .unregister_transport(self.handle.request_id(), self.id);
        self.handle.close_transport();
    }
}

pub(super) async fn finish_pending(
    handle: &TransportHandle,
    store: &Store,
    current: &Option<RunGeneration>,
    pending: Option<(u64, TransportFinish)>,
) {
    let Some((generation, finish)) = pending else {
        return;
    };
    if current
        .as_ref()
        .is_some_and(|current| current.id == generation)
    {
        finish_transport(handle, store, finish).await;
    }
}

async fn finish_transport(handle: &TransportHandle, store: &Store, finish: TransportFinish) {
    match finish {
        TransportFinish::Success => finish_success(handle),
        TransportFinish::Failed(error) => {
            let settings = store.cursor_error_settings().await.unwrap_or_default();
            let _ = finish_failed(handle, &error, settings);
        }
        TransportFinish::Cancelled => {
            let _ = finish_cancelled(handle);
        }
    }
}

pub(super) fn runtime_action_name(action: &pb::conversation_action::Action) -> &'static str {
    use pb::conversation_action::Action;

    match action {
        Action::UserMessageAction(_) => "UserMessageAction",
        Action::ResumeAction(_) => "ResumeAction",
        Action::CancelAction(_) => "CancelAction",
        Action::SummarizeAction(_) => "SummarizeAction",
        Action::ShellCommandAction(_) => "ShellCommandAction",
        Action::StartPlanAction(_) => "StartPlanAction",
        Action::ExecutePlanAction(_) => "ExecutePlanAction",
        Action::AsyncAskQuestionCompletionAction(_) => "AsyncAskQuestionCompletionAction",
        Action::CancelSubagentAction(_) => "CancelSubagentAction",
        Action::BackgroundTaskCompletionAction(_) => "BackgroundTaskCompletionAction",
        Action::BackgroundShellAction(_) => "BackgroundShellAction",
        Action::BackgroundSubagentAction(_) => "BackgroundSubagentAction",
        Action::SubscriptionNotificationAction(_) => "SubscriptionNotificationAction",
        Action::GoalContinuationAction(_) => "GoalContinuationAction",
        Action::InjectContextAction(_) => "InjectContextAction",
    }
}
