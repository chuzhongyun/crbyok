//! Defines Run commands and their explicit delivery results.

use tokio::sync::oneshot;

use crate::model::{CanonicalMessage, ToolResult};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandResult {
    Applied,
    Duplicate,
    RunClosing,
    RunEnded,
    StaleTarget,
}

#[derive(Debug)]
pub struct MessageBatch {
    pub event_id: String,
    pub messages: Vec<CanonicalMessage>,
    pub result: oneshot::Sender<CommandResult>,
}

#[derive(Debug)]
pub enum RunCommand {
    ToolResult(ToolResult),
    InsertMessages(MessageBatch),
    BreakMessages(MessageBatch),
    Cancel,
}
