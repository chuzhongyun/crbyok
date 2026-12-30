//! Converts between canonical Messages and Cursor checkpoint message data.

mod decode;
mod encode;
mod image;

pub use decode::{decode, decode_pending};
pub use encode::{stable_messages, staged_final, staged_tool_round};

const REPLAY_ENVELOPE_PREFIX: &str = "crbyok:v1:";

#[cfg(test)]
mod tests;
