//! Defines the channel boundary between a Run and its adapter.

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::model::RunId;

use super::{RunCommand, RunEvent, RunHandle, RunPhaseControl};

pub struct RunPort {
    pub commands: mpsc::Receiver<RunCommand>,
    pub events: mpsc::Sender<RunEvent>,
    pub(crate) phase: RunPhaseControl,
    pub(crate) on_model_attempt: Option<Box<dyn Fn() + Send + Sync>>,
}

pub struct RunSession {
    pub events: mpsc::Receiver<RunEvent>,
}

/// How many Run commands may queue before a submitter waits.
///
/// The plan treats claim/checkpoint/tool-result/finalize as critical: they are
/// acknowledged and must never be dropped, so this channel is bounded and
/// senders wait instead of losing a command. The bound only has to absorb one
/// turn's fan-out — a tool round plus the insertions and the cancel — so it is
/// far above any real burst while still keeping a stalled Run from growing
/// memory without limit.
pub const RUN_COMMAND_CAPACITY: usize = 64;

pub fn channel(run_id: RunId, capacity: usize) -> (RunPort, RunSession, RunHandle) {
    let (commands_tx, commands_rx) = mpsc::channel(RUN_COMMAND_CAPACITY);
    let (events_tx, events_rx) = mpsc::channel(capacity);
    let phase = RunPhaseControl::new();
    let cancellation = CancellationToken::new();
    let handle = RunHandle::new(run_id, phase.clone(), commands_tx, cancellation.clone());
    (
        RunPort {
            on_model_attempt: None,
            commands: commands_rx,
            events: events_tx,
            phase,
        },
        RunSession { events: events_rx },
        handle,
    )
}
