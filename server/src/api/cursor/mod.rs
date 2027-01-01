//! Wires the Cursor-facing API routes.

pub mod agent_review;
pub mod auto_review;
pub mod bidi;
pub(crate) mod body;
mod handlers;
pub mod proxy;
pub(crate) mod run;
mod run_poll;
mod run_sse;

pub use handlers::router;
