//! Process-scoped deterministic HMAC vault and multi-turn `known` recall index.
//!
//! Secret values live strictly in bounded memory; nothing in `RedactionVault`
//! is ever serialized to disk or written into SQLite.
use std::collections::{HashMap, VecDeque};

use aws_lc_rs::{hmac, rand};
use parking_lot::RwLock;

use super::{
    rules::{Finder, Span},
    shape,
};

const MAX_VAULT_ENTRIES: usize = 50_000;
const MIN_KNOWN_BYTES: usize = 8;

#[derive(Clone, Debug)]
struct KnownEntry {
    value: String,
    kind: String,
    is_secret: bool,
}

#[derive(Default)]
struct VaultState {
    token_to_value: HashMap<String, String>,
    order: VecDeque<String>,
    /// Multi-turn recall index keyed by first `MIN_KNOWN_BYTES` bytes of secret value.
    known_by_head: HashMap<[u8; MIN_KNOWN_BYTES], Vec<KnownEntry>>,
}

pub(crate) struct RedactionVault {
    hmac_key: hmac::Key,
    state: RwLock<VaultState>,
}

impl RedactionVault {
    /// Creates a fresh vault with a cryptographically random 32-byte process HMAC key.
    pub(crate) fn new() -> Self {
        let mut raw = [0u8; 32];
        rand::fill(&mut raw).expect("OS CSPRNG must fill HMAC key");
        Self::from_key_bytes(&raw)
    }

    pub(crate) fn from_key_bytes(raw: &[u8; 32]) -> Self {
        Self {
            hmac_key: hmac::Key::new(hmac::HMAC_SHA256, raw),
            state: RwLock::new(VaultState::default()),
        }
    }

    /// Deterministically creates or reuses a replacement token for `(kind, value)`
    /// and stores `token -> value` in bounded memory.
    ///
    /// Returns `(replacement_token, is_shaped_fake_key)`.
    pub(crate) fn issue_token(
        &self,
        kind: &str,
        value: &str,
        is_secret: bool,
        shape_secrets: bool,
        record_known: bool,
    ) -> (String, bool) {
        let (token, is_shaped) = if shape_secrets && is_secret {
            match shape::make_shaped_key(&self.hmac_key, value) {
                Some(shaped) => (shaped, true),
                None => (self.placeholder(kind, value), false),
            }
        } else {
            (self.placeholder(kind, value), false)
        };

        let mut state = self.state.write();
        if !state.token_to_value.contains_key(&token) {
            if state.order.len() >= MAX_VAULT_ENTRIES {
                if let Some(evicted_token) = state.order.pop_front() {
                    if let Some(evicted_val) = state.token_to_value.remove(&evicted_token) {
                        remove_known(&mut state.known_by_head, &evicted_val);
                    }
                }
            }
            state.token_to_value.insert(token.clone(), value.to_owned());
            state.order.push_back(token.clone());
        }

        if record_known && kind != "TERM" && value.len() >= MIN_KNOWN_BYTES {
            insert_known(&mut state.known_by_head, value, kind, is_secret);
        }

        (token, is_shaped)
    }

    pub(crate) fn lookup(&self, token: &str) -> Option<String> {
        self.state.read().token_to_value.get(token).cloned()
    }

    /// Scans `text` for previously masked values (`>= 8` bytes) that may appear
    /// without their original contextual prefix on subsequent conversation turns.
    pub(super) fn find_known_spans(&self, text: &str, out: &mut Vec<Span>) {
        let bytes = text.as_bytes();
        if bytes.len() < MIN_KNOWN_BYTES {
            return;
        }
        let state = self.state.read();
        if state.known_by_head.is_empty() {
            return;
        }

        let mut i = 0;
        while i + MIN_KNOWN_BYTES <= bytes.len() {
            let head: [u8; MIN_KNOWN_BYTES] = bytes[i..i + MIN_KNOWN_BYTES]
                .try_into()
                .expect("slice length equals MIN_KNOWN_BYTES");
            if let Some(entries) = state.known_by_head.get(&head) {
                if let Some(best) = entries
                    .iter()
                    .filter(|entry| {
                        let end = i + entry.value.len();
                        end <= bytes.len()
                            && text.is_char_boundary(i)
                            && text.is_char_boundary(end)
                            && text[i..end] == entry.value
                    })
                    .max_by_key(|entry| entry.value.len())
                {
                    let end = i + best.value.len();
                    out.push(Span {
                        start: i,
                        end,
                        kind: best.kind.clone(),
                        finder: Finder::Known,
                        is_secret: best.is_secret,
                    });
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
    }

    fn placeholder(&self, kind: &str, value: &str) -> String {
        let mut ctx = hmac::Context::with_key(&self.hmac_key);
        ctx.update(b"crbyok-placeholder:");
        ctx.update(kind.as_bytes());
        ctx.update(b":");
        ctx.update(value.as_bytes());
        let tag = ctx.sign();
        let hash = hex::encode(&tag.as_ref()[..4]);
        format!("{{{{{kind}_{hash}}}}}")
    }
}

fn insert_known(
    map: &mut HashMap<[u8; MIN_KNOWN_BYTES], Vec<KnownEntry>>,
    value: &str,
    kind: &str,
    is_secret: bool,
) {
    let head: [u8; MIN_KNOWN_BYTES] = value.as_bytes()[..MIN_KNOWN_BYTES]
        .try_into()
        .expect("value length >= MIN_KNOWN_BYTES");
    let bucket = map.entry(head).or_default();
    if let Some(existing) = bucket.iter_mut().find(|e| e.value == value) {
        // Stable tie-breaker so the same kind always wins.
        if kind < existing.kind.as_str() {
            existing.kind = kind.to_owned();
            existing.is_secret = is_secret;
        }
        return;
    }
    bucket.push(KnownEntry {
        value: value.to_owned(),
        kind: kind.to_owned(),
        is_secret,
    });
}

fn remove_known(map: &mut HashMap<[u8; MIN_KNOWN_BYTES], Vec<KnownEntry>>, value: &str) {
    if value.len() < MIN_KNOWN_BYTES {
        return;
    }
    let head: [u8; MIN_KNOWN_BYTES] = value.as_bytes()[..MIN_KNOWN_BYTES]
        .try_into()
        .expect("value length >= MIN_KNOWN_BYTES");
    if let Some(bucket) = map.get_mut(&head) {
        bucket.retain(|e| e.value != value);
        if bucket.is_empty() {
            map.remove(&head);
        }
    }
}
