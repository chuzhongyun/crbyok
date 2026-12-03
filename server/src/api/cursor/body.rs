//! Reads request bodies with an explicit decompressed-size bound.
//!
//! `DefaultBodyLimit` only guards extractors that consult it; these handlers
//! buffer the body themselves, and the decompression layer sits above them.
//! Passing the bound to `to_bytes` therefore enforces it on the decompressed
//! bytes, which is the size that actually occupies memory.

use axum::body::{to_bytes, Body, Bytes};

use crate::{Error, Result};

/// Post-decompression ceiling for one Bidi append.
///
/// The append carries exactly one `AgentClientMessage`; the largest real shapes
/// are Cursor replaying conversation state and client tool results. Until
/// `support/bodysize` has a real traffic sample to set the cap from, this is a
/// deliberately generous bound that still stops a decompression bomb.
pub(crate) const BIDI_APPEND_LIMIT: usize = 64 * 1024 * 1024;
/// The RunSSE request only carries a `BidiRequestId`.
pub(crate) const RUN_SSE_LIMIT: usize = 64 * 1024;
/// Every other local Cursor route carries a small JSON/protobuf request.
pub(crate) const UNARY_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) async fn read(body: Body, limit: usize) -> Result<Bytes> {
    to_bytes(body, limit).await.map_err(|error| {
        let message = error.to_string();
        if message.contains("length limit exceeded") {
            Error::PayloadTooLarge(limit)
        } else {
            Error::Protocol(format!("cannot read request body: {message}"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bodies_at_the_limit_are_read_whole() {
        let bytes = read(Body::from(vec![7_u8; 128]), 128).await.unwrap();

        assert_eq!(bytes.len(), 128);
        assert!(bytes.iter().all(|byte| *byte == 7));
    }

    #[tokio::test]
    async fn bodies_over_the_limit_are_rejected() {
        let error = read(Body::from(vec![0_u8; 129]), 128).await.unwrap_err();

        assert!(matches!(error, Error::PayloadTooLarge(128)));
    }
}
