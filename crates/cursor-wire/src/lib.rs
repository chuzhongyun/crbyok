//! Frozen Cursor wire contract shared by the server and its tests.
//!
//! This crate contains only protocol material: generated protobuf bindings,
//! Connect framing, JSON string streaming, and the intercepted route list.
//! Runtime behavior stays in `crbyok-server`.

pub mod connect;
mod error;
pub mod json_stream;
pub mod proto;
pub mod routes;

pub use error::{Error, Result};
