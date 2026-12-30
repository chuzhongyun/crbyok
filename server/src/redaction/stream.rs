//! Streaming placeholder & shaped-key restoration over `provider::ProviderStream`.
//!
//! Maintains isolated tail buffers for `TextDelta`, `ThinkingDelta`, and each
//! `ToolCallArgumentsDelta { index }`, so placeholders or shaped fake keys split
//! across arbitrary chunk boundaries (even 1 byte at a time) are restored cleanly.
//!
//! For `ToolCallArgumentsDelta`, restored secret values are escaped for JSON string
//! interiors so quotes, backslashes, or newlines inside secrets never break tool JSON.
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use async_stream::try_stream;
use futures_util::StreamExt;
use parking_lot::Mutex;

use crate::provider::{ModelEvent, ProviderStream};

use super::{
    rules::is_placeholder_token, vault::RedactionVault, RedactionAction, RedactionAudit,
    RedactionAuditItem,
};

/// Maximum length of a `{{KIND_xxxxxxxx}}` placeholder (`2 + 16 + 1 + 8 + 2 = 29`, padded to 36).
const MAX_PLACEHOLDER_BYTES: usize = 36;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RestoreSnapshot {
    pub(crate) restored: usize,
    pub(crate) unresolved: usize,
    pub(crate) by_token: BTreeMap<String, usize>,
}

#[derive(Default)]
pub(crate) struct RestoreMetrics {
    restored: AtomicUsize,
    unresolved: AtomicUsize,
    by_token: Mutex<BTreeMap<String, usize>>,
}

impl RestoreMetrics {
    pub(crate) fn snapshot(&self) -> RestoreSnapshot {
        RestoreSnapshot {
            restored: self.restored.load(Ordering::Acquire),
            unresolved: self.unresolved.load(Ordering::Acquire),
            by_token: self.by_token.lock().clone(),
        }
    }

    fn record(&self, restored: usize, unresolved: usize, per_token: BTreeMap<String, usize>) {
        if restored > 0 {
            self.restored.fetch_add(restored, Ordering::AcqRel);
        }
        if unresolved > 0 {
            self.unresolved.fetch_add(unresolved, Ordering::AcqRel);
        }
        if !per_token.is_empty() {
            let mut map = self.by_token.lock();
            for (token, count) in per_token {
                *map.entry(token).or_default() += count;
            }
        }
    }
}

/// Handle shared with `CallRecorder` so restore metrics are finalized and merged into
/// `RedactionAudit` on every stream termination path (normal, error, timeout, or cancel).
#[derive(Clone)]
pub(crate) struct RestoreHandle {
    metrics: Arc<RestoreMetrics>,
    vault: Arc<RedactionVault>,
}

impl RestoreHandle {
    pub(super) fn new(metrics: Arc<RestoreMetrics>, vault: Arc<RedactionVault>) -> Self {
        Self { metrics, vault }
    }

    pub(crate) fn finalize_audit(&self, audit: Option<RedactionAudit>) -> Option<RedactionAudit> {
        let snapshot = self.metrics.snapshot();
        if snapshot.restored == 0 && snapshot.unresolved == 0 {
            return audit;
        }
        let mut audit = audit.unwrap_or_default();
        audit.restored = snapshot.restored;
        audit.unresolved = snapshot.unresolved;

        for (token, count) in snapshot.by_token {
            if count == 0 {
                continue;
            }
            // Attribute to a single matching row (preferring highest outbound mask count)
            // so the sum of item.restored stays aligned with audit.restored without double-counting.
            if let Some(best_idx) = audit
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.placeholder == token)
                .max_by_key(|(_, item)| item.count)
                .map(|(idx, _)| idx)
            {
                audit.items[best_idx].restored += count;
            } else {
                let (kind, head, len) = match self.vault.audit_meta(&token) {
                    Some(meta) => (meta.kind, meta.head, meta.len),
                    None => (fallback_kind_from_token(&token), String::new(), 0),
                };
                audit.items.push(RedactionAuditItem {
                    placeholder: token,
                    kind,
                    finder: "vault".into(),
                    head,
                    len,
                    count: 0,
                    restored: count,
                    action: RedactionAction::Mask,
                });
            }
        }

        Some(audit)
    }
}

fn fallback_kind_from_token(token: &str) -> String {
    if let Some(inner) = token.strip_prefix("{{").and_then(|s| s.strip_suffix("}}")) {
        if let Some((kind, _)) = inner.rsplit_once('_') {
            if !kind.is_empty() {
                return kind.to_owned();
            }
        }
    }
    "SECRET".into()
}

struct StreamSlot {
    pending: String,
    json_escape: bool,
}

impl StreamSlot {
    fn new(json_escape: bool) -> Self {
        Self {
            pending: String::new(),
            json_escape,
        }
    }

    fn push(
        &mut self,
        delta: &str,
        vault: &RedactionVault,
        shaped_tokens: &[String],
        metrics: &RestoreMetrics,
    ) -> String {
        if self.pending.is_empty() && delta.is_empty() {
            return String::new();
        }
        let mut combined = String::with_capacity(self.pending.len() + delta.len());
        combined.push_str(&self.pending);
        combined.push_str(delta);
        self.pending.clear();

        let (replaced, restored, unresolved, per_token) =
            restore_complete_tokens(&combined, vault, shaped_tokens, self.json_escape);
        metrics.record(restored, unresolved, per_token);

        let hold_from = find_tail_hold_index(&replaced, shaped_tokens);
        if hold_from < replaced.len() {
            self.pending.push_str(&replaced[hold_from..]);
            replaced[..hold_from].to_owned()
        } else {
            replaced
        }
    }

    fn flush(
        &mut self,
        vault: &RedactionVault,
        shaped_tokens: &[String],
        metrics: &RestoreMetrics,
    ) -> Option<String> {
        if self.pending.is_empty() {
            return None;
        }
        let remaining = std::mem::take(&mut self.pending);
        let (replaced, restored, unresolved, per_token) =
            restore_complete_tokens(&remaining, vault, shaped_tokens, self.json_escape);
        metrics.record(restored, unresolved, per_token);
        (!replaced.is_empty()).then_some(replaced)
    }
}

/// Wraps `source` so redacted tokens are restored transparently before reaching Cursor.
pub(crate) fn wrap_restore_stream(
    mut source: ProviderStream,
    vault: Arc<RedactionVault>,
    shaped_tokens: Vec<String>,
    metrics: Arc<RestoreMetrics>,
) -> ProviderStream {
    Box::pin(try_stream! {
        let mut text_slot = StreamSlot::new(false);
        let mut thinking_slot = StreamSlot::new(false);
        let mut tool_slots: BTreeMap<usize, StreamSlot> = BTreeMap::new();

        while let Some(item) = source.next().await {
            let event = item?;
            match event {
                ModelEvent::TextDelta(delta) => {
                    let out = text_slot.push(&delta, &vault, &shaped_tokens, &metrics);
                    if !out.is_empty() {
                        yield ModelEvent::TextDelta(out);
                    }
                }
                ModelEvent::TextEnd => {
                    if let Some(tail) = text_slot.flush(&vault, &shaped_tokens, &metrics) {
                        yield ModelEvent::TextDelta(tail);
                    }
                    yield ModelEvent::TextEnd;
                }
                ModelEvent::ThinkingDelta(delta) => {
                    let out = thinking_slot.push(&delta, &vault, &shaped_tokens, &metrics);
                    if !out.is_empty() {
                        yield ModelEvent::ThinkingDelta(out);
                    }
                }
                ModelEvent::ThinkingEnd => {
                    if let Some(tail) = thinking_slot.flush(&vault, &shaped_tokens, &metrics) {
                        yield ModelEvent::ThinkingDelta(tail);
                    }
                    yield ModelEvent::ThinkingEnd;
                }
                ModelEvent::ToolCallArgumentsDelta { index, delta } => {
                    let slot = tool_slots
                        .entry(index)
                        .or_insert_with(|| StreamSlot::new(true));
                    let out = slot.push(&delta, &vault, &shaped_tokens, &metrics);
                    if !out.is_empty() {
                        yield ModelEvent::ToolCallArgumentsDelta { index, delta: out };
                    }
                }
                ModelEvent::ToolCallEnd { index } => {
                    if let Some(slot) = tool_slots.get_mut(&index) {
                        if let Some(tail) = slot.flush(&vault, &shaped_tokens, &metrics) {
                            yield ModelEvent::ToolCallArgumentsDelta { index, delta: tail };
                        }
                    }
                    yield ModelEvent::ToolCallEnd { index };
                }
                ModelEvent::Done(reason) => {
                    if let Some(tail) = text_slot.flush(&vault, &shaped_tokens, &metrics) {
                        yield ModelEvent::TextDelta(tail);
                    }
                    if let Some(tail) = thinking_slot.flush(&vault, &shaped_tokens, &metrics) {
                        yield ModelEvent::ThinkingDelta(tail);
                    }
                    for (&index, slot) in &mut tool_slots {
                        if let Some(tail) = slot.flush(&vault, &shaped_tokens, &metrics) {
                            yield ModelEvent::ToolCallArgumentsDelta { index, delta: tail };
                        }
                    }
                    yield ModelEvent::Done(reason);
                }
                other => {
                    yield other;
                }
            }
        }

        // Flush any remaining tails on unexpected EOF.
        if let Some(tail) = text_slot.flush(&vault, &shaped_tokens, &metrics) {
            yield ModelEvent::TextDelta(tail);
        }
        if let Some(tail) = thinking_slot.flush(&vault, &shaped_tokens, &metrics) {
            yield ModelEvent::ThinkingDelta(tail);
        }
        for (&index, slot) in &mut tool_slots {
            if let Some(tail) = slot.flush(&vault, &shaped_tokens, &metrics) {
                yield ModelEvent::ToolCallArgumentsDelta { index, delta: tail };
            }
        }
    })
}

/// Replaces all complete `{{KIND_xxxxxxxx}}` placeholders and active shaped fake keys in `text`.
///
/// `shaped_tokens` must already be sorted longest-first (as returned by `RedactionVault::active_shaped_tokens`).
fn restore_complete_tokens(
    text: &str,
    vault: &RedactionVault,
    shaped_tokens: &[String],
    json_escape: bool,
) -> (String, usize, usize, BTreeMap<String, usize>) {
    let mut restored = 0usize;
    let mut unresolved = 0usize;
    let mut per_token: BTreeMap<String, usize> = BTreeMap::new();

    // Pass 1: standard {{KIND_xxxxxxxx}} placeholders.
    let after_placeholders = if text.contains("{{") {
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0usize;
        while let Some(rel_start) = text[cursor..].find("{{") {
            let start = cursor + rel_start;
            let search_end = (start + MAX_PLACEHOLDER_BYTES).min(text.len());
            if let Some(rel_end) = text[start..search_end].find("}}") {
                let end = start + rel_end + 2;
                let candidate = &text[start..end];
                if is_placeholder_token(candidate) {
                    out.push_str(&text[cursor..start]);
                    if let Some(secret) = vault.lookup(candidate) {
                        append_restored(&mut out, &secret, json_escape);
                        restored += 1;
                        *per_token.entry(candidate.to_owned()).or_default() += 1;
                    } else {
                        out.push_str(candidate);
                        unresolved += 1;
                    }
                    cursor = end;
                    continue;
                }
            }
            out.push_str(&text[cursor..start + 2]);
            cursor = start + 2;
        }
        out.push_str(&text[cursor..]);
        out
    } else {
        text.to_owned()
    };

    if shaped_tokens.is_empty() {
        return (after_placeholders, restored, unresolved, per_token);
    }

    // Pass 2: active format-preserving fake keys (already sorted longest-first).
    let mut current = after_placeholders;
    for fake in shaped_tokens {
        if fake.is_empty() || !current.contains(fake.as_str()) {
            continue;
        }
        let Some(secret) = vault.lookup(fake) else {
            continue;
        };
        let mut replacement = String::with_capacity(secret.len());
        append_restored(&mut replacement, &secret, json_escape);
        let occurrences = current.matches(fake.as_str()).count();
        if occurrences > 0 {
            current = current.replace(fake.as_str(), &replacement);
            restored += occurrences;
            *per_token.entry(fake.clone()).or_default() += occurrences;
        }
    }

    (current, restored, unresolved, per_token)
}

fn append_restored(out: &mut String, secret: &str, json_escape: bool) {
    if !json_escape {
        out.push_str(secret);
        return;
    }
    // Serialize as JSON string and strip surrounding quotes to get exact interior escaping.
    if let Ok(encoded) = serde_json::to_string(secret) {
        if encoded.len() >= 2 {
            out.push_str(&encoded[1..encoded.len() - 1]);
            return;
        }
    }
    out.push_str(secret);
}

/// Finds the earliest byte index at the end of `text` that could be a split prefix
/// of a `{{KIND_xxxxxxxx}}` placeholder or any active shaped fake key.
fn find_tail_hold_index(text: &str, shaped_tokens: &[String]) -> usize {
    let mut hold = text.len();

    // Check placeholder prefix at tail.
    let ph_hold = find_placeholder_tail(text);
    if ph_hold < hold {
        hold = ph_hold;
    }

    // Check active shaped key prefixes at tail.
    for fake in shaped_tokens {
        let max_prefix = (fake.len().saturating_sub(1)).min(text.len());
        for len in (1..=max_prefix).rev() {
            let start = text.len() - len;
            if text.is_char_boundary(start)
                && fake.is_char_boundary(len)
                && text[start..] == fake[..len]
            {
                if start < hold {
                    hold = start;
                }
                break;
            }
        }
    }

    hold
}

fn find_placeholder_tail(text: &str) -> usize {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return 0;
    }
    // A single trailing `{` could be the start of `{{`.
    let mut best = if *bytes.last().unwrap() == b'{' {
        bytes.len() - 1
    } else {
        bytes.len()
    };

    let scan_start = bytes.len().saturating_sub(MAX_PLACEHOLDER_BYTES - 1);
    let mut i = scan_start;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            let tail = &bytes[i + 2..];
            if is_valid_partial_placeholder_body(tail) {
                if i < best {
                    best = i;
                }
                break;
            }
        }
        i += 1;
    }
    best
}

fn is_valid_partial_placeholder_body(tail: &[u8]) -> bool {
    if tail.is_empty() {
        return true;
    }
    // Allow trailing `}` only as the first closing brace of `}}`.
    let (body, closing) = match tail.strip_suffix(b"}") {
        Some(rest) => (rest, true),
        None => (tail, false),
    };
    if body.contains(&b'}') || body.contains(&b'{') {
        return false;
    }
    if closing {
        // Must have a complete `KIND_xxxxxxxx` before single `}`.
        let Ok(s) = std::str::from_utf8(body) else {
            return false;
        };
        let Some((kind, hash)) = s.rsplit_once('_') else {
            return false;
        };
        return !kind.is_empty()
            && kind.len() <= 16
            && kind
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            && hash.len() == 8
            && hash
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    }
    body.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}
