//! Pure contract types for the v2 control API.
//!
//! This crate is the single source of truth for what the embedded backend
//! exposes to the desktop application. It contains no Axum, SQLx, filesystem,
//! or plugin dependencies: the server maps its domain types onto these
//! records, and `control-api-generate` emits the OpenAPI document and the
//! TypeScript client from the same definitions.

pub mod about;
pub mod calls;
pub mod diagnostics;
pub mod error;
pub mod harness;
pub mod manifest;
pub mod meta;
pub mod models;
pub mod openapi;
pub mod overview;
pub mod page;
pub mod plugins;
pub mod promotions;
pub mod providers;
pub mod remote;
pub mod routing_groups;
pub mod settings;
pub mod storage;
pub mod topics;
pub mod typescript;

pub use about::*;
pub use calls::*;
pub use diagnostics::*;
pub use error::*;
pub use harness::*;
pub use manifest::*;
pub use meta::*;
pub use models::*;
pub use overview::*;
pub use page::*;
pub use plugins::*;
pub use promotions::*;
pub use providers::*;
pub use remote::*;
pub use routing_groups::*;
pub use settings::*;
pub use storage::*;
pub use topics::*;

use std::sync::OnceLock;

use sha2::Digest;

/// Version of the control protocol carried over the local HTTP API.
///
/// It is independent of the product version and the storage layout version, so
/// an internal contract change never requires a database migration and vice
/// versa.
pub const CONTROL_PROTOCOL_VERSION: u32 = 2;

/// Prefix every v2 route lives under.
pub const CONTROL_API_V2_PREFIX: &str = "/__byok-api__/api/v2";

/// Header carrying the per-WebView session token.
pub const CONTROL_TOKEN_HEADER: &str = "x-byok-token";

/// Header carrying a revision for a mutation.
pub const IF_MATCH_HEADER: &str = "if-match";

/// Header carrying the changed revision or opaque cursor on a response.
pub const ETAG_HEADER: &str = "etag";

/// Maximum page size accepted by a keyset paginated endpoint.
pub const MAX_PAGE_SIZE: u32 = 200;

/// Default page size when the caller does not ask for one.
pub const DEFAULT_PAGE_SIZE: u32 = 50;

/// Canonical hash of every v2 schema and route.
///
/// The hash is derived from the generated OpenAPI document, so a contract
/// change that forgets to regenerate the client also changes the hash the
/// backend reports through `/meta`.
pub fn schema_hash() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        let document = openapi::document_body();
        let bytes = serde_json::to_vec(&document).expect("control API document serializes");
        hex::encode(sha2::Sha256::digest(bytes))
    })
}
