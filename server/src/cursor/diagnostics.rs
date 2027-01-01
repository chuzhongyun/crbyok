//! Per-backend, bounded Cursor observations. Never retain payloads, model names,
//! process identifiers, URLs or error text. Flow keys are renumbered on read.
use super::transport::inference_flow;
use control_api::{CaptureAction, CaptureState, CursorFinding, DiagnosticsCapture};
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(600);
const LIMIT: usize = 512;

#[derive(Clone, Default)]
pub(crate) struct Recorder(Arc<Mutex<Buffer>>);

#[derive(Default)]
struct Buffer {
    events: VecDeque<(Instant, Event)>,
    start: Option<Instant>,
    started_at_ms: i64,
    finish: Option<Instant>,
    dropped: Option<Instant>,
}

#[derive(Clone, Serialize)]
pub(crate) struct Event {
    pub at_ms: i64,
    elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    flow: Option<u64>,
    #[serde(flatten)]
    data: Observation,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Observation {
    Proxy {
        rpc: &'static str,
        http: &'static str,
        dispatch: &'static str,
    },
    Negotiation {
        http2: bool,
    },
    Fallback {
        reason: &'static str,
    },
    Catalog {
        rpc: &'static str,
        models: Option<usize>,
    },
    Stage {
        stage: &'static str,
    },
    Upstream {
        status: u16,
    },
    Launch {
        mode: &'static str,
    },
    #[cfg(windows)]
    Windows {
        sample: &'static str,
    },
}

#[derive(Default, Clone)]
pub(crate) struct Report {
    pub capture: DiagnosticsCapture,
    pub events: Vec<Event>,
    pub range: Option<(i64, i64)>,
}

impl Buffer {
    #[cfg(windows)]
    fn recording(&self, start: Instant) -> bool {
        self.start == Some(start) && self.finish.is_none() && start.elapsed() < WINDOW
    }
    fn push(&mut self, id: Option<&str>, data: Observation) {
        let now = Instant::now();
        if self.events.len() == LIMIT {
            self.dropped = self.events.pop_front().map(|(at, _)| at);
        }
        self.events.push_back((
            now,
            Event {
                elapsed_ms: 0,
                at_ms: chrono::Utc::now().timestamp_millis(),
                flow: id.map(inference_flow),
                data,
            },
        ));
    }
    fn refresh(&mut self, now: Instant) {
        if let Some(start) = self.start {
            if now.duration_since(start) >= WINDOW {
                self.finish.get_or_insert(start + WINDOW);
            }
        } else {
            while self
                .events
                .front()
                .is_some_and(|(at, _)| now.duration_since(*at) > WINDOW)
            {
                self.events.pop_front();
            }
        }
    }
}

impl Recorder {
    pub fn record(&self, id: Option<&str>, data: Observation) {
        let mut b = self.0.lock();
        let now = Instant::now();
        b.refresh(now);
        if b.finish.is_some() {
            return;
        }
        b.push(id, data);
    }

    pub fn stage(&self, id: &str, stage: &'static str) {
        self.record(Some(id), Observation::Stage { stage });
    }

    pub fn change(&self, action: CaptureAction) -> bool {
        let mut b = self.0.lock();
        let now = Instant::now();
        b.refresh(now);
        match action {
            CaptureAction::Start if b.start.is_none() => {
                *b = Buffer {
                    start: Some(now),
                    started_at_ms: chrono::Utc::now().timestamp_millis(),
                    ..Default::default()
                }
            }
            CaptureAction::Stop if b.start.is_some() => {
                b.finish.get_or_insert(now);
            }
            CaptureAction::Discard if b.start.is_some() => *b = Buffer::default(),
            _ => return false,
        }
        true
    }

    #[cfg(windows)]
    pub fn monitor(&self, harness: crate::local_app::CursorHarness) {
        let Some(start) = self.0.lock().start else {
            return;
        };
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            while start.elapsed() < WINDOW {
                let Some(owner) = weak.upgrade() else { break };
                if !owner.lock().recording(start) {
                    break;
                }
                if let Some(port) = harness.proxy_port().await {
                    let sample = crate::local_app::proxy_sample(port).await;
                    if harness.proxy_port().await == Some(port) {
                        let mut buffer = owner.lock();
                        if !buffer.recording(start) {
                            break;
                        }
                        buffer.push(None, Observation::Windows { sample });
                    }
                }
                drop(owner);
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        });
    }

    pub fn report(&self) -> Report {
        let mut b = self.0.lock();
        let now = Instant::now();
        b.refresh(now);
        let state = if b.finish.is_some() {
            CaptureState::Finished
        } else if b.start.is_some() {
            CaptureState::Recording
        } else {
            CaptureState::Recent
        };
        let start = b
            .start
            .or_else(|| b.events.front().map(|(at, _)| *at))
            .unwrap_or(now);
        let duration_ms = b.finish.unwrap_or(now).duration_since(start).as_millis() as u64;
        let truncated = b
            .dropped
            .is_some_and(|at| b.start.is_some() || now.duration_since(at) <= WINDOW);
        let mut events: Vec<_> = b
            .events
            .iter()
            .map(|(at, event)| {
                let mut e = event.clone();
                e.elapsed_ms = at.duration_since(start).as_millis() as u64;
                e
            })
            .collect();
        let range = b
            .start
            .map(|_| (b.started_at_ms, b.started_at_ms + duration_ms as i64));
        drop(b);
        let mut flows = HashMap::new();
        for event in &mut events {
            if let Some(flow) = &mut event.flow {
                let next = flows.len() as u64 + 1;
                *flow = *flows.entry(*flow).or_insert(next);
            }
        }
        let mut capture = DiagnosticsCapture {
            state,
            duration_ms,
            event_count: events.len(),
            ..Default::default()
        };
        analyze(&events, &mut capture, truncated);
        Report {
            capture,
            events,
            range,
        }
    }
}

fn analyze(events: &[Event], report: &mut DiagnosticsCapture, truncated: bool) {
    use CursorFinding::*;
    use Observation::*;
    let mut ingress = false;
    let mut failure_observed = false;
    let mut pending = std::collections::HashSet::new();
    let mut issue = |finding| {
        failure_observed |= matches!(
            finding,
            ProtocolError | LocalFailure | UpstreamError | UnknownModel | Passthrough
        );
        if !report.findings.contains(&finding) {
            report.findings.push(finding)
        }
    };
    if truncated {
        issue(Truncated);
    }
    for e in events {
        match e.data {
            Catalog { models: None, .. } => issue(CatalogFailed),
            Catalog {
                models: Some(count),
                ..
            } => {
                report.catalog_responses += 1;
                if count == 0 {
                    issue(EmptyCatalog);
                }
            }
            Proxy { dispatch, .. } => {
                ingress = true;
                if dispatch == "passthrough" {
                    issue(Passthrough);
                }
            }
            Fallback { .. } => issue(HttpFallback),
            Upstream { status } => {
                ingress = true;
                if status >= 400 {
                    if let Some(flow) = e.flow {
                        pending.remove(&flow);
                    }
                    issue(UpstreamError);
                }
            }
            Stage { stage } => {
                ingress = true;
                if let Some(flow) = e.flow {
                    match stage {
                        "byok" | "h2_byok" | "official" | "h2_official" | "run_started"
                        | "model_attempt" => {
                            pending.insert(flow);
                        }
                        "completed" | "failed" | "cancelled" | "superseded" | "transport_end"
                        | "prepare_failed" | "append_failed" | "local_interrupted"
                        | "invalid_parent" => {
                            pending.remove(&flow);
                        }
                        s if s.starts_with("upstream_") => {
                            pending.remove(&flow);
                        }
                        _ => {}
                    }
                }
                match stage {
                    "byok" | "h2_byok" => report.local_routes += 1,
                    "model_attempt" => report.model_attempts += 1,
                    "official" | "h2_official" => report.official_routes += 1,
                    "upstream_unknown_model" => {
                        issue(UnknownModel);
                        issue(UpstreamError);
                    }
                    "unknown_model" | "unlisted_model" => issue(UnknownModel),
                    "upstream_failed"
                    | "upstream_interrupted"
                    | "upstream_protocol_error"
                    | "upstream_denied"
                    | "upstream_limit"
                    | "upstream_unavailable" => issue(UpstreamError),
                    "completed" => issue(LocalCompleted),
                    "prepare_failed" | "failed" | "append_failed" | "lookup_failed"
                    | "local_interrupted" | "capacity" => issue(LocalFailure),
                    "invalid_parent" | "missing_model" | "bidi_body" | "bidi_decode"
                    | "message_decode" | "sse_body" | "sse_decode" | "poll_decode"
                    | "route_failed" | "run_rejected" | "run_timeout" | "run_decode"
                    | "ambiguous_model" => issue(ProtocolError),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    // Count distinct correlated inference flows, not append packets or poll iterations.
    report.inference_requests = events.iter().filter_map(|e| e.flow).max().unwrap_or(0) as usize;
    if truncated {
        return;
    }
    if !ingress {
        report.findings.push(if report.catalog_responses > 0 {
            CatalogOnly
        } else {
            NoTraffic
        });
    } else if !pending.is_empty()
        || (!failure_observed && report.local_routes + report.official_routes == 0)
    {
        report.findings.push(Incomplete);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CursorFinding::*;

    #[test]
    fn reproduction_is_bounded_frozen_and_anonymous() {
        let r = Recorder::default();
        r.stage("old", "failed");
        assert!(r.change(CaptureAction::Start));
        assert!(!r.change(CaptureAction::Start));
        assert_eq!(r.report().capture.findings, [NoTraffic]);
        r.record(
            None,
            Observation::Catalog {
                rpc: "AvailableModels",
                models: Some(1),
            },
        );
        assert_eq!(r.report().capture.findings, [CatalogOnly]);
        r.stage("private-A", "h2_byok");
        r.stage("private-B", "official");
        r.stage("private-A", "model_attempt");
        r.stage("private-B", "upstream_unknown_model");
        assert!(r.report().capture.findings.contains(&Incomplete));
        r.stage("private-A", "completed");
        assert!(r.change(CaptureAction::Stop));
        r.stage("later", "failed");
        let report = r.report();
        assert_eq!(report.capture.state, CaptureState::Finished);
        assert_eq!(report.capture.inference_requests, 2);
        assert_eq!(report.capture.model_attempts, 1);
        assert_eq!(
            report.capture.findings,
            [UnknownModel, UpstreamError, LocalCompleted]
        );
        assert_eq!(
            report
                .events
                .iter()
                .filter_map(|e| e.flow)
                .collect::<Vec<_>>(),
            [1, 2, 1, 2, 1]
        );
        assert!(!serde_json::to_string(&report.events)
            .unwrap()
            .contains("private"));
        assert!(r.change(CaptureAction::Discard));
        assert_eq!(r.report().capture.state, CaptureState::Recent);
        assert!(r.report().events.is_empty());
    }

    #[test]
    fn explicit_failures_are_not_reported_as_missing_traffic() {
        let r = Recorder::default();
        r.stage("id", "unknown_model");
        assert_eq!(r.report().capture.findings, [UnknownModel]);
        r.stage("other", "official");
        r.record(Some("other"), Observation::Upstream { status: 403 });
        assert_eq!(r.report().capture.findings, [UnknownModel, UpstreamError]);
    }

    #[test]
    fn times_out_without_polling_and_flags_lost_events() {
        let r = Recorder::default();
        r.change(CaptureAction::Start);
        for _ in 0..=LIMIT {
            r.record(
                None,
                Observation::Proxy {
                    rpc: "RunInference",
                    http: "http1",
                    dispatch: "passthrough",
                },
            );
        }
        let report = r.report();
        assert_eq!(report.events.len(), LIMIT);
        assert!(report.capture.findings.contains(&Passthrough));
        assert!(report.capture.findings.contains(&Truncated));
        r.change(CaptureAction::Discard);
        r.change(CaptureAction::Start);
        r.0.lock().start = Some(Instant::now() - WINDOW);
        r.stage("too late", "failed");
        let stopped = r.report().capture;
        assert_eq!(stopped.state, CaptureState::Finished);
        assert_eq!(stopped.duration_ms, 600000);
        assert_eq!(stopped.event_count, 0);
    }
}
