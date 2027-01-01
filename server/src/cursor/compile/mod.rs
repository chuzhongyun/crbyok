//! Compiles Cursor requests and actions into provider-independent Run inputs.

mod action;
mod break_messages;
mod context;
mod images;
mod insert_messages;
mod model;
mod run;

pub use action::*;
pub(crate) use break_messages::{
    compile_background_completion, compile_injection, compile_user_message_action, RuntimeAction,
};
pub(crate) use model::selected_model_id;
pub(crate) use run::synthesize_message_id;
pub use run::*;
