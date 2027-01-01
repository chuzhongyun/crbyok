//! HTTP chunks may split Connect envelopes. Skip all data payloads. Inspect only
//! a bounded terminal control frame and retain only a fixed failure category.
use super::Input;

pub(in crate::api::cursor) struct Stats {
    flow: u64,
    started: std::time::Instant,
    frames: u64,
    header: [u8; 5],
    filled: usize,
    remaining: usize,
    terminal: bool,
    invalid: bool,
    end: Vec<u8>,
    outcome: Option<&'static str>,
}

impl Stats {
    pub(super) fn new(input: &Input) -> Self {
        Self::start(input.flow, input.started)
    }

    pub(crate) fn start(flow: u64, started: std::time::Instant) -> Self {
        Self {
            flow,
            started,
            frames: 0,
            header: [0; 5],
            filled: 0,
            remaining: 0,
            terminal: false,
            invalid: false,
            end: Vec::new(),
            outcome: None,
        }
    }

    pub fn observe(&mut self, mut data: &[u8]) {
        while !data.is_empty() && !self.invalid {
            if self.terminal {
                self.invalid = true;
                return;
            }
            if self.filled < 5 {
                let n = data.len().min(5 - self.filled);
                self.header[self.filled..self.filled + n].copy_from_slice(&data[..n]);
                data = &data[n..];
                self.filled += n;
                if self.filled < 5 {
                    return;
                }
                if self.header[0] > 3 {
                    self.invalid = true;
                    return;
                }
                self.remaining = u32::from_be_bytes(self.header[1..].try_into().unwrap()) as usize;
            }
            let n = data.len().min(self.remaining);
            if self.header[0] == super::connect::END_STREAM_FLAG
                && u32::from_be_bytes(self.header[1..].try_into().unwrap()) <= 8192
            {
                self.end.extend_from_slice(&data[..n]);
            }
            data = &data[n..];
            self.remaining -= n;
            if self.remaining == 0 {
                self.terminal = self.header[0] & super::connect::END_STREAM_FLAG != 0;
                if self.terminal {
                    self.outcome = Some(terminal_stage(&self.end));
                    self.end.clear();
                }
                self.filled = 0;
                self.frames += 1;
                if self.frames == 1 {
                    tracing::info!(
                        flow = self.flow,
                        first_frame_ms = self.started.elapsed().as_millis() as u64,
                        "Cursor Run first response"
                    );
                }
            }
        }
    }

    pub(crate) fn stage(&self) -> &'static str {
        if self.complete() {
            self.outcome.unwrap_or("upstream_protocol_error")
        } else {
            "upstream_interrupted"
        }
    }

    pub fn complete(&self) -> bool {
        self.terminal && !self.invalid
    }
}

pub(crate) fn terminal_stage(payload: &[u8]) -> &'static str {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(payload) else {
        return "upstream_protocol_error";
    };
    let Some(error) = value.get("error") else {
        return "upstream_end";
    };
    if error
        .get("message")
        .and_then(|v| v.as_str())
        .is_some_and(|m| m.to_ascii_lowercase().contains("unknown model id"))
    {
        return "upstream_unknown_model";
    }
    match error.get("code").and_then(|v| v.as_str()) {
        Some("permission_denied" | "unauthenticated") => "upstream_denied",
        Some("resource_exhausted") => "upstream_limit",
        Some("unavailable" | "deadline_exceeded") => "upstream_unavailable",
        _ => "upstream_failed",
    }
}

impl Drop for Stats {
    fn drop(&mut self) {
        tracing::info!(
            flow = self.flow,
            frames = self.frames,
            end_stream = self.complete(),
            "Cursor Run download stopped"
        );
    }
}

#[test]
fn count_envelopes_across_data_boundaries_without_buffering_payloads() {
    let input = Input::new(
        axum::body::Body::empty().into_data_stream(),
        std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
        false,
        "test".into(),
    );
    let mut stats = Stats::new(&input);
    stats.observe(&[1, 0, 0]);
    stats.observe(&[0, 2, 5]);
    stats.observe(&[9, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, b'{']);
    assert_eq!(stats.frames, 2);
    assert!(!stats.complete());
    stats.observe(b"}");
    assert!(stats.complete());
    stats.observe(&[0]);
    assert!(!stats.complete());
}

#[test]
fn split_terminal_reports_only_the_failure_category() {
    let mut stats = Stats::start(1, std::time::Instant::now());
    let payload = br#"{"error":{"code":"not_found","message":"Unknown model ID: private-id"}}"#;
    stats.observe(&[2, 0, 0, 0, payload.len() as u8]);
    stats.observe(&payload[..30]);
    assert_eq!(stats.stage(), "upstream_interrupted");
    stats.observe(&payload[30..]);
    assert_eq!(stats.stage(), "upstream_unknown_model");
    assert!(stats.end.is_empty());
    assert_eq!(
        terminal_stage(br#"{"error":{"code":"permission_denied"}}"#),
        "upstream_denied"
    );
    assert_eq!(
        terminal_stage(br#"{"error":{"code":"resource_exhausted"}}"#),
        "upstream_limit"
    );
}
