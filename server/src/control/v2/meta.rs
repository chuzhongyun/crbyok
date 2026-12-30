//! Identity of this backend process and the contract it speaks.
use axum::{extract::State, Json};
use control_api as api;

use crate::control::ControlService;

pub(super) async fn get(State(service): State<ControlService>) -> Json<api::Meta> {
    let mut meta = api::Meta::new(
        service.app_version(),
        crate::config::STORAGE_LAYOUT_VERSION,
        service.backend_instance_id(),
    );
    if let Some(startup) = &service.startup {
        if startup.history_failed.is_cancelled() {
            meta.history_state = "unavailable".into();
        } else if startup.recovering() {
            meta.history_state = "recovering".into();
        } else if service.store().is_memory() {
            meta.history_state = "lite".into();
        }
    }
    Json(meta)
}
