//! Executes one logical round of Tool calls and results.
use std::collections::HashSet;

use tokio_util::sync::CancellationToken;

use crate::{
    model::{PreparedRun, ToolCall, ToolResult, ToolRoundAssistant, ToolRoundId},
    storage::Store,
};

use super::{
    history::HistorySnapshot, CommitBarrier, CommitCause, MessageBatch, MessagesCommitted,
    RunCommand, RunEvent, RunFailure, RunOutcome, RunPort,
};

pub(super) struct ToolRound {
    pub id: ToolRoundId,
    pub assistant: ToolRoundAssistant,
    pub calls: Vec<ToolCall>,
    pub recovered_started_at_ms: Option<u64>,
}

pub(super) async fn execute(
    store: &Store,
    prepared: &PreparedRun,
    client: &mut RunPort,
    cancellation: &CancellationToken,
    history: &mut HistorySnapshot,
    round: ToolRound,
    insertions: Vec<MessageBatch>,
) -> std::result::Result<(), RunOutcome> {
    let ToolRound {
        id: round_id,
        assistant,
        calls,
        recovered_started_at_ms,
    } = round;
    store
        .create_tool_round(
            &round_id,
            &prepared.run_id,
            history.checkpoint(),
            &assistant,
            &calls,
            recovered_started_at_ms,
        )
        .await
        .map_err(failed)?;
    tracing::info!(
        round_id = %round_id,
        checkpoint_id = history.checkpoint().0,
        calls = calls.len(),
        "tool round started"
    );
    send(
        client,
        RunEvent::MessagesCommitted(MessagesCommitted {
            checkpoint_id: history.checkpoint(),
            tool_round_version: 0,
            cause: CommitCause::ToolRoundStarted(round_id.clone()),
            barrier: CommitBarrier::None,
        }),
    )
    .await?;
    send(
        client,
        RunEvent::ExecuteToolRound {
            round_id: round_id.clone(),
            calls: calls.clone(),
        },
    )
    .await?;

    let mut remaining = calls.len();
    let mut completed_call_ids = HashSet::new();
    let mut pending_insertions = insertions;
    while remaining > 0 {
        let command = tokio::select! {
            _ = cancellation.cancelled() => {
                settle_cancelled_calls(
                    store,
                    prepared,
                    history,
                    &round_id,
                    &calls,
                    &completed_call_ids,
                )
                .await;
                return Err(RunOutcome::Cancelled);
            }
            command = client.commands.recv() => command,
        };
        match command {
            Some(RunCommand::ToolResult(result)) => {
                let call_id = result.call_id.clone();
                if completed_call_ids.contains(&call_id) {
                    continue;
                }
                let committed = store
                    .commit_tool_result(
                        &prepared.conversation_id,
                        &prepared.run_id,
                        &round_id,
                        &result,
                    )
                    .await
                    .map_err(failed)?;
                history
                    .append(committed.checkpoint_id, &committed.messages)
                    .map_err(failed)?;
                completed_call_ids.insert(call_id.clone());
                tracing::info!(
                    round_id = %round_id,
                    call_id,
                    checkpoint_id = committed.checkpoint_id.0,
                    tool_round_version = committed.tool_round_version,
                    completion_seq = committed.completion_seq,
                    settled = committed.settled,
                    "tool result committed"
                );
                remaining -= 1;
                let (barrier, ready) = if committed.settled {
                    let (barrier, ready) = CommitBarrier::before_continue();
                    (barrier, Some(ready))
                } else {
                    (CommitBarrier::None, None)
                };
                send(
                    client,
                    RunEvent::MessagesCommitted(MessagesCommitted {
                        checkpoint_id: committed.checkpoint_id,
                        tool_round_version: committed.tool_round_version,
                        cause: CommitCause::ToolResult {
                            call_id,
                            interrupted: false,
                        },
                        barrier,
                    }),
                )
                .await?;
                if let Some(ready) = ready {
                    super::engine::wait_for_state_ready(ready, cancellation).await?;
                }
            }
            Some(RunCommand::BreakMessages(messages)) => {
                for call in calls
                    .iter()
                    .filter(|call| !completed_call_ids.contains(&call.call_id))
                {
                    let result = ToolResult {
                        call_id: call.call_id.clone(),
                        content: "Tool execution was interrupted by a newer user message.".into(),
                        is_error: true,
                        image: None,
                    };
                    let committed = store
                        .commit_tool_result(
                            &prepared.conversation_id,
                            &prepared.run_id,
                            &round_id,
                            &result,
                        )
                        .await
                        .map_err(failed)?;
                    history
                        .append(committed.checkpoint_id, &committed.messages)
                        .map_err(failed)?;
                    let (barrier, ready) = if committed.settled {
                        let (barrier, ready) = CommitBarrier::before_continue();
                        (barrier, Some(ready))
                    } else {
                        (CommitBarrier::None, None)
                    };
                    send(
                        client,
                        RunEvent::MessagesCommitted(MessagesCommitted {
                            checkpoint_id: committed.checkpoint_id,
                            tool_round_version: committed.tool_round_version,
                            cause: CommitCause::ToolResult {
                                call_id: call.call_id.clone(),
                                interrupted: true,
                            },
                            barrier,
                        }),
                    )
                    .await?;
                    if let Some(ready) = ready {
                        super::engine::wait_for_state_ready(ready, cancellation).await?;
                    }
                }
                super::messages::append_batches(
                    store,
                    prepared,
                    client,
                    cancellation,
                    history,
                    pending_insertions,
                )
                .await?;
                super::messages::append_batches(
                    store,
                    prepared,
                    client,
                    cancellation,
                    history,
                    vec![messages],
                )
                .await?;
                return Ok(());
            }
            Some(RunCommand::InsertMessages(insertion)) => pending_insertions.push(insertion),
            Some(RunCommand::Cancel) => {
                settle_cancelled_calls(
                    store,
                    prepared,
                    history,
                    &round_id,
                    &calls,
                    &completed_call_ids,
                )
                .await;
                return Err(RunOutcome::Cancelled);
            }
            None => return Err(client_failure()),
        }
    }
    super::messages::append_batches(
        store,
        prepared,
        client,
        cancellation,
        history,
        pending_insertions,
    )
    .await?;
    Ok(())
}

async fn send(client: &RunPort, event: RunEvent) -> std::result::Result<(), RunOutcome> {
    client
        .events
        .send(event)
        .await
        .map_err(|_| client_failure())
}

fn failed(error: crate::Error) -> RunOutcome {
    RunOutcome::Failed(error.into())
}

fn client_failure() -> RunOutcome {
    RunOutcome::Failed(RunFailure::Client("client event channel closed".into()))
}

/// Settles any unfinished tool calls with a synthetic cancelled result in the
/// store so conversation history never retains an unmatched `tool_use` after a
/// cancel. Intentionally skips emitting `MessagesCommitted` because the run is
/// terminating immediately with `RunOutcome::Cancelled`.
async fn settle_cancelled_calls(
    store: &Store,
    prepared: &PreparedRun,
    history: &mut HistorySnapshot,
    round_id: &ToolRoundId,
    calls: &[ToolCall],
    completed_call_ids: &HashSet<String>,
) {
    for call in calls
        .iter()
        .filter(|call| !completed_call_ids.contains(&call.call_id))
    {
        let result = ToolResult {
            call_id: call.call_id.clone(),
            content: "Tool execution was cancelled.".into(),
            is_error: true,
            image: None,
        };
        let Ok(committed) = store
            .commit_tool_result(
                &prepared.conversation_id,
                &prepared.run_id,
                round_id,
                &result,
            )
            .await
        else {
            continue;
        };
        let _ = history.append(committed.checkpoint_id, &committed.messages);
    }
}
