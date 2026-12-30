//! Backend identity returned by `GET /meta`.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{schema_hash, CONTROL_PROTOCOL_VERSION};

/// What the frontend needs to decide whether its generated client and its
/// cached data belong to this backend instance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    /// Desktop product version.
    pub product_version: String,
    /// Version of this control contract.
    pub control_protocol_version: u32,
    /// Hash of the generated contract; must equal the client's build-time hash.
    pub schema_hash: String,
    /// Storage layout generation under the data root.
    pub storage_layout: u32,
    /// Random identifier recreated on every process start.
    pub backend_instance_id: String,
    /// "recovering" and "unavailable" expose only configuration reads.
    pub history_state: String,
}

impl Meta {
    pub fn new(
        product_version: impl Into<String>,
        storage_layout: u32,
        backend_instance_id: impl Into<String>,
    ) -> Self {
        Self {
            product_version: product_version.into(),
            control_protocol_version: CONTROL_PROTOCOL_VERSION,
            schema_hash: schema_hash().to_owned(),
            storage_layout,
            backend_instance_id: backend_instance_id.into(),
            history_state: "ready".into(),
        }
    }
}
