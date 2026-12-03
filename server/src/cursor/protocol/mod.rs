//! Re-exports the frozen wire contract from `cursor-wire`.
//!
//! The implementation lives in `crates/cursor-wire`; this module is the
//! server-facing name for it. Runtime conversions that need server types stay
//! in `cursor::events`.

pub use crate::cursor::events;
pub use cursor_wire::{connect, json_stream, proto, routes};
