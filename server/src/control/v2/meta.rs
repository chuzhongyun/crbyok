//! Identity of this backend process and the contract it speaks.
use axum::{extract::State, Json};
use control_api as api;

use crate::control::ControlService;

pub(super) async fn get(State(service): State<ControlService>) -> Json<api::Meta> {
    Json(api::Meta::new(
        service.app_version(),
        crate::config::STORAGE_LAYOUT_VERSION,
        service.backend_instance_id(),
    ))
}
