//! Coalesces adjacent streaming deltas without crossing protocol boundaries.
//!
//! Providers emit text and thinking one token fragment at a time. Forwarding
//! every fragment straight to the Cursor queue costs one framing, one
//! serialization, and one channel send per token, which dominates the routing
//! overhead measured in Phase 0. Merging adjacent fragments of the same kind
//! keeps every boundary event (`Start`, `TextStart`, `TextEnd`, tool calls,
//! usage, `Done`) in order: a fragment is only ever merged with the fragment
//! that directly precedes it.
use std::{
    mem,
    time::{Duration, Instant},
};

use super::ModelEvent;

/// How long a fragment may wait for its neighbour. Short enough that first
/// token latency stays inside the provider-to-queue budget, long enough to
/// merge the token stream of a fast provider.
pub(crate) const DELTA_WINDOW: Duration = Duration::from_millis(4);
/// A fragment is flushed immediately once it reaches this size, so a provider
/// that emits one huge delta does not wait for the timer.
pub(crate) const MAX_DELTA_BYTES: usize = 16 * 1024;

#[derive(Default)]
pub(crate) struct DeltaWindow {
    text: String,
    thinking: String,
    opened_at: Option<Instant>,
}

impl DeltaWindow {
    /// Adds one provider event and returns the events to forward, in order.
    ///
    /// Boundary events flush anything buffered before themselves, so the
    /// consumer always sees `TextStart`, merged text, `TextEnd` — never text
    /// after `TextEnd`.
    pub(crate) fn push(&mut self, event: ModelEvent) -> Vec<ModelEvent> {
        match event {
            ModelEvent::TextDelta(delta) => {
                let mut events = self.flush_thinking();
                if self.text.is_empty() {
                    self.opened_at = Some(Instant::now());
                }
                self.text.push_str(&delta);
                events.extend(self.take_oversized_text());
                events
            }
            ModelEvent::ThinkingDelta(delta) => {
                let mut events = self.flush_text();
                if self.thinking.is_empty() {
                    self.opened_at = Some(Instant::now());
                }
                self.thinking.push_str(&delta);
                events.extend(self.take_oversized_thinking());
                events
            }
            event => {
                let mut events = self.flush();
                events.push(event);
                events
            }
        }
    }

    /// Emits everything buffered, thinking before text.
    pub(crate) fn flush(&mut self) -> Vec<ModelEvent> {
        let mut events = self.flush_thinking();
        events.extend(self.flush_text());
        self.opened_at = None;
        events
    }

    /// When the oldest buffered fragment must be forwarded even without a
    /// neighbour.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.opened_at.map(|opened| opened + DELTA_WINDOW)
    }

    /// True when a buffered fragment has waited out the coalescing window.
    pub(crate) fn is_due(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|deadline| deadline <= now)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty() && self.thinking.is_empty()
    }

    fn flush_text(&mut self) -> Vec<ModelEvent> {
        if self.text.is_empty() {
            return Vec::new();
        }
        let event = ModelEvent::TextDelta(mem::take(&mut self.text));
        self.settle();
        vec![event]
    }

    fn flush_thinking(&mut self) -> Vec<ModelEvent> {
        if self.thinking.is_empty() {
            return Vec::new();
        }
        let event = ModelEvent::ThinkingDelta(mem::take(&mut self.thinking));
        self.settle();
        vec![event]
    }

    fn take_oversized_text(&mut self) -> Vec<ModelEvent> {
        if self.text.len() < MAX_DELTA_BYTES {
            return Vec::new();
        }
        let event = ModelEvent::TextDelta(mem::take(&mut self.text));
        self.settle();
        vec![event]
    }

    fn take_oversized_thinking(&mut self) -> Vec<ModelEvent> {
        if self.thinking.len() < MAX_DELTA_BYTES {
            return Vec::new();
        }
        let event = ModelEvent::ThinkingDelta(mem::take(&mut self.thinking));
        self.settle();
        vec![event]
    }

    fn settle(&mut self) {
        if self.is_empty() {
            self.opened_at = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta_text(events: &[ModelEvent]) -> String {
        events
            .iter()
            .filter_map(|event| match event {
                ModelEvent::TextDelta(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn adjacent_text_fragments_merge_into_one_delta() {
        let mut window = DeltaWindow::default();
        assert!(window.push(ModelEvent::TextDelta("hel".into())).is_empty());
        assert!(window.push(ModelEvent::TextDelta("lo".into())).is_empty());
        assert!(window
            .push(ModelEvent::TextDelta(", world".into()))
            .is_empty());

        let events = window.flush();
        assert_eq!(events.len(), 1);
        assert_eq!(delta_text(&events), "hello, world");
        assert!(window.is_empty());
    }

    #[test]
    fn a_boundary_event_flushes_pending_text_before_itself() {
        let mut window = DeltaWindow::default();
        window.push(ModelEvent::TextStart);
        assert!(window
            .push(ModelEvent::TextDelta("answer".into()))
            .is_empty());

        let events = window.push(ModelEvent::TextEnd);
        assert_eq!(events.len(), 2);
        assert!(matches!(&events[0], ModelEvent::TextDelta(text) if text == "answer"));
        assert!(matches!(&events[1], ModelEvent::TextEnd));
    }

    #[test]
    fn switching_kind_flushes_the_previous_kind_first() {
        let mut window = DeltaWindow::default();
        window.push(ModelEvent::ThinkingStart);
        window.push(ModelEvent::ThinkingDelta("plan".into()));

        let events = window.push(ModelEvent::TextDelta("done".into()));
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], ModelEvent::ThinkingDelta(text) if text == "plan"));

        let events = window.push(ModelEvent::ThinkingEnd);
        assert_eq!(events.len(), 2);
        assert!(matches!(&events[0], ModelEvent::TextDelta(text) if text == "done"));
        assert!(matches!(&events[1], ModelEvent::ThinkingEnd));
    }

    #[test]
    fn a_large_fragment_is_forwarded_without_waiting_for_the_timer() {
        let mut window = DeltaWindow::default();
        let large = "x".repeat(MAX_DELTA_BYTES);
        let events = window.push(ModelEvent::TextDelta(large.clone()));

        assert_eq!(events.len(), 1);
        assert_eq!(delta_text(&events), large);
        assert!(window.is_empty());
    }

    #[test]
    fn the_deadline_starts_at_the_first_buffered_fragment() {
        let mut window = DeltaWindow::default();
        assert!(window.deadline().is_none());

        window.push(ModelEvent::TextDelta("a".into()));
        let deadline = window.deadline().expect("buffered fragment has a deadline");
        assert!(deadline >= Instant::now());
        assert!(!window.is_due(deadline - Duration::from_millis(1)));
        assert!(window.is_due(deadline));

        window.flush();
        assert!(window.deadline().is_none());
    }
}
