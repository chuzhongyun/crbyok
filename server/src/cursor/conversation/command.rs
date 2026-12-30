//! Defines commands accepted by a Conversation runtime.

use crate::{cursor::protocol::proto::agent::v1 as pb, Error};

#[derive(Debug)]
pub enum RunFinish {
    TurnCompleted {
        background_pending: bool,
        conversation_state: Box<pb::ConversationStateStructure>,
        final_text: String,
    },
    Transport(TransportFinish),
}

#[derive(Debug)]
pub enum TransportFinish {
    Success,
    Failed(Error),
    Cancelled,
}

#[derive(Debug)]
pub enum TransportCommand {
    Append {
        http_version: Option<&'static str>,
        seqno: i64,
        message: Box<pb::AgentClientMessage>,
    },
    RunFinished {
        generation: u64,
        finish: RunFinish,
    },
    BackgroundCompletion {
        action: pb::BackgroundTaskCompletionAction,
    },
    BackgroundCompletionDelivered {
        generation: u64,
        delivery: u64,
        accepted: bool,
    },
    InputClosed,
    Disconnect,
}
