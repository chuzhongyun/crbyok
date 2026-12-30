//! One circuit per model and confirmed destination, shared between groups.
use crate::Error;
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub(crate) struct Health(Arc<Mutex<HashMap<String, State>>>);
#[derive(Default)]
struct State {
    epoch: u64,
    failures: u8,
    slow: u8,
    tail: u64,
    until: Option<Instant>,
    probing: bool,
}

pub(crate) struct Permit {
    health: Health,
    id: String,
    probe: bool,
    epoch: u64,
}
impl Health {
    pub(super) fn demote(&self, group: &str, target: &str) {
        let mut states = self.0.lock();
        let counter = states.entry(format!("tail:{group}")).or_default();
        counter.tail = counter.tail.saturating_add(1);
        let rank = counter.tail;
        states
            .entry(format!("tail:{group}:{target}"))
            .or_default()
            .tail = rank;
    }
    pub(super) fn rank(&self, group: &str, target: &str) -> u64 {
        self.0
            .lock()
            .get(&format!("tail:{group}:{target}"))
            .map_or(0, |s| s.tail)
    }
    pub(crate) fn apply_queue(
        &self,
        group: &control_api::RoutingGroup,
        rows: &mut [control_api::RoutingRow],
    ) {
        if !group.policy.rate_limited_last {
            return;
        }
        rows.sort_by_cached_key(|r| self.rank(&group.id, &r.destination));
        for (i, r) in rows.iter_mut().filter(|r| r.reason == "ready").enumerate() {
            r.rank = Some(i as u32 + 1);
        }
    }
    pub(super) fn stalled(&self, id: &str) {
        let mut states = self.0.lock();
        let state = states.entry(id.to_owned()).or_default();
        state.slow = state.slow.saturating_add(1);
        if state.slow >= 2 {
            let pause = Duration::from_secs(60 << (state.slow - 2).min(5));
            state.until = Some(Instant::now() + pause);
            state.probing = false;
            state.epoch += 1;
        }
    }
    pub(super) fn remaining(&self, id: &str) -> u64 {
        let map = self.0.lock();
        let Some(s) = map.get(id) else { return 0 };
        if s.probing {
            return 1;
        }
        s.until
            .and_then(|t| t.checked_duration_since(Instant::now()))
            .map_or(0, |t| t.as_secs() + 1)
    }

    pub(crate) fn acquire(&self, id: &str) -> Option<Permit> {
        self.at(id, Instant::now())
    }
    fn at(&self, id: &str, now: Instant) -> Option<Permit> {
        let mut map = self.0.lock();
        let state = map.entry(id.into()).or_default();
        if state.probing || state.until.is_some_and(|end| end > now) {
            return None;
        }
        state.probing = state.until.is_some();
        Some(Permit {
            health: self.clone(),
            id: id.into(),
            probe: state.probing,
            epoch: state.epoch,
        })
    }
}
impl Permit {
    pub(crate) fn complete(mut self, failure: Option<&Failure>) {
        let mut map = self.health.0.lock();
        let state = map.entry(self.id.clone()).or_default();
        if state.epoch != self.epoch {
            return;
        }
        self.probe = false;
        state.probing = false;
        if let Some(f) = failure {
            state.failures = state.failures.saturating_add(1);
            if state.failures >= 3 || !f.delay.is_zero() {
                state.epoch += 1;
                let delay = if state.failures >= 3 {
                    f.delay.max(Duration::from_secs(60))
                } else {
                    f.delay
                };
                state.until = Some(Instant::now() + delay.min(Duration::from_secs(315360000)));
            }
        } else {
            state.failures = 0;
            state.slow = 0;
            state.until = None;
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        if self.probe {
            if let Some(state) = self.health.0.lock().get_mut(&self.id) {
                if state.epoch == self.epoch {
                    state.probing = false;
                }
            }
        }
    }
}
pub(crate) struct Failure {
    pub(super) reason: String,
    delay: Duration,
}
impl Failure {
    pub(crate) fn status(status: u16, delay: Option<Duration>) -> Option<Self> {
        matches!(status, 429 | 502 | 503 | 504).then(|| Self {
            reason: status.to_string(),
            delay: delay.unwrap_or_default(),
        })
    }
    pub(crate) fn from_error(error: &Error) -> Option<Self> {
        match error {
            Error::Upstream { status, delay, .. } => Self::status(*status, *delay),
            Error::Http(e) if e.is_connect() && !e.is_timeout() => Some(Self {
                reason: "connect".into(),
                delay: Duration::ZERO,
            }),
            _ => None,
        }
    }
}
pub(crate) fn portable(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Array(values) => values.iter().all(portable),
        serde_json::Value::Object(fields) => fields.iter().all(|(key, v)| {
            !matches!(
                key.as_str(),
                "previous_response_id"
                    | "conversation"
                    | "file_id"
                    | "container_id"
                    | "vector_store_ids"
                    | "encrypted_content"
                    | "signature"
                    | "thoughtSignature"
                    | "cache_control_id"
                    | "session_id"
                    | "prompt_cache_key"
            ) && !(key == "type"
                && matches!(
                    v.as_str(),
                    Some(
                        "item_reference"
                            | "input_file"
                            | "file_search"
                            | "computer_use_preview"
                            | "mcp"
                    )
                ))
                && portable(v)
        }),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slow_starts_pause_individual_accounts_and_success_resets_the_streak() {
        let h = Health::default();
        h.stalled("a");
        assert_eq!(h.remaining("a"), 0);
        h.acquire("a").unwrap().complete(None);
        h.stalled("a");
        assert_eq!(h.remaining("a"), 0);
        h.stalled("a");
        assert!(h.remaining("a") >= 60);
        assert_eq!(h.remaining("b"), 0);
        h.demote("g", "a");
        h.demote("g", "b");
        assert!(h.rank("g", "b") > h.rank("g", "a"));
        assert_eq!(h.rank("other", "b"), 0);
    }
    #[test]
    fn only_one_probe_and_cancelled_probe_releases_permit() {
        let health = Health::default();
        let f = Failure::status(429, Some(Duration::from_secs(120))).unwrap();
        let stale = health.acquire("a").unwrap();
        health.acquire("a").unwrap().complete(Some(&f));
        stale.complete(None);
        let now = Instant::now();
        assert!(health.at("a", now + Duration::from_secs(61)).is_none());
        assert!(health.acquire("b").is_some());
        let later = now + Duration::from_secs(121);
        let probe = health.at("a", later).unwrap();
        assert!(health.at("a", later).is_none());
        drop(probe);
        health.at("a", later).unwrap().complete(None);
        assert!(health.acquire("a").is_some());
        assert!(Failure::status(401, None).is_none());
        assert!(!portable(
            &serde_json::json!({"input":[{"file_id":"private"}]})
        ));
    }
}
