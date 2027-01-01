//! Owns request-ID-scoped upstream ordering and downstream transport.

mod handle;
mod inbox;
mod lifecycle;
mod output;
mod registry;

pub use handle::*;
pub use inbox::*;
pub(crate) use lifecycle::*;
pub use output::*;
pub use registry::*;

/// Correlate stages within this server process without emitting the request ID.
/// The diagnostics exporter renumbers these keys separately for each report.
impl crate::cursor::diagnostics::Recorder {
    pub(crate) fn inference_event(&self, stage: &'static str, request_id: &str) {
        self.stage(request_id, stage);
        let flow = inference_flow(request_id);
        tracing::info!(%stage, flow, "Cursor inference stage");
    }
}

pub(crate) fn inference_flow(request_id: &str) -> u64 {
    use std::{
        hash::{BuildHasher, RandomState},
        sync::LazyLock,
    };
    static KEYS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    KEYS.hash_one(request_id)
}
