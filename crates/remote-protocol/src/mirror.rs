//! Incremental session mirroring with window pagination, `have` digest resume,
//! partial metadata diffing, and streaming text tail `append` patches.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::protocol::{
    LinkContextUsage, LinkFileChange, LinkPendingInteraction, LinkQueuedTurn, LinkSessionItem,
    LinkSessionState,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppendPatch {
    pub index: usize,
    pub path: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub session_id: String,
    pub state: LinkSessionState,
    pub active_turn_id: Option<String>,
    pub items: Vec<LinkSessionItem>,
    pub pending_interactions: Vec<LinkPendingInteraction>,
    pub earlier: bool,
    /// Offset into the full server history where `items[0]` begins.
    pub window_offset: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<LinkContextUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_changes: Vec<LinkFileChange>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued_turns: Vec<LinkQueuedTurn>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionDelta {
    pub session_id: String,
    /// Index in the client's current window where `items` replacement starts.
    pub start: usize,
    /// Total item count in the client's window after applying this delta.
    pub count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<LinkSessionItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append: Option<AppendPatch>,
    #[serde(default)]
    pub partial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<LinkSessionState>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub active_turn_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_interactions: Option<Vec<LinkPendingInteraction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub context_usage: Option<Option<LinkContextUsage>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub mode: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_changes: Option<Vec<LinkFileChange>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_turns: Option<Vec<LinkQueuedTurn>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorResyncRequired;

pub fn item_digest(item: &LinkSessionItem) -> String {
    let encoded = serde_json::to_vec(item).unwrap_or_default();
    let digest = Sha256::digest(&encoded);
    hex::encode(&digest[..12])
}

/// Host-side per-subscriber mirror tracking what one mobile client currently holds.
#[derive(Clone, Debug)]
pub struct SessionMirrorHost {
    session_id: String,
    window_offset: usize,
    last_items: Vec<LinkSessionItem>,
    last_state: LinkSessionState,
    last_active_turn_id: Option<String>,
    last_interactions: Vec<LinkPendingInteraction>,
    last_earlier: bool,
    last_context_usage: Option<LinkContextUsage>,
    last_mode: Option<String>,
    last_file_changes: Vec<LinkFileChange>,
    last_queued_turns: Vec<LinkQueuedTurn>,
}

impl SessionMirrorHost {
    /// Opens a session view for a mobile subscriber, optionally keeping only the last
    /// `window` items and skipping leading items already matched by `have` digests.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        session_id: String,
        full_items: &[LinkSessionItem],
        state: LinkSessionState,
        active_turn_id: Option<String>,
        pending_interactions: Vec<LinkPendingInteraction>,
        context_usage: Option<LinkContextUsage>,
        mode: Option<String>,
        file_changes: Vec<LinkFileChange>,
        queued_turns: Vec<LinkQueuedTurn>,
        window: Option<usize>,
        have: Option<&[String]>,
    ) -> (Self, SessionDelta) {
        let window_offset = match window {
            Some(n) if n > 0 && full_items.len() > n => full_items.len() - n,
            _ => 0,
        };
        let slice = full_items[window_offset..].to_vec();
        let earlier = window_offset > 0;

        let matched_prefix = match have {
            Some(digests) => slice
                .iter()
                .zip(digests.iter())
                .take_while(|(item, digest)| item_digest(item) == **digest)
                .count(),
            None => 0,
        };

        let delta = SessionDelta {
            session_id: session_id.clone(),
            start: matched_prefix,
            count: slice.len(),
            items: slice[matched_prefix..].to_vec(),
            append: None,
            partial: false,
            state: Some(state),
            active_turn_id: Some(active_turn_id.clone()),
            pending_interactions: Some(pending_interactions.clone()),
            earlier: Some(earlier),
            context_usage: Some(context_usage.clone()),
            mode: Some(mode.clone()),
            file_changes: Some(file_changes.clone()),
            queued_turns: Some(queued_turns.clone()),
        };

        let host = Self {
            session_id,
            window_offset,
            last_items: slice,
            last_state: state,
            last_active_turn_id: active_turn_id,
            last_interactions: pending_interactions,
            last_earlier: earlier,
            last_context_usage: context_usage,
            last_mode: mode,
            last_file_changes: file_changes,
            last_queued_turns: queued_turns,
        };
        (host, delta)
    }

    /// Loads up to `count` items preceding the current window.
    pub fn load_earlier(
        &mut self,
        full_items: &[LinkSessionItem],
        count: usize,
    ) -> (Vec<LinkSessionItem>, bool) {
        self.window_offset = self.window_offset.min(full_items.len());
        if self.window_offset == 0 || count == 0 {
            self.last_earlier = false;
            return (Vec::new(), false);
        }
        let new_offset = self.window_offset.saturating_sub(count);
        let prepended = full_items[new_offset..self.window_offset].to_vec();
        self.window_offset = new_offset;
        let mut combined = prepended.clone();
        combined.extend(self.last_items.iter().cloned());
        self.last_items = combined;
        self.last_earlier = self.window_offset > 0;
        (prepended, self.last_earlier)
    }

    /// Computes a minimal incremental delta against the subscriber's last acknowledged view.
    /// Returns `None` if nothing changed.
    #[allow(clippy::too_many_arguments)]
    pub fn diff(
        &mut self,
        full_items: &[LinkSessionItem],
        state: LinkSessionState,
        active_turn_id: Option<String>,
        pending_interactions: Vec<LinkPendingInteraction>,
        context_usage: Option<LinkContextUsage>,
        mode: Option<String>,
        file_changes: Vec<LinkFileChange>,
        queued_turns: Vec<LinkQueuedTurn>,
    ) -> Option<SessionDelta> {
        let clamped_offset = self.window_offset.min(full_items.len());
        self.window_offset = clamped_offset;
        let current = &full_items[clamped_offset..];
        let earlier = clamped_offset > 0;

        let mut start = self
            .last_items
            .iter()
            .zip(current.iter())
            .take_while(|(a, b)| a == b)
            .count();

        let mut append = None;
        if start < self.last_items.len() && start < current.len() {
            if let Some(patch) = try_append_patch(start, &self.last_items[start], &current[start]) {
                append = Some(patch);
                start += 1;
            }
        }

        let items_changed =
            append.is_some() || start != self.last_items.len() || start != current.len();
        let state_changed = state != self.last_state;
        let turn_changed = active_turn_id != self.last_active_turn_id;
        let interactions_changed = pending_interactions != self.last_interactions;
        let earlier_changed = earlier != self.last_earlier;
        let usage_changed = context_usage != self.last_context_usage;
        let mode_changed = mode != self.last_mode;
        let changes_changed = file_changes != self.last_file_changes;
        let queued_changed = queued_turns != self.last_queued_turns;

        if !items_changed
            && !state_changed
            && !turn_changed
            && !interactions_changed
            && !earlier_changed
            && !usage_changed
            && !mode_changed
            && !changes_changed
            && !queued_changed
        {
            return None;
        }

        let delta = SessionDelta {
            session_id: self.session_id.clone(),
            start,
            count: current.len(),
            items: if start < current.len() {
                current[start..].to_vec()
            } else {
                Vec::new()
            },
            append,
            partial: true,
            state: state_changed.then_some(state),
            active_turn_id: turn_changed.then_some(active_turn_id.clone()),
            pending_interactions: interactions_changed.then_some(pending_interactions.clone()),
            earlier: earlier_changed.then_some(earlier),
            context_usage: usage_changed.then_some(context_usage.clone()),
            mode: mode_changed.then_some(mode.clone()),
            file_changes: changes_changed.then_some(file_changes.clone()),
            queued_turns: queued_changed.then_some(queued_turns.clone()),
        };

        self.last_items = current.to_vec();
        self.last_state = state;
        self.last_active_turn_id = active_turn_id;
        self.last_interactions = pending_interactions;
        self.last_earlier = earlier;
        self.last_context_usage = context_usage;
        self.last_mode = mode;
        self.last_file_changes = file_changes;
        self.last_queued_turns = queued_turns;

        Some(delta)
    }
}

fn try_append_patch(
    index: usize,
    previous: &LinkSessionItem,
    next: &LinkSessionItem,
) -> Option<AppendPatch> {
    if previous.id() != next.id() {
        return None;
    }
    let (prev_path, prev_text) = previous.text_field()?;
    let (next_path, next_text) = next.text_field()?;
    if prev_path != next_path || next_text.len() <= prev_text.len() {
        return None;
    }
    let suffix = next_text.strip_prefix(prev_text)?;
    if suffix.is_empty() {
        return None;
    }
    // Verify all non-text metadata matches before using a pure tail append.
    let mut candidate = previous.clone();
    if !candidate.append_text_field(prev_path, suffix) || &candidate != next {
        return None;
    }
    Some(AppendPatch {
        index,
        path: prev_path.to_owned(),
        text: suffix.to_owned(),
    })
}

/// Client-side mirror that reconstructs the full window from initial open,
/// `earlier` pages, and slim incremental `SessionDelta` updates.
#[derive(Clone, Debug)]
pub struct SessionMirrorClient {
    pub session_id: String,
    pub state: LinkSessionState,
    pub active_turn_id: Option<String>,
    pub items: Vec<LinkSessionItem>,
    pub pending_interactions: Vec<LinkPendingInteraction>,
    pub earlier: bool,
    pub context_usage: Option<LinkContextUsage>,
    pub mode: Option<String>,
    pub file_changes: Vec<LinkFileChange>,
    pub queued_turns: Vec<LinkQueuedTurn>,
}

impl SessionMirrorClient {
    pub fn new(session_id: String) -> Self {
        Self {
            session_id,
            state: LinkSessionState::Idle,
            active_turn_id: None,
            items: Vec::new(),
            pending_interactions: Vec::new(),
            earlier: false,
            context_usage: None,
            mode: None,
            file_changes: Vec::new(),
            queued_turns: Vec::new(),
        }
    }

    pub fn have_digests(&self) -> Vec<String> {
        self.items.iter().map(item_digest).collect()
    }

    pub fn prepend_earlier(&mut self, earlier_items: Vec<LinkSessionItem>, has_more: bool) {
        if !earlier_items.is_empty() {
            let mut next = earlier_items;
            next.append(&mut self.items);
            self.items = next;
        }
        self.earlier = has_more;
    }

    pub fn apply_delta(&mut self, delta: SessionDelta) -> Result<(), MirrorResyncRequired> {
        if delta.session_id != self.session_id
            || delta.start > self.items.len()
            || delta.start.checked_add(delta.items.len()) != Some(delta.count)
        {
            return Err(MirrorResyncRequired);
        }
        if let Some(append) = delta.append {
            if append.index >= delta.start {
                return Err(MirrorResyncRequired);
            }
            let Some(item) = self.items.get_mut(append.index) else {
                return Err(MirrorResyncRequired);
            };
            if !item.append_text_field(&append.path, &append.text) {
                return Err(MirrorResyncRequired);
            }
        }
        self.items.truncate(delta.start);
        self.items.extend(delta.items);
        if let Some(state) = delta.state {
            self.state = state;
        }
        if let Some(turn_id) = delta.active_turn_id {
            self.active_turn_id = turn_id;
        }
        if let Some(interactions) = delta.pending_interactions {
            self.pending_interactions = interactions;
        }
        if let Some(earlier) = delta.earlier {
            self.earlier = earlier;
        }
        if let Some(usage) = delta.context_usage {
            self.context_usage = usage;
        }
        if let Some(mode) = delta.mode {
            self.mode = mode;
        }
        if let Some(file_changes) = delta.file_changes {
            self.file_changes = file_changes;
        }
        if let Some(queued_turns) = delta.queued_turns {
            self.queued_turns = queued_turns;
        }
        Ok(())
    }
}

// A missing key has serde's default (unchanged). A present null explicitly clears it.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::LinkTurnMetrics;

    fn msg(id: &str, text: &str) -> LinkSessionItem {
        LinkSessionItem::Assistant {
            id: id.into(),
            text: text.into(),
            metrics: None,
        }
    }

    #[test]
    fn mirror_supports_window_earlier_streaming_append_and_have_resume() {
        let mut history = vec![
            msg("m1", "one"),
            msg("m2", "two"),
            msg("m3", "three"),
            msg("m4", "four"),
        ];

        let usage = Some(LinkContextUsage {
            used_tokens: 17_000,
            max_tokens: 500_000,
        });
        let (mut host, open_delta) = SessionMirrorHost::open(
            "s1".into(),
            &history,
            LinkSessionState::Running,
            Some("t1".into()),
            Vec::new(),
            usage.clone(),
            Some("agent".into()),
            Vec::new(),
            Vec::new(),
            Some(2),
            None,
        );
        assert_eq!(open_delta.items.len(), 2);
        assert_eq!(open_delta.earlier, Some(true));

        let mut client = SessionMirrorClient::new("s1".into());
        client.apply_delta(open_delta).unwrap();
        assert_eq!(client.items, vec![msg("m3", "three"), msg("m4", "four")]);
        assert!(client.earlier);
        assert_eq!(client.context_usage, usage);
        assert_eq!(client.mode.as_deref(), Some("agent"));

        // Stream append onto m4 -> should emit slim append patch with empty items.
        history[3] = msg("m4", "four five");
        let delta = host
            .diff(
                &history,
                LinkSessionState::Running,
                Some("t1".into()),
                Vec::new(),
                usage.clone(),
                Some("agent".into()),
                Vec::new(),
                Vec::new(),
            )
            .unwrap();
        assert_eq!(
            delta.append,
            Some(AppendPatch {
                index: 1,
                path: "text".into(),
                text: " five".into(),
            })
        );
        assert!(delta.items.is_empty());
        assert_eq!(delta.context_usage, None);
        client.apply_delta(delta).unwrap();
        assert_eq!(client.items[1], msg("m4", "four five"));

        // Updating turn metrics, mode, and file_changes propagates cleanly.
        history[3] = LinkSessionItem::Assistant {
            id: "m4".into(),
            text: "four five".into(),
            metrics: Some(LinkTurnMetrics {
                duration_ms: Some(8000),
                output_tokens: Some(1000),
                total_tokens: Some(20_310),
                tok_per_sec_x100: Some(12_500),
            }),
        };
        let next_usage = Some(LinkContextUsage {
            used_tokens: 20_310,
            max_tokens: 500_000,
        });
        let changes = vec![LinkFileChange {
            revision: "v".into(),
            restorable: true,
            kept_base: false,
            matches_cursor: true,
            path: "src/main.rs".into(),
            kind: "modified".into(),
            added_lines: 3,
            removed_lines: 1,
            diff: "+let x = 1;".into(),
        }];
        let m_delta = host
            .diff(
                &history,
                LinkSessionState::Idle,
                None,
                Vec::new(),
                next_usage.clone(),
                Some("plan".into()),
                changes.clone(),
                Vec::new(),
            )
            .unwrap();
        assert!(m_delta.append.is_none());
        assert_eq!(m_delta.context_usage, Some(next_usage.clone()));
        assert_eq!(m_delta.mode, Some(Some("plan".into())));
        assert_eq!(m_delta.file_changes, Some(changes.clone()));
        client.apply_delta(m_delta).unwrap();
        assert_eq!(client.context_usage, next_usage);
        assert_eq!(client.mode.as_deref(), Some("plan"));
        assert_eq!(client.file_changes, changes);

        // Load earlier 2 items.
        let (earlier_items, has_more) = host.load_earlier(&history, 2);
        assert!(!has_more);
        client.prepend_earlier(earlier_items, has_more);
        assert_eq!(client.items.len(), 4);
        assert_eq!(client.items[0], msg("m1", "one"));

        // Reconnect resume using `have` digests skips unchanged prefix.
        let digests = client.have_digests();
        history.push(msg("m5", "brand new"));
        let (_rehost, resume_delta) = SessionMirrorHost::open(
            "s1".into(),
            &history,
            LinkSessionState::Idle,
            None,
            Vec::new(),
            next_usage,
            Some("plan".into()),
            changes,
            Vec::new(),
            None,
            Some(&digests),
        );
        assert_eq!(resume_delta.start, 4);
        assert_eq!(resume_delta.items, vec![msg("m5", "brand new")]);
        client.apply_delta(resume_delta).unwrap();
        assert_eq!(client.items.len(), 5);
    }

    #[test]
    fn json_delta_distinguishes_missing_clear_and_value() {
        let mut view = SessionMirrorClient::new("s".into());
        for (suffix, present) in [
            (
                r#","mode":"plan","active_turn_id":"t","context_usage":{"used_tokens":2,"max_tokens":50}"#,
                true,
            ),
            ("", true),
            (
                r#","mode":null,"active_turn_id":null,"context_usage":null"#,
                false,
            ),
        ] {
            let json = format!(r#"{{"session_id":"s","start":0,"count":0{suffix}}}"#);
            let d: SessionDelta = serde_json::from_str(&json).unwrap();
            view.apply_delta(serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap())
                .unwrap();
            assert_eq!(view.mode.is_some(), present);
            assert_eq!(view.active_turn_id.is_some(), present);
            assert_eq!(view.context_usage.is_some(), present);
        }
    }

    #[test]
    fn client_signals_resync_when_delta_index_out_of_bounds() {
        let mut client = SessionMirrorClient::new("s1".into());
        let bad = SessionDelta {
            session_id: "s1".into(),
            start: 5,
            count: 6,
            items: vec![msg("m6", "x")],
            append: None,
            partial: true,
            state: None,
            active_turn_id: None,
            pending_interactions: None,
            earlier: None,
            context_usage: None,
            mode: None,
            file_changes: None,
            queued_turns: None,
        };
        assert_eq!(client.apply_delta(bad), Err(MirrorResyncRequired));
    }
}
