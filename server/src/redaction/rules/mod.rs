//! Rule orchestration, allowlist exclusion, and deterministic span resolution.
//!
//! Design inspired by yetone/magpie (MIT License, Copyright (c) 2026 yetone),
//! reimplemented idiomatically in Rust for CR BYOK's typed provider boundary.
pub(super) mod custom;
pub(super) mod personal;
pub(super) mod secrets;

use std::collections::HashSet;

use super::RedactionSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Finder {
    Rule,
    CustomRule,
    Word,
    Known,
    Model,
}

impl Finder {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::CustomRule => "custom_rule",
            Self::Word => "word",
            Self::Known => "known",
            Self::Model => "model",
        }
    }

    pub(super) fn priority(self) -> u8 {
        match self {
            Self::Rule => 5,
            Self::CustomRule => 4,
            Self::Word => 3,
            Self::Known => 2,
            Self::Model => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) kind: String,
    pub(super) finder: Finder,
    pub(super) is_secret: bool,
}

/// Normalizes a kind label into uppercase `[A-Z0-9_]` capped at 16 bytes.
pub(crate) fn normalize_kind_label(raw: &str) -> Option<String> {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else if matches!(ch, '_' | '-' | ' ') && !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
        if out.len() >= 16 {
            break;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    (!out.is_empty()).then_some(out)
}

/// Checks whether a kind name is valid for per-kind action overrides.
pub(crate) fn is_valid_kind_name(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= 16
        && kind
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Collects all rule-based candidate spans for `text` under `settings`.
pub(super) fn collect_rule_spans(text: &str, settings: &RedactionSettings) -> Vec<Span> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    if settings.mask_secrets {
        secrets::find_spans(text, &mut spans);
    }
    if !settings.custom_rules.is_empty() {
        custom::find_custom_rule_spans(text, &settings.custom_rules, &mut spans);
    }
    if !settings.custom_words.is_empty() {
        custom::find_custom_word_spans(
            text,
            &settings.custom_words,
            settings.custom_words_ignore_case,
            settings.custom_words_whole_word,
            &mut spans,
        );
    }
    if settings.mask_personal {
        personal::find_spans(text, settings.local_model_enabled, &mut spans);
    }
    spans
}

/// Resolves overlapping candidate spans deterministically and applies allowlist exclusion.
pub(super) fn resolve_spans(text: &str, mut spans: Vec<Span>, allowlist: &[String]) -> Vec<Span> {
    if spans.is_empty() {
        return spans;
    }
    let allow: HashSet<String> = allowlist
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    spans.retain(|s| {
        if s.start >= s.end || s.end > text.len() {
            return false;
        }
        if !text.is_char_boundary(s.start) || !text.is_char_boundary(s.end) {
            return false;
        }
        let value = &text[s.start..s.end];
        if is_placeholder_token(value) {
            return false;
        }
        if !allow.is_empty() && allow.contains(&value.to_ascii_lowercase()) {
            return false;
        }
        true
    });

    // Higher priority first, then longer span, then earlier start, then lexical kind.
    spans.sort_by(|a, b| {
        b.finder
            .priority()
            .cmp(&a.finder.priority())
            .then_with(|| (b.end - b.start).cmp(&(a.end - a.start)))
            .then_with(|| a.start.cmp(&b.start))
            .then_with(|| a.kind.cmp(&b.kind))
    });

    let mut chosen: Vec<Span> = Vec::with_capacity(spans.len());
    for candidate in spans {
        let overlaps = chosen
            .iter()
            .any(|existing| candidate.start < existing.end && existing.start < candidate.end);
        if !overlaps {
            chosen.push(candidate);
        }
    }
    chosen.sort_by_key(|s| s.start);
    chosen
}

pub(super) fn is_placeholder_token(value: &str) -> bool {
    let Some(inner) = value.strip_prefix("{{").and_then(|s| s.strip_suffix("}}")) else {
        return false;
    };
    let Some((kind, hash)) = inner.rsplit_once('_') else {
        return false;
    };
    is_valid_kind_name(kind)
        && hash.len() == 8
        && hash
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub(super) fn is_word_boundary(text: &str, start: usize, end: usize) -> bool {
    let left_ok = text[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !is_ident_char(c));
    let right_ok = text[end..].chars().next().is_none_or(|c| !is_ident_char(c));
    left_ok && right_ok
}

pub(super) fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
