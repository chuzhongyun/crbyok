//! Exposes provider-independent domain data types.
//!
//! The pure Conversation/Run/Message/Tool domain lives in `run-core`; this
//! module re-exports it and adds the server-only configuration and
//! observability records.

mod configuration;
mod observability;

pub use configuration::*;
pub use observability::*;
pub use run_core::*;
