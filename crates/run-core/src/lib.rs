//! Pure Conversation, Run, Message, and Tool state.
//!
//! This crate holds the provider-independent domain and the reducers that
//! project it into provider input. It deliberately has no database, HTTP,
//! filesystem, Axum, or Prost dependency; `crbyok-server` owns the effects.

pub mod checkpoint;
pub mod conversation;
pub mod history;
pub mod inference;
pub mod message;
pub mod model;
pub mod projection;
pub mod run;
pub mod token_count;
pub mod tool;
pub mod tool_result_replay;

pub use checkpoint::*;
pub use conversation::*;
pub use history::*;
pub use inference::*;
pub use message::*;
pub use model::*;
pub use projection::*;
pub use run::*;
pub use token_count::*;
pub use tool::*;
pub use tool_result_replay::*;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Protocol(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
