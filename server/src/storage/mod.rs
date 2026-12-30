//! Exposes the local persistence interface.
mod call_groups;
mod cas;
mod checkpoints;
mod conversations;
mod cursor_traces;
mod diskspace;
mod export;
mod input_anchors;
mod integrity;
mod jobs;
mod leases;
mod llm_calls;
mod maintenance;
mod messages;
mod migrations;
mod model_display;
mod models;
mod overview;
mod prune;
mod remote_devices;
mod remote_web;
mod routing_groups;
pub use remote_web::WebBinding;
mod reserve;
mod reset;
mod retention;
mod runs;
mod settings;
mod sidebar_clients;
mod sqlite;
mod tool_rounds;
mod usage;
mod writer;

pub use cas::*;
pub(crate) use cursor_traces::BufferedCursorTraceChunk;
pub(crate) use diskspace::{available_bytes, total_bytes};
pub use export::{
    validate_archive_entry_path, ArchiveImportReport, ArchiveManifest, ArchiveManifestFile,
    PluginModelStateRecord, PORTABLE_ARCHIVE_FORMAT_VERSION,
};
pub use jobs::{IntegrityReport, StorageAuditEvent, StorageJob, StorageJobKind, StorageJobStatus};
pub use leases::*;
pub use llm_calls::CallPageQuery;
pub(crate) use llm_calls::{BufferedLlmChunk, ContextUsageAnchor};
pub use maintenance::{MaintenanceStatus, VacuumSkip};
pub use prune::{PruneDisposition, PruneMode, PruneOutcome};
pub use remote_devices::{
    RemoteControlSettings, RemoteDeviceRecord, RemoteNotifyProvider, RemoteNotifySettings,
    RemoteNotifySettingsInput, RemoteRelayMode,
};
pub use reset::request_runtime_reset;
pub use retention::{suggested_limit_bytes, ClearLogsReport, QuotaStatus, RetentionReport};
pub use runs::*;
pub use settings::*;
pub(crate) use sqlite::now_ms;
pub use sqlite::Store;
pub use tool_rounds::*;
pub use usage::*;
