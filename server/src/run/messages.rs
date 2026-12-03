//! Commits runtime messages once and acknowledges their delivery result.

use tokio_util::sync::CancellationToken;

use crate::{model::PreparedRun, storage::Store};

use super::{
    engine::{client_failure, emit, wait_for_state_ready},
    history::HistorySnapshot,
    CommandResult, CommitBarrier, CommitCause, MessageBatch, MessagesCommitted, RunCommand,
    RunEvent, RunFailure, RunOutcome, RunPort,
};

pub(super) async fn append_batches(
    store: &Store,
    prepared: &PreparedRun,
    client: &mut RunPort,
    cancellation: &CancellationToken,
    history: &mut HistorySnapshot,
    batches: Vec<MessageBatch>,
) -> Result<bool, RunOutcome> {
    let mut inserted_any = false;
    for batch in batches {
        let inserted = append_batch(store, prepared, client, cancellation, history, batch).await?;
        inserted_any |= inserted;
    }
    Ok(inserted_any)
}

/// Commits one runtime event's messages as a single checkpoint.
///
/// A batch is one protocol event, so committing it atomically keeps a retried
/// event all-or-nothing and saves one transaction per message.
async fn append_batch(
    store: &Store,
    prepared: &PreparedRun,
    client: &mut RunPort,
    cancellation: &CancellationToken,
    history: &mut HistorySnapshot,
    batch: MessageBatch,
) -> Result<bool, RunOutcome> {
    let MessageBatch {
        event_id,
        messages,
        result,
    } = batch;
    for message in &messages {
        if message.runtime_event_id.is_none() {
            return Err(RunOutcome::Failed(RunFailure::Protocol(
                "runtime message has no event identity".into(),
            )));
        }
    }
    let (checkpoint, inserted) = store
        .append_messages_once(
            &prepared.conversation_id,
            &prepared.run_id,
            history.checkpoint(),
            &messages,
        )
        .await
        .map_err(|error| RunOutcome::Failed(error.into()))?;
    let applied = !inserted.is_empty();
    if applied {
        history
            .append(checkpoint, &inserted)
            .map_err(|error| RunOutcome::Failed(error.into()))?;
        let (barrier, ready) = CommitBarrier::before_continue();
        emit(
            client,
            RunEvent::MessagesCommitted(MessagesCommitted {
                checkpoint_id: checkpoint,
                tool_round_version: 0,
                cause: CommitCause::RuntimeEvent { event_id },
                barrier,
            }),
        )
        .await
        .map_err(|_| client_failure())?;
        wait_for_state_ready(ready, cancellation).await?;
    }
    let _ = result.send(if applied {
        CommandResult::Applied
    } else {
        CommandResult::Duplicate
    });
    Ok(applied)
}

pub(super) fn drain_accepted(client: &mut RunPort) -> Result<Vec<MessageBatch>, RunOutcome> {
    let mut messages = Vec::new();
    loop {
        match client.commands.try_recv() {
            Ok(RunCommand::InsertMessages(batch) | RunCommand::BreakMessages(batch)) => {
                messages.push(batch);
            }
            Ok(RunCommand::Cancel) => return Err(RunOutcome::Cancelled),
            Ok(RunCommand::ToolResult(_)) => {}
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => return Ok(messages),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                return Err(client_failure())
            }
        }
    }
}
