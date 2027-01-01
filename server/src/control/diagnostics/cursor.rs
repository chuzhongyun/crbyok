//! Local downloads expose the timeline as separate JSON files. The receiver
//! accepts only summary.json, redacted.log and optional crash summaries.
//! Emit the same safe observations as ordinary compact diagnostic log events.
use super::{CursorHarnessStatus, MAX_LOG_BYTES};
use crate::{cursor::diagnostics::Report, Result};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Environment {
    http2_preferred: bool,
    http1_fallback: bool,
    last_agent_http_version: Option<&'static str>,
    agent_busy: bool,
    proxy_running: bool,
    settings_applied: bool,
    proxy_restart_required: bool,
    pub cursor_proxy_connection: Option<&'static str>,
}

impl Environment {
    pub fn new(status: &CursorHarnessStatus) -> Self {
        Self {
            http2_preferred: status.http2_preferred,
            http1_fallback: status.http1_fallback,
            last_agent_http_version: match status.last_agent_http_version.as_deref() {
                Some("HTTP/2") => Some("HTTP/2"),
                Some("HTTP/1.1") => Some("HTTP/1.1"),
                _ => None,
            },
            agent_busy: status.agent_busy,
            proxy_running: status.proxy_url.is_some(),
            settings_applied: status.settings_applied,
            proxy_restart_required: status.proxy_restart_required,
            cursor_proxy_connection: (status.platform == "windows").then_some("unknown"),
        }
    }
}

pub(super) fn upload_log(environment: &Environment, report: &Report, logs: &str) -> Result<String> {
    let mut out = String::new();
    let mut write = |time: i64, kind: &str, data: String| -> Result<()> {
        let stamp = chrono::DateTime::from_timestamp_millis(time)
            .unwrap_or_default()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let body = format!("Cursor {kind} {data}");
        if !body.is_ascii() || body.len() > 512 {
            return Err(crate::Error::PayloadTooLarge(512));
        }
        out.push_str(&format!("{stamp} INFO crbyok_server::control: {body}\n"));
        Ok(())
    };
    let now = chrono::Utc::now().timestamp_millis();
    write(now, "environment", serde_json::to_string(environment)?)?;
    write(now, "findings", serde_json::to_string(&report.capture)?)?;
    for event in &report.events {
        write(event.at_ms, "observation", serde_json::to_string(event)?)?;
    }
    for line in logs.lines() {
        if out.len() + line.len() + 1 > MAX_LOG_BYTES {
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}
