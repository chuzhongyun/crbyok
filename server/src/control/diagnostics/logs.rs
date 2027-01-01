use super::{LogSummary, SecretRedactor, MAX_LOG_BYTES};
use regex::Regex;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::OnceLock,
};
const MAX_LOG_FILES: usize = 15;
pub(super) fn collect_logs(directory: &Path, redactor: &SecretRedactor) -> (String, LogSummary) {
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
    let mut flows = HashMap::new();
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
            let exported = std::str::from_utf8(line)
                .ok()
                .and_then(|line| report_event(line, &mut flows));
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

#[cfg(test)]
pub(super) fn safe_log_event(line: &str) -> Option<String> {
    report_event(line, &mut HashMap::new())
}

fn report_event(line: &str, flows: &mut HashMap<u64, usize>) -> Option<String> {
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
        .map(|tail| match event {
            "Cursor inference proxy"
            | "Cursor inference stage"
            | "Cursor process started"
            | "Cursor will use HTTP/1.1 on next negotiation" => cursor_fields(event, tail, flows),
            _ => extract_safe_fields(tail),
        })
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

fn cursor_fields(event: &str, tail: &str, flows: &mut HashMap<u64, usize>) -> Vec<String> {
    const STAGES: &[&str] = &[
        "h2_byok",
        "h2_official",
        "poll",
        "sse_body",
        "sse_decode",
        "sse",
        "bidi_body",
        "bidi_decode",
        "message_decode",
        "prepare_failed",
        "route_failed",
        "lookup_failed",
        "missing_model",
        "byok",
        "official",
        "invalid_parent",
        "append_failed",
        "completed",
        "cancelled",
        "failed",
        "transport_end",
    ];
    let fields: &[(&str, &[&str])] = match event {
        "Cursor inference proxy" => &[
            (
                "rpc",
                &[
                    "Run",
                    "RunPoll",
                    "RunSSE",
                    "BidiAppend",
                    "RunInference",
                    "RunInferenceSSE",
                    "RunInferencePoll",
                    "other",
                ],
            ),
            ("http", &["1.0", "1.1", "2", "other"]),
            ("dispatch", &["local", "passthrough", "direct"]),
        ],
        "Cursor will use HTTP/1.1 on next negotiation" => &[(
            "reason",
            &[
                "legacy_client",
                "run_decode",
                "unsupported_run_encoding",
                "run_handshake_timeout",
                "local_loop",
            ],
        )],
        "Cursor process started" => &[("mode", &["proxy", "normal"])],
        "Cursor inference stage" => &[("stage", STAGES)],
        _ => return Vec::new(),
    };
    let mut tokens = tail.split_ascii_whitespace();
    let mut safe = Vec::new();
    for &(name, allowed) in fields {
        let Some((key, value)) = tokens.next().and_then(|s| s.split_once('=')) else {
            return Vec::new();
        };
        if key != name || !allowed.contains(&value) {
            return Vec::new();
        }
        safe.push(format!("{name}={value}"));
    }
    if event == "Cursor inference stage" {
        if let Some(key) = tokens
            .next()
            .and_then(|t| t.strip_prefix("flow="))
            .and_then(|v| v.parse::<u64>().ok())
        {
            let next = flows.len() + 1;
            let id = flows.entry(key).or_insert(next);
            safe.push(format!("flow={id}"));
        }
    }
    safe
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
    "Cursor self-test finished",
    "Cursor will use HTTP/1.1 on next negotiation",
    "Cursor process started",
    "Cursor inference proxy",
    "Cursor inference stage",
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
