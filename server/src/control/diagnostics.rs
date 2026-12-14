//! Exports an allowlisted state summary and bounded, aggressively redacted startup log events.
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{body::Body, extract::State, http::header, response::Response};
use base64::{engine::general_purpose::STANDARD, Engine};
use regex::Regex;
use serde::Serialize;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::{
    local_app::{CaState, CursorCompatibility, CursorHarnessStatus, IntegrationState},
    model::ModelConfig,
    plugin::{
        PluginDescriptor, PluginKind, PluginRuntimeState, PluginRuntimeStatus, PluginSourceKind,
    },
    storage::ProxySettingsSecret,
    Error, Result,
};

use super::ControlService;

const MAX_LOG_BYTES: usize = 512 * 1024;
const MAX_LOG_FILES: usize = 15;
const REDACTED: &str = "[REDACTED]";

/// Fetch with the normal control-token header, then download the returned blob in the frontend.
/// This endpoint performs no network probes. Only allowlisted state and sanitized log events enter the ZIP.
pub async fn download(State(service): State<ControlService>) -> Result<Response> {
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
    let summary = DiagnosticsSummary::new(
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
    let archive =
        tokio::task::spawn_blocking(move || build_archive(summary, &log_directory, &redactor))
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
        .body(Body::from(archive))
        .expect("static diagnostics response"))
}

#[derive(Serialize)]
struct DiagnosticsSummary {
    format_version: u32,
    generated_at_ms: u64,
    app_version: String,
    server_version: &'static str,
    platform: &'static str,
    architecture: &'static str,
    network_probes_run: bool,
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

struct SecretRedactor {
    /// Longest first so a shared prefix cannot leave a suffix of another loaded secret behind.
    secrets: Vec<String>,
}

impl SecretRedactor {
    fn from_configuration(
        models: &[ModelConfig],
        model_keys: &[String],
        external_key: &str,
        proxy: &ProxySettingsSecret,
    ) -> Self {
        let mut values = model_keys.to_vec();
        for model in models {
            // Include disabled headers as well: previous requests may already have logged them.
            if let Some(headers) = model.custom_headers.as_object() {
                for value in headers.values().filter_map(serde_json::Value::as_str) {
                    values.push(value.to_owned());
                    // Custom auth schemes can use any name, not only Bearer or Basic.
                    if let Some((_, token)) = value.split_once(char::is_whitespace) {
                        values.push(token.trim().to_owned());
                    }
                }
            }
            collect_url_secrets(&model.base_url, &mut values);
        }
        values.push(external_key.to_owned());
        values.push(proxy.password.clone());
        values.push(proxy.username.clone());
        if !proxy.password.is_empty() {
            values.push(format!("{}:{}", proxy.username, proxy.password));
        }
        collect_url_secrets(&proxy.address, &mut values);
        Self::new(values)
    }

    fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut secrets = BTreeSet::new();
        for value in values.into_iter().filter(|value| !value.is_empty()) {
            secrets.insert(value.clone());
            // Credentials can be rendered as JSON strings, percent escapes or Basic auth.
            if let Ok(quoted) = serde_json::to_string(&value) {
                secrets.insert(quoted[1..quoted.len() - 1].to_owned());
            }
            let encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
            secrets.insert(encoded.clone());
            secrets.insert(lowercase_percent_escapes(&encoded));
            secrets.insert(STANDARD.encode(value.as_bytes()));
        }
        let mut secrets: Vec<_> = secrets.into_iter().collect();
        secrets.sort_by_key(|value| std::cmp::Reverse(value.len()));
        Self { secrets }
    }

    fn redact(&self, value: &str) -> String {
        let mut value = value.to_owned();
        for secret in &self.secrets {
            value = value.replace(secret, REDACTED);
        }
        for (pattern, replacement) in redaction_patterns() {
            value = pattern.replace_all(&value, *replacement).into_owned();
        }
        value
    }
}

fn lowercase_percent_escapes(value: &str) -> String {
    // Preserve case in the secret itself while accepting either hexadecimal escape spelling.
    let mut output = value.as_bytes().to_vec();
    for index in 0..output.len().saturating_sub(2) {
        if output[index] == b'%' {
            output[index + 1].make_ascii_lowercase();
            output[index + 2].make_ascii_lowercase();
        }
    }
    String::from_utf8(output).expect("URL encoding is ASCII")
}

fn collect_url_secrets(value: &str, output: &mut Vec<String>) {
    let Ok(url) = url::Url::parse(value) else {
        return;
    };
    output.push(url.username().to_owned());
    if let Some(password) = url.password() {
        output.push(password.to_owned());
    }
    output.extend(url.query_pairs().map(|(_, value)| value.into_owned()));
}

fn redaction_patterns() -> &'static [(Regex, &'static str)] {
    static PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    PATTERNS.get_or_init(|| vec![
        (Regex::new(r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----").unwrap(), REDACTED),
        (Regex::new(r"(?i)((?:https?|socks5h?)://)[^/\s@]+@").unwrap(), "$1[REDACTED]@"),
        (Regex::new(r"(?i)\b(?:bearer|basic)\s+[a-z0-9._~+/=\-]+").unwrap(), REDACTED),
        // Custom provider headers and arbitrary API key names are not limited to x-api-key.
        (Regex::new(r#"(?i)(["']?[a-z0-9_.-]*(?:key|auth|token|password|passwd|secret|credential|cookie|session|signature)[a-z0-9_.-]*["']?\s*[:=]\s*)(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^,;\r\n}\]]+)"#).unwrap(), "$1[REDACTED]"),
        (Regex::new(r"\b(?:sk-[a-zA-Z0-9_-]{6,}|rk-[a-zA-Z0-9_-]{6,}|AIza[a-zA-Z0-9_-]{12,}|ghp_[a-zA-Z0-9]{12,}|github_pat_[a-zA-Z0-9_]{12,})").unwrap(), REDACTED),
    ])
}

fn build_archive(
    mut summary: DiagnosticsSummary,
    log_directory: &Path,
    redactor: &SecretRedactor,
) -> Result<Vec<u8>> {
    let (logs, log_summary) = collect_logs(log_directory, redactor);
    summary.logs = log_summary;
    let summary = serde_json::to_vec_pretty(&summary)
        .map_err(|_| Error::Store("diagnostics summary could not be encoded".into()))?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o600);
    for (name, bytes) in [
        ("summary.json", summary.as_slice()),
        ("logs/redacted.log", logs.as_bytes()),
    ] {
        zip.start_file(name, options)
            .map_err(|_| Error::Store("diagnostics archive could not be created".into()))?;
        zip.write_all(bytes)
            .map_err(|_| Error::Store("diagnostics archive could not be written".into()))?;
    }
    zip.finish()
        .map(|writer| writer.into_inner())
        .map_err(|_| Error::Store("diagnostics archive could not be completed".into()))
}

fn collect_logs(directory: &Path, redactor: &SecretRedactor) -> (String, LogSummary) {
    let mut summary = LogSummary {
        max_bytes: MAX_LOG_BYTES,
        ..LogSummary::default()
    };
    // Do not follow an alternate log directory or individual file symlink into unrelated data.
    if !fs::symlink_metadata(directory).is_ok_and(|metadata| metadata.file_type().is_dir()) {
        return (String::new(), summary);
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return (String::new(), summary);
    };
    summary.available = true;
    let mut files: Vec<_> = entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(is_startup_log_name)
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
        .collect();
    files.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    let mut remaining = MAX_LOG_BYTES;
    let mut logs = String::new();
    for entry in files.into_iter().take(MAX_LOG_FILES) {
        if remaining == 0 {
            break;
        }
        let Ok(mut file) = File::open(entry.path()) else {
            continue;
        };
        let Ok(metadata) = file.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let start = metadata.len().saturating_sub(remaining as u64);
        if file.seek(SeekFrom::Start(start)).is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        if file.take(remaining as u64).read_to_end(&mut bytes).is_err() {
            continue;
        }
        remaining -= bytes.len();
        summary.raw_bytes_read += bytes.len();
        summary.files_read += 1;
        let mut lines = bytes.split_inclusive(|byte| *byte == b'\n');
        // A tail fragment might start inside a credential or multiline payload. Never export it.
        if start > 0 {
            lines.next();
            summary.omitted_lines += 1;
        }
        for line in lines {
            if !line.ends_with(b"\n") {
                summary.omitted_lines += 1;
                continue;
            }
            let exported = std::str::from_utf8(line).ok().and_then(safe_log_event);
            match exported {
                Some(event) => logs.push_str(&event),
                None => summary.omitted_lines += 1,
            }
        }
    }
    let mut logs = redactor.redact(&logs);
    if logs.len() > MAX_LOG_BYTES {
        let mut boundary = MAX_LOG_BYTES;
        while !logs.is_char_boundary(boundary) {
            boundary -= 1;
        }
        logs.truncate(boundary);
    }
    summary.exported_bytes = logs.len();
    (logs, summary)
}

fn is_startup_log_name(name: &str) -> bool {
    static NAME: OnceLock<Regex> = OnceLock::new();
    NAME.get_or_init(|| Regex::new(r"^crbyok\.[0-9]{4}-[0-9]{2}-[0-9]{2}\.log$").unwrap())
        .is_match(name)
}

fn safe_log_event(line: &str) -> Option<String> {
    static LINE: OnceLock<Regex> = OnceLock::new();
    let captures = LINE
        .get_or_init(|| {
            Regex::new(concat!(
                r"^(?P<time>[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]{8,18}Z)\s+",
                r"(?P<level>TRACE|DEBUG|INFO|WARN|ERROR)\s+",
                r"(?P<target>(?:crbyok_server|crbyok_desktop)(?:::[A-Za-z_][A-Za-z0-9_]*)*):\s+",
                r"(?P<details>[^\r\n]*)\r?\n$"
            ))
            .unwrap()
        })
        .captures(line)?;
    if captures["target"].len() > 200 {
        return None;
    }
    // Validate and render the timestamp rather than copying arbitrary numeric text from a
    // forged continuation line into the archive as though it were a logging timestamp.
    let timestamp = chrono::DateTime::parse_from_rfc3339(&captures["time"])
        .ok()?
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    // Only compile-time messages are retained. Dynamic error strings can embed entire provider
    // responses, conversations, raw configurations or private keys, so they are always dropped.
    let details = &captures["details"];
    let matched_event = SAFE_EVENTS.iter().copied().find(|event| {
        details == *event
            || details
                .strip_prefix(*event)
                .is_some_and(|tail| tail.starts_with(' '))
    });
    let event = matched_event.unwrap_or("[message omitted]");
    let safe_fields = matched_event
        .and_then(|event| details.strip_prefix(event))
        .map(extract_safe_fields)
        .unwrap_or_default();
    // Use a fixed module prefix, too: a multiline payload may imitate a tracing line and put
    // arbitrary text in what looks like its target. Deeper module names are not exported.
    let target = SAFE_TARGETS
        .iter()
        .copied()
        .find(|target| {
            &captures["target"] == *target
                || captures["target"]
                    .strip_prefix(*target)
                    .is_some_and(|tail| tail.starts_with("::"))
        })
        .unwrap_or(if captures["target"].starts_with("crbyok_server") {
            "crbyok_server"
        } else {
            "crbyok_desktop"
        });
    if safe_fields.is_empty() {
        Some(format!(
            "{} {} {}: {} [fields omitted]\n",
            timestamp, &captures["level"], target, event
        ))
    } else {
        Some(format!(
            "{} {} {}: {} [{}; other fields omitted]\n",
            timestamp,
            &captures["level"],
            target,
            event,
            safe_fields.join(" ")
        ))
    }
}

fn extract_safe_fields(tail: &str) -> Vec<String> {
    let mut safe = Vec::new();
    let mut seen_status = false;
    let mut seen_kind = false;
    for token in tail.split_ascii_whitespace() {
        if !seen_status {
            if let Some(code) = token.strip_prefix("status=") {
                if is_valid_http_status_code(code) {
                    safe.push(format!("status={code}"));
                    seen_status = true;
                    continue;
                }
            }
        }
        if !seen_kind {
            if let Some(raw_kind) = token.strip_prefix("kind=") {
                let unquoted = raw_kind
                    .strip_prefix('"')
                    .and_then(|value| value.strip_suffix('"'))
                    .unwrap_or(raw_kind);
                if let Some(&kind) = SAFE_ERROR_KINDS
                    .iter()
                    .find(|&&candidate| candidate == unquoted)
                {
                    safe.push(format!("kind={kind}"));
                    seen_kind = true;
                    continue;
                }
            }
        }
        // Stop at the first non-whitelisted token so dynamic `error=` or other
        // free-form values can never smuggle forged `status=` / `kind=` tokens.
        break;
    }
    safe
}

fn is_valid_http_status_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    bytes.len() == 3
        && matches!(bytes[0], b'1'..=b'5')
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
}

const SAFE_ERROR_KINDS: &[&str] = &[
    "config",
    "protocol",
    "provider",
    "store",
    "cancelled",
    "run_not_found",
    "database",
    "migration",
    "migration_timeout",
    "http",
    "decode",
    "encode",
    "json",
    "payload_too_large",
    "io",
];

const SAFE_TARGETS: &[&str] = &[
    "crbyok_server::api",
    "crbyok_server::app",
    "crbyok_server::config",
    "crbyok_server::control",
    "crbyok_server::cursor",
    "crbyok_server::error",
    "crbyok_server::local_app",
    "crbyok_server::network",
    "crbyok_server::plugin",
    "crbyok_server::provider",
    "crbyok_server::run",
    "crbyok_server::search",
    "crbyok_server::store",
    "crbyok_desktop::desktop",
    "crbyok_desktop::startup",
    "crbyok_desktop::update",
];

const SAFE_EVENTS: &[&str] = &[
    "desktop starting",
    "desktop failed to start",
    "desktop server stopped unexpectedly",
    "desktop server shutdown failed",
    "desktop server task failed",
    "desktop server shutdown timed out",
    "open file limit configured",
    "cursor server listening",
    "request failed",
    "Cursor proxy stopped unexpectedly",
    "Cursor upstream request failed",
    "forwarded Cursor backend request",
    "configured service port unavailable; selecting a random port",
    "configured proxy port unavailable; selecting a random port",
    "failed to disable Cursor harness after server stop",
    "failed to disable Cursor harness during shutdown",
    "provider stream idle timeout",
    "provider stream error",
    "storage retention pass finished",
    "storage retention pass failed",
    "routing Cursor Run to BYOK provider",
    "routing Cursor Run to Cursor upstream",
    "ignoring incomplete Cursor subagent parent headers",
    "RunSSE route wait failed",
    "RunSSE route wait timed out",
    "failed to prepare Cursor Run",
    "Cursor session failed",
    "failed to build or publish Cursor checkpoint",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn configured_model() -> ModelConfig {
        ModelConfig {
            id: "model-id".into(),
            provider_id: "provider-id".into(),
            sort_order: 0,
            display_name: "private model name".into(),
            group_name: None,
            provider_icon: String::new(),
            visible_clients: control_api::HarnessClient::all(),
            model_type: crate::model::ModelType::OpenAi,
            base_url: "https://example.invalid/v1?credential=query-value-secret".into(),
            use_full_url: false,
            has_secret: true,
            tooltip_data: String::new(),
            model_id: "model".into(),
            reasoning_effort: None,
            openai_endpoint: crate::model::OPENAI_CHAT_ENDPOINT.into(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::json!({}),
            custom_headers_enabled: false,
            custom_headers: serde_json::json!({"x-company-auth": "Custom actual-header-secret", "x-session": "opaque-header-value"}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            context_window_tokens: None,
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: None,
            thinking_budget_tokens: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    fn redactor() -> SecretRedactor {
        SecretRedactor::from_configuration(
            &[configured_model()],
            &["nonstandard-model-credential".to_owned()],
            "nonstandard-external-credential",
            &ProxySettingsSecret {
                username: "proxy-user".into(),
                password: "pa:ss/word+\"雪".into(),
                address: "http://inline-user:inline-password@127.0.0.1:7890".into(),
                ..ProxySettingsSecret::default()
            },
        )
    }

    const TEST_CURSOR_VERSION: &str = "3.33.30";

    fn status() -> CursorHarnessStatus {
        CursorHarnessStatus {
            platform: std::env::consts::OS,
            ca: CaState::Ready,
            cursor_version: Some(TEST_CURSOR_VERSION.into()),
            compatibility: CursorCompatibility::InRange,
            compatibility_min_version: "3.27.0".into(),
            compatibility_max_version: "3.34.8".into(),
            configured_models: 2,
            enabled_models: 2,
            integration: IntegrationState::Enabled,
            settings_applied: true,
            auto_update_enabled: true,
            proxy_url: Some("http://must-not-export:password@127.0.0.1:1234".into()),
            ca_install_command: Some("sudo install /private/user/ca.crt".into()),
            cursor_running: None,
        }
    }

    #[test]
    fn redacts_every_loaded_secret_including_disabled_custom_headers_and_proxy_password() {
        let redactor = redactor();
        let secrets = [
            "nonstandard-model-credential",
            "Custom actual-header-secret",
            "actual-header-secret",
            "opaque-header-value",
            "nonstandard-external-credential",
            "pa:ss/word+\"雪",
            "query-value-secret",
            "inline-password",
        ];
        for secret in secrets {
            let redacted = redactor.redact(&format!("unlabelled value {secret} end"));
            assert!(
                !redacted.contains(secret),
                "loaded secret leaked: {redacted}"
            );
        }
        let basic = STANDARD.encode("proxy-user:pa:ss/word+\"雪");
        assert!(!redactor
            .redact(&format!("unlabelled {basic}"))
            .contains(&basic));
    }

    #[test]
    fn redacts_json_percent_encoded_and_overlapping_secret_variants() {
        let secret = "pa:ss/word+\"雪";
        let encoded: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
        let quoted = serde_json::to_string(secret).unwrap();
        let redactor = redactor();
        for value in [
            &encoded,
            &lowercase_percent_escapes(&encoded),
            &quoted[1..quoted.len() - 1].to_owned(),
        ] {
            assert!(!redactor.redact(value).contains(value));
        }
        let redactor = SecretRedactor::new([
            "overlapping-secret".into(),
            "overlapping-secret-with-suffix".into(),
        ]);
        assert_eq!(redactor.redact("overlapping-secret-with-suffix"), REDACTED);
    }

    #[test]
    fn redacts_unloaded_custom_key_patterns_auth_url_credentials_and_private_keys() {
        let redactor = SecretRedactor::new([]);
        let examples = [
            ("X-Custom-Vendor-Api-Key: not-a-standard-prefix", "not-a-standard-prefix"),
            ("x-company-auth='separate-custom-auth'", "separate-custom-auth"),
            (r#"{"my_private_key":"escaped-credential"}"#, "escaped-credential"),
            ("Authorization: Bearer independent-bearer-token", "independent-bearer-token"),
            ("Proxy-Authorization: Basic dXNlcjpwYXNzd29yZA==", "dXNlcjpwYXNzd29yZA=="),
            ("https://someone:hidden-password@example.invalid", "hidden-password"),
            ("key material -----BEGIN PRIVATE KEY-----\nsecret-material\n-----END PRIVATE KEY-----", "secret-material"),
            ("unlabelled sk-proj-unloadedApiCredential123", "sk-proj-unloadedApiCredential123"),
        ];
        for (line, secret) in examples {
            assert!(
                !redactor.redact(line).contains(secret),
                "pattern failed to redact {line}"
            );
        }
    }

    #[test]
    fn zip_only_contains_safe_summary_and_log_events_without_free_form_data() {
        let directory = tempfile::tempdir().unwrap();
        let logs = directory.path().join("logs");
        fs::create_dir(&logs).unwrap();
        fs::write(
            directory.path().join("settings-journal.json"),
            "private journal",
        )
        .unwrap();
        fs::write(directory.path().join("crbyok.db"), "private database").unwrap();
        fs::write(logs.join("raw-config.yaml"), "private config").unwrap();
        fs::write(logs.join("crbyok.2026-11-21.log"), concat!(
            "2026-11-21T10:20:30.123456Z INFO crbyok_desktop::desktop: desktop starting log_directory=/private/user\n",
            "2026-11-21T10:20:31.123456Z WARN crbyok_server::error: request failed error=nonstandard-model-credential conversation=private-conversation-payload\n",
            "multiline private payload or private key continuation\n",
            "2026-11-21T10:20:32.123456Z DEBUG crbyok_server::provider: dynamic-private-message payload=private-response\n",
        )).unwrap();
        let redactor = redactor();
        let runtime = PluginRuntimeStatus {
            state: PluginRuntimeState::Ready,
            version: "2.0.0".into(),
            target: None,
            phase: None,
            downloaded_bytes: 0,
            total_bytes: None,
            error: None,
        };
        let summary = DiagnosticsSummary::new("0.1.0", status(), &runtime, &[], &redactor);
        let archive = build_archive(summary, &logs, &redactor).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
        assert_eq!(zip.len(), 2);
        let mut exported_logs = String::new();
        zip.by_name("logs/redacted.log")
            .unwrap()
            .read_to_string(&mut exported_logs)
            .unwrap();
        assert!(exported_logs.contains("desktop starting"));
        assert!(exported_logs.contains("request failed"));
        assert!(exported_logs.contains("[message omitted]"));
        for private in [
            "nonstandard-model-credential",
            "/private/user",
            "private-conversation-payload",
            "private-response",
            "dynamic-private-message",
        ] {
            assert!(
                !exported_logs.contains(private),
                "log export leaked {private}"
            );
        }
        let mut summary_json = String::new();
        zip.by_name("summary.json")
            .unwrap()
            .read_to_string(&mut summary_json)
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&summary_json).unwrap();
        assert_eq!(value["network_probes_run"], false);
        assert_eq!(value["logs"]["free_form_details_included"], false);
        assert_eq!(value["harness"]["cursor_version"], TEST_CURSOR_VERSION);
        assert_eq!(value["logs"]["omitted_lines"], 1);
        for excluded in [
            "proxy_url",
            "ca_install_command",
            "must-not-export",
            "private model name",
            "api_key",
        ] {
            assert!(
                !summary_json.contains(excluded),
                "summary leaked {excluded}"
            );
        }
    }

    #[test]
    fn forged_tracing_targets_cannot_export_payload_text() {
        for target in [
            "crbyok_server::private_conversation_text",
            "crbyok_server::provider::private_conversation_text",
        ] {
            let event = safe_log_event(&format!(
                "2026-11-21T10:20:30.123456Z INFO {target}: request failed error=private_payload\n"
            ))
            .unwrap();
            assert!(!event.contains("private_conversation_text"));
            assert!(!event.contains("private_payload"));
        }
    }

    #[test]
    fn forged_numeric_timestamps_cannot_export_payload_values() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join("crbyok.2026-11-21.log"),
            concat!(
                "2026-11-21T123456789012345678Z INFO crbyok_server::provider: request failed\n",
                "2026-99-21T10:20:30.123456Z INFO crbyok_server::provider: request failed\n",
                "2026-11-21T10:20:30.123456Z INFO crbyok_server::app: cursor server listening\n",
            ),
        )
        .unwrap();
        let (logs, summary) = collect_logs(directory.path(), &SecretRedactor::new([]));
        assert!(!logs.contains("123456789012345678"));
        assert!(!logs.contains("2026-99-21"));
        assert!(logs.contains("2026-11-21T10:20:30.123456Z"));
        assert_eq!(summary.omitted_lines, 2);
    }

    #[test]
    fn log_budget_is_global_and_tail_fragments_are_omitted() {
        let directory = tempfile::tempdir().unwrap();
        let event = "2026-11-21T10:20:30.123456Z INFO crbyok_server::app: cursor server listening address=127.0.0.1:1234\n";
        fs::write(
            directory.path().join("crbyok.2026-11-20.log"),
            event.repeat(20_000),
        )
        .unwrap();
        fs::write(
            directory.path().join("crbyok.2026-11-21.log"),
            event.repeat(20_000),
        )
        .unwrap();
        let (logs, summary) = collect_logs(directory.path(), &SecretRedactor::new([]));
        assert_eq!(summary.files_read, 1);
        assert!(summary.raw_bytes_read <= MAX_LOG_BYTES);
        assert!(summary.exported_bytes <= MAX_LOG_BYTES);
        assert_eq!(summary.exported_bytes, logs.len());
        assert!(summary.omitted_lines > 0);
        assert!(!logs.contains("127.0.0.1"));
    }

    #[test]
    fn log_collection_skips_missing_dirs_unrelated_names_and_unterminated_lines() {
        let directory = tempfile::tempdir().unwrap();
        let redactor = SecretRedactor::new([]);
        assert!(
            !collect_logs(&directory.path().join("missing"), &redactor)
                .1
                .available
        );
        fs::write(
            directory.path().join("crbyok.settings.log"),
            "raw configuration",
        )
        .unwrap();
        fs::write(
            directory.path().join("crbyok.2026-11-21.log"),
            "2026-11-21T10:20:30.123456Z INFO crbyok_server::app: cursor server listening",
        )
        .unwrap();
        let (logs, summary) = collect_logs(directory.path(), &redactor);
        assert!(logs.is_empty());
        assert_eq!(summary.files_read, 1);
        assert_eq!(summary.omitted_lines, 1);
    }

    #[cfg(unix)]
    #[test]
    fn log_collection_does_not_follow_file_or_directory_symlinks() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let logs = directory.path().join("logs");
        fs::create_dir(&logs).unwrap();
        let private = directory.path().join("private");
        fs::write(&private, "never read this file").unwrap();
        symlink(&private, logs.join("crbyok.2026-11-21.log")).unwrap();
        let redactor = SecretRedactor::new([]);
        assert_eq!(collect_logs(&logs, &redactor).1.files_read, 0);
        let alias = directory.path().join("linked-logs");
        symlink(&logs, &alias).unwrap();
        assert!(!collect_logs(&alias, &redactor).1.available);
    }

    #[test]
    fn retains_whitelisted_status_and_kind_without_leaking_dynamic_error_text() {
        let request_failed = safe_log_event(
            "2026-12-14T10:20:31.123456Z  WARN crbyok_server::error: request failed status=400 kind=protocol error=sk-secret-key conversation=top-secret\n",
        )
        .unwrap();
        assert_eq!(
            request_failed,
            "2026-12-14T10:20:31.123456Z WARN crbyok_server::error: request failed [status=400 kind=protocol; other fields omitted]\n"
        );

        let prepare_failed = safe_log_event(
            "2026-12-14T10:20:32.123456Z ERROR crbyok_server::cursor::conversation::runtime::run_task: failed to prepare Cursor Run kind=protocol request_id=\"req-123\" error=private-prompt\n",
        )
        .unwrap();
        assert_eq!(
            prepare_failed,
            "2026-12-14T10:20:32.123456Z ERROR crbyok_server::cursor: failed to prepare Cursor Run [kind=protocol; other fields omitted]\n"
        );

        let forged = safe_log_event(
            "2026-12-14T10:20:33.123456Z  WARN crbyok_server::error: request failed error=fake status=400 kind=protocol secret=leak\n",
        )
        .unwrap();
        assert_eq!(
            forged,
            "2026-12-14T10:20:33.123456Z WARN crbyok_server::error: request failed [fields omitted]\n"
        );
        assert!(!forged.contains("status=400"));
        assert!(!forged.contains("kind=protocol"));
        assert!(!forged.contains("leak"));

        let unwhitelisted = safe_log_event(
            "2026-12-14T10:20:34.123456Z  WARN crbyok_server::error: unknown message status=400 kind=protocol\n",
        )
        .unwrap();
        assert_eq!(
            unwhitelisted,
            "2026-12-14T10:20:34.123456Z WARN crbyok_server::error: [message omitted] [fields omitted]\n"
        );
    }

    #[test]
    fn tracing_subscriber_formatted_error_event_round_trips_through_safe_log_event() {
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct BufferWriter(Arc<Mutex<Vec<u8>>>);

        struct BufferGuard(Arc<Mutex<Vec<u8>>>);

        impl std::io::Write for BufferGuard {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for BufferWriter {
            type Writer = BufferGuard;
            fn make_writer(&'a self) -> Self::Writer {
                BufferGuard(self.0.clone())
            }
        }

        let buffer = BufferWriter::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(buffer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let error = crate::Error::Protocol("sk-secret-do-not-export".into());
            tracing::warn!(
                target: "crbyok_server::error",
                status = axum::http::StatusCode::BAD_REQUEST.as_u16(),
                kind = %error.kind(),
                error = %error,
                "request failed"
            );
        });
        let raw = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        let redacted = safe_log_event(&raw).expect("formatted tracing line must parse");
        assert!(
            redacted.contains("request failed [status=400 kind=protocol; other fields omitted]")
        );
        assert!(!redacted.contains("sk-secret-do-not-export"));
    }
}
