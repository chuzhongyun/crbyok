//! Wires the Cursor-facing API routes.

pub mod bidi;
pub(crate) mod body;
mod handlers;
pub mod proxy;
mod run_sse;

pub use handlers::router;
