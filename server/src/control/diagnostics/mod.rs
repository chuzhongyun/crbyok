//! Exports an allowlisted state summary and bounded, aggressively redacted startup log events.
mod crash_reports;
mod cursor;
mod logs;
mod preview;
mod redact;
#[cfg(test)]
mod tests;
mod upload;
use axum::{body::Body, extract::State, http::header, response::Response};
use control_api::DiagnosticFile;
use logs::collect_logs;
pub(super) use preview::Snapshots;
use redact::SecretRedactor;
use serde::Serialize;
use std::{
    io::{Cursor, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
pub(crate) use upload::Failure;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::{
    local_app::{
        CaState, CursorCompatibility, CursorHarnessStatus, IntegrationState, MoltenRelayState,
    },
    model::ModelConfig,
    plugin::{
        PluginDescriptor, PluginKind, PluginRuntimeState, PluginRuntimeStatus, PluginSourceKind,
    },
    storage::ProxySettingsSecret,
    Error, Result,
};

use super::ControlService;

const MAX_LOG_BYTES: usize = 512 * 1024;
const REDACTED: &str = "[REDACTED]";

async fn sources(
    service: &ControlService,
) -> Result<(DiagnosticsSummary, SecretRedactor, std::path::PathBuf)> {
    // Fail closed before reading any logs if the actual saved credentials cannot be loaded.
    let (models, model_keys, external_key, proxy, status) = tokio::try_join!(
        service.models(),
        service.store().model_api_keys(),
        service.store().external_api_key(),
        service.store().proxy_settings_secret(),
        service.cursor_harness().snapshot(),
    )
    .map_err(|_| {
        Error::Store("diagnostics could not load the state required for safe redaction".into())
    })?;
    let redactor = SecretRedactor::from_configuration(&models, &model_keys, &external_key, &proxy);
    let plugin_runtime = service.plugin_runtime_status();
    let plugins = service.plugin_registry().plugins().await;
    let mut summary = DiagnosticsSummary::new(
        service.app_version(),
        status,
        &plugin_runtime,
        &plugins,
        &redactor,
    );
    // startup.rs places only the daily crbyok.<date>.log files here.
    let log_directory = crate::config::managed_data_dir()
        .map_err(|_| Error::Store("diagnostics log directory is unavailable".into()))?
        .join("logs");

    #[cfg(windows)]
    if let Some(port) = service.cursor_harness().proxy_port().await {
        let sample = crate::local_app::proxy_sample(port).await;
        if service.cursor_harness().proxy_port().await == Some(port) {
            summary.cursor.cursor_proxy_connection = Some(sample);
        }
    }
    summary.mode = Some(service.store().run_mode());
    summary.codex = service
        .store()
        .codex_harness_settings()
        .await
        .ok()
        .map(|s| s.enabled);
    summary.claude_code = service
        .store()
        .claude_code_harness_settings()
        .await
        .ok()
        .map(|s| s.enabled);
    Ok((summary, redactor, log_directory))
}

/// Fetch with the normal control-token header, then download the returned blob in the frontend.
/// This endpoint performs no network probes. Only allowlisted state and sanitized log events enter the ZIP.
pub async fn download(State(service): State<ControlService>) -> Result<Response> {
    let (summary, redactor, log_directory) = sources(&service).await?;
    let report = service.capture.report();
    let archive = tokio::task::spawn_blocking(move || {
        build_archive(
            summary,
            &log_directory,
            &redactor,
            &[],
            &report,
            Destination::Local,
        )
    })
    .await
    .map_err(|_| Error::Store("diagnostics export task failed".into()))??;
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"crbyok-diagnostics.zip\"",
        )
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff")
        .body(Body::from(archive.zip))
        .expect("static diagnostics response"))
}

#[derive(Serialize)]
struct DiagnosticsSummary {
    mode: Option<crate::config::RunMode>,
    codex: Option<bool>,
    claude_code: Option<bool>,
    format_version: u32,
    generated_at_ms: u64,
    app_version: String,
    server_version: &'static str,
    platform: &'static str,
    architecture: &'static str,
    network_probes_run: bool,
    #[serde(skip)]
    cursor: cursor::Environment,
    harness: SafeHarnessSummary,
    plugins: SafePluginSummary,
    logs: LogSummary,
}

#[derive(Serialize)]
struct SafePluginSummary {
    runtime_state: PluginRuntimeState,
    runtime_version: Option<String>,
    installed_plugins: usize,
    load_errors: usize,
    configured_providers: usize,
    configured_models: usize,
    enabled_models: usize,
    plugins: Vec<SafePluginItem>,
}

#[derive(Serialize)]
struct SafePluginItem {
    id: String,
    version: String,
    source: PluginSourceKind,
    kind: PluginKind,
    has_load_error: bool,
    configured_providers: usize,
    total_models: usize,
    enabled_models: usize,
}

#[derive(Serialize)]
struct SafeHarnessSummary {
    ca: CaState,
    cursor_version: Option<String>,
    compatibility: CursorCompatibility,
    configured_models: usize,
    enabled_models: usize,
    integration: IntegrationState,
    settings_applied: bool,
    molten_relay_enabled: bool,
    molten_relay_configured: bool,
    molten_relay_state: MoltenRelayState,
    proxy_running: bool,
}

#[derive(Default, Serialize)]
struct LogSummary {
    available: bool,
    files_read: usize,
    raw_bytes_read: usize,
    exported_bytes: usize,
    omitted_lines: usize,
    max_bytes: usize,
    /// Even detailed tracing can contain conversation text inside error fields.
    free_form_details_included: bool,
}

impl DiagnosticsSummary {
    fn new(
        app_version: &str,
        status: CursorHarnessStatus,
        plugin_runtime: &PluginRuntimeStatus,
        plugins: &[PluginDescriptor],
        redactor: &SecretRedactor,
    ) -> Self {
        let mut load_errors = 0usize;
        let mut configured_providers = 0usize;
        let mut configured_models = 0usize;
        let mut enabled_models = 0usize;
        let plugin_items = plugins
            .iter()
            .map(|plugin| {
                let has_load_error = plugin.load_error.is_some();
                if has_load_error {
                    load_errors += 1;
                }
                let item_configured_providers =
                    plugin.providers.iter().filter(|p| p.configured).count();
                let item_total_models: usize = plugin
                    .providers
                    .iter()
                    .filter(|p| p.configured)
                    .map(|p| p.models.len())
                    .sum();
                let item_enabled_models: usize = if plugin.enabled {
                    plugin
                        .providers
                        .iter()
                        .filter(|p| p.configured)
                        .map(|p| p.models.iter().filter(|m| m.enabled).count())
                        .sum()
                } else {
                    0
                };
                configured_providers += item_configured_providers;
                configured_models += item_total_models;
                enabled_models += item_enabled_models;
                SafePluginItem {
                    id: safe_identifier(&plugin.id, redactor),
                    version: safe_version(&plugin.version, redactor),
                    source: plugin.source,
                    kind: plugin.kind,
                    has_load_error,
                    configured_providers: item_configured_providers,
                    total_models: item_total_models,
                    enabled_models: item_enabled_models,
                }
            })
            .collect();
        let runtime_version = (!plugin_runtime.version.is_empty())
            .then(|| safe_version(&plugin_runtime.version, redactor));
        Self {
            format_version: 1,
            mode: None,
            codex: None,
            claude_code: None,
            generated_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64,
            app_version: safe_version(app_version, redactor),
            server_version: env!("CARGO_PKG_VERSION"),
            platform: std::env::consts::OS,
            architecture: std::env::consts::ARCH,
            network_probes_run: false,
            // Do not serialize CursorHarnessStatus wholesale: it includes paths and commands.
            cursor: cursor::Environment::new(&status),
            harness: SafeHarnessSummary {
                ca: status.ca,
                cursor_version: status
                    .cursor_version
                    .as_deref()
                    .map(|version| safe_version(version, redactor)),
                compatibility: status.compatibility,
                configured_models: status.configured_models,
                enabled_models: status.enabled_models,
                integration: status.integration,
                settings_applied: status.settings_applied,
                molten_relay_enabled: status.molten_relay_enabled,
                molten_relay_configured: status.molten_relay_configured,
                molten_relay_state: status.molten_relay_state,
                proxy_running: status.proxy_url.is_some(),
            },
            plugins: SafePluginSummary {
                runtime_state: plugin_runtime.state.clone(),
                runtime_version,
                installed_plugins: plugins.len(),
                load_errors,
                configured_providers,
                configured_models,
                enabled_models,
                plugins: plugin_items,
            },
            logs: LogSummary {
                max_bytes: MAX_LOG_BYTES,
                ..LogSummary::default()
            },
        }
    }
}

fn safe_identifier(value: &str, redactor: &SecretRedactor) -> String {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
    {
        return "[OMITTED]".into();
    }
    redactor.redact(value)
}

fn safe_version(value: &str, redactor: &SecretRedactor) -> String {
    if value.is_empty()
        || value.len() > 96
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-+".contains(&byte))
    {
        return "[OMITTED]".into();
    }
    redactor.redact(value)
}

struct Archive {
    zip: Vec<u8>,
    files: Vec<DiagnosticFile>,
    source_log_count: usize,
    event_count: usize,
}

#[derive(PartialEq, Eq)]
enum Destination {
    Local,
    Upload,
}

fn build_archive(
    mut summary: DiagnosticsSummary,
    log_directory: &Path,
    redactor: &SecretRedactor,
    crashes: &[Vec<u8>],
    report: &crate::cursor::diagnostics::Report,
    destination: Destination,
) -> Result<Archive> {
    let (mut logs, mut log_summary) = collect_logs(log_directory, redactor);
    if let Some((start, end)) = report.range {
        logs = logs
            .lines()
            .filter(|line| {
                line.split_once(' ')
                    .and_then(|(stamp, _)| chrono::DateTime::parse_from_rfc3339(stamp).ok())
                    .is_some_and(|dt| (start..=end).contains(&dt.timestamp_millis()))
            })
            .map(|line| format!("{line}\n"))
            .collect();
    }
    let cursor = &summary.cursor;
    if destination == Destination::Upload {
        summary.plugins.plugins.clear();
        logs = cursor::upload_log(cursor, report, &logs)?;
    }
    log_summary.exported_bytes = logs.len();
    let source_log_count = log_summary.files_read;
    summary.logs = log_summary;
    let summary = serde_json::to_vec_pretty(&summary)
        .map_err(|_| Error::Store("diagnostics summary could not be encoded".into()))?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o600);

    if summary.len() > 256 * 1024 {
        return Err(Error::PayloadTooLarge(256 * 1024));
    }
    let mut files = Vec::new();
    let mut append = |name: String, bytes: &[u8]| -> Result<()> {
        files.push(DiagnosticFile {
            name: name.clone(),
            bytes: bytes.len(),
        });
        zip.start_file(name, options)
            .map_err(|_| Error::Store("diagnostics archive could not be created".into()))?;
        zip.write_all(bytes)
            .map_err(|_| Error::Store("diagnostics archive could not be written".into()))?;

        Ok(())
    };
    append("summary.json".into(), &summary)?;
    append("logs/redacted.log".into(), logs.as_bytes())?;
    if destination == Destination::Local {
        append("cursor.json".into(), &serde_json::to_vec_pretty(cursor)?)?;
        append(
            "inference.json".into(),
            &serde_json::to_vec_pretty(&report.events)?,
        )?;
        append(
            "findings.json".into(),
            &serde_json::to_vec_pretty(&report.capture)?,
        )?;
    }
    for (index, crash) in crashes.iter().enumerate() {
        append(format!("crashes/{:02}.json", index + 1), crash)?;
    }
    let zip = zip
        .finish()
        .map_err(|_| Error::Store("diagnostics archive could not be completed".into()))?
        .into_inner();
    if zip.len() > 10 * 1024 * 1024 {
        return Err(Error::PayloadTooLarge(10 * 1024 * 1024));
    }
    Ok(Archive {
        zip,
        files,
        source_log_count,
        event_count: logs
            .lines()
            .filter(|l| !l.contains("[message omitted]"))
            .count(),
    })
}
