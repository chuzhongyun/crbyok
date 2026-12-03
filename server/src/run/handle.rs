//! Provides phase-aware command submission and cancellation for an active Run.

use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::model::{CanonicalMessage, RunId, ToolResult};

use super::{CommandResult, MessageBatch, RunCommand};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPhase {
    Running,
    Finalizing,
    Ended,
}

#[derive(Clone)]
pub(crate) struct RunPhaseControl {
    value: Arc<Mutex<RunPhase>>,
}

impl RunPhaseControl {
    pub(crate) fn new() -> Self {
        Self {
            value: Arc::new(Mutex::new(RunPhase::Running)),
        }
    }

    pub(crate) fn get(&self) -> RunPhase {
        *self.value.lock()
    }

    pub(crate) fn begin_finalizing(&self) {
        let mut phase = self.value.lock();
        if *phase == RunPhase::Running {
            *phase = RunPhase::Finalizing;
        }
    }

    pub(crate) fn resume_running(&self) {
        let mut phase = self.value.lock();
        if *phase == RunPhase::Finalizing {
            *phase = RunPhase::Running;
        }
    }

    pub(crate) fn finish(&self) {
        *self.value.lock() = RunPhase::Ended;
    }
}

#[derive(Clone)]
pub struct RunHandle {
    run_id: RunId,
    phase: RunPhaseControl,
    commands: mpsc::Sender<RunCommand>,
    cancellation: CancellationToken,
}

impl RunHandle {
    pub(crate) fn new(
        run_id: RunId,
        phase: RunPhaseControl,
        commands: mpsc::Sender<RunCommand>,
        cancellation: CancellationToken,
    ) -> Self {
        Self {
            run_id,
            phase,
            commands,
            cancellation,
        }
    }

    pub fn run_id(&self) -> &RunId {
        &self.run_id
    }

    pub fn phase(&self) -> RunPhase {
        self.phase.get()
    }

    pub async fn insert_messages(
        &self,
        event_id: String,
        messages: Vec<CanonicalMessage>,
    ) -> CommandResult {
        self.submit_messages(event_id, messages, false).await
    }

    pub async fn break_messages(
        &self,
        event_id: String,
        messages: Vec<CanonicalMessage>,
    ) -> CommandResult {
        self.submit_messages(event_id, messages, true).await
    }

    async fn submit_messages(
        &self,
        event_id: String,
        messages: Vec<CanonicalMessage>,
        should_break: bool,
    ) -> CommandResult {
        let (result, delivered) = oneshot::channel();
        let batch = MessageBatch {
            event_id,
            messages,
            result,
        };
        let command = if should_break {
            RunCommand::BreakMessages(batch)
        } else {
            RunCommand::InsertMessages(batch)
        };
        // The queue is bounded and these commands are acknowledged, so a full
        // queue means the Run is behind, not that it is gone: wait for room
        // rather than reporting a delivery that never happened.
        let sent = match self.phase.get() {
            RunPhase::Running => self.commands.send(command).await.is_ok(),
            RunPhase::Finalizing => return CommandResult::RunClosing,
            RunPhase::Ended => return CommandResult::RunEnded,
        };
        if !sent {
            return match self.phase() {
                RunPhase::Running => CommandResult::RunEnded,
                RunPhase::Finalizing => CommandResult::RunClosing,
                RunPhase::Ended => CommandResult::RunEnded,
            };
        }
        delivered.await.unwrap_or_else(|_| match self.phase() {
            RunPhase::Running => CommandResult::RunEnded,
            RunPhase::Finalizing => CommandResult::RunClosing,
            RunPhase::Ended => CommandResult::RunEnded,
        })
    }

    pub async fn tool_result(&self, result: ToolResult) -> CommandResult {
        match self.phase.get() {
            RunPhase::Running => {}
            RunPhase::Finalizing => return CommandResult::RunClosing,
            RunPhase::Ended => return CommandResult::RunEnded,
        }
        if self
            .commands
            .send(RunCommand::ToolResult(result))
            .await
            .is_ok()
        {
            return CommandResult::Applied;
        }
        match self.phase() {
            RunPhase::Running => CommandResult::RunEnded,
            RunPhase::Finalizing => CommandResult::RunClosing,
            RunPhase::Ended => CommandResult::RunEnded,
        }
    }

    pub fn cancel(&self) {
        self.cancellation.cancel();
        // Cancellation also travels on its own token, so a full queue must not
        // make the caller wait or block the drop paths that call this.
        let _ = self.commands.try_send(RunCommand::Cancel);
    }

    pub fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }
}
