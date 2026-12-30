//! Tracks the embedded backend while it starts in the background.
//!
//! The window paints the packaged app origin before the backend is ready, so
//! the frontend asks this module where the backend is and waits for the ready
//! event instead of blocking the first paint in `setup`.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Emitted once the backend has bound its listener.
pub(crate) const BACKEND_READY_EVENT: &str = "byok://backend-ready";
/// Emitted when startup fails after the window already loaded.
pub(crate) const BACKEND_FAILED_EVENT: &str = "byok://backend-failed";

#[derive(Clone, Debug, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "status"
)]
pub(crate) enum BackendStatus {
    Starting,
    Ready {
        base_url: String,
        control_token: String,
    },
    Failed {
        message: String,
    },
}

/// Shared handle the startup task writes into and the frontend reads through
/// the `backend_status` command.
pub(crate) struct BackendTracker {
    status: Mutex<BackendStatus>,
    starting: AtomicBool,
}

impl BackendTracker {
    pub(crate) fn new() -> Self {
        Self {
            status: Mutex::new(BackendStatus::Starting),
            starting: AtomicBool::new(false),
        }
    }

    fn set(&self, status: BackendStatus) {
        *self.status.lock().expect("backend status lock poisoned") = status;
    }

    pub(crate) fn snapshot(&self) -> BackendStatus {
        self.status
            .lock()
            .expect("backend status lock poisoned")
            .clone()
    }

    /// Claims the single startup slot. A retry after a failure may claim it
    /// again; a start that is still running may not.
    pub(crate) fn begin_start(&self) -> bool {
        if self.starting.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.set(BackendStatus::Starting);
        true
    }

    /// Records a bound backend and tells every loaded window where it is.
    pub(crate) fn publish_ready(&self, app: &AppHandle, base_url: String, control_token: String) {
        let status = BackendStatus::Ready {
            base_url,
            control_token,
        };
        self.set(status.clone());
        let _ = app.emit(BACKEND_READY_EVENT, status);
    }

    /// Records a startup failure and frees the slot for a retry.
    pub(crate) fn publish_failed(&self, app: &AppHandle, message: String) {
        let status = BackendStatus::Failed { message };
        self.set(status.clone());
        self.starting.store(false, Ordering::Release);
        let _ = app.emit(BACKEND_FAILED_EVENT, status);
    }
}

#[tauri::command]
pub(crate) fn backend_status(
    runtime: tauri::State<'_, super::desktop::DesktopRuntime>,
) -> BackendStatus {
    runtime.backend.snapshot()
}

#[cfg(test)]
mod tests {
    use super::{BackendStatus, BackendTracker};

    #[test]
    fn concurrent_start_requests_claim_one_slot() {
        let backend = BackendTracker::new();
        std::thread::scope(|scope| {
            let attempts: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| backend.begin_start()))
                .collect();
            assert_eq!(
                attempts
                    .into_iter()
                    .filter_map(|attempt| attempt.join().ok())
                    .filter(|started| *started)
                    .count(),
                1
            );
        });
    }

    #[test]
    fn backend_status_serializes_camel_case_fields_matching_frontend() {
        let ready = serde_json::to_value(BackendStatus::Ready {
            base_url: "http://127.0.0.1:52690".into(),
            control_token: "tok-123".into(),
        })
        .unwrap();
        assert_eq!(ready["status"], "ready");
        assert_eq!(ready["baseUrl"], "http://127.0.0.1:52690");
        assert_eq!(ready["controlToken"], "tok-123");
        assert!(ready.get("base_url").is_none());
        assert!(ready.get("control_token").is_none());

        let starting = serde_json::to_value(BackendStatus::Starting).unwrap();
        assert_eq!(starting["status"], "starting");

        let failed = serde_json::to_value(BackendStatus::Failed {
            message: "boom".into(),
        })
        .unwrap();
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["message"], "boom");
    }
}
