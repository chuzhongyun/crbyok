//! User-defined custom words (multi-pattern Aho-Corasick) and custom prefix/regex rules.
use std::{collections::HashMap, sync::OnceLock};

use aho_corasick::{AhoCorasickBuilder, MatchKind};
use parking_lot::Mutex;
use regex::Regex;

use crate::redaction::CustomRedactionRule;

use super::{is_word_boundary, normalize_kind_label, Finder, Span};

const PREFIX_TAIL: &str = r"[A-Za-z0-9._\-+/=]{4,}";

#[derive(Hash, PartialEq, Eq)]
struct RuleKey {
    prefix: String,
    regex: String,
}

fn compiled_rule_cache() -> &'static Mutex<HashMap<RuleKey, Option<Regex>>> {
    static CACHE: OnceLock<Mutex<HashMap<RuleKey, Option<Regex>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn compile_custom_rule(
    rule: &CustomRedactionRule,
) -> std::result::Result<Regex, String> {
    let prefix = rule.prefix.trim();
    let regex = rule.regex.trim();
    if prefix.is_empty() && regex.is_empty() {
        return Err("custom rule requires either prefix or regex".into());
    }
    let pattern = if !prefix.is_empty() {
        format!("{}{}", regex::escape(prefix), PREFIX_TAIL)
    } else {
        regex.to_owned()
    };
    Regex::new(&pattern).map_err(|error| format!("invalid custom rule pattern: {error}"))
}

fn get_or_compile(rule: &CustomRedactionRule) -> Option<Regex> {
    let key = RuleKey {
        prefix: rule.prefix.trim().to_owned(),
        regex: rule.regex.trim().to_owned(),
    };
    let mut cache = compiled_rule_cache().lock();
    if let Some(cached) = cache.get(&key) {
        return cached.clone();
    }
    if cache.len() >= 256 {
        cache.clear();
    }
    let compiled = compile_custom_rule(rule).ok();
    cache.insert(key, compiled.clone());
    compiled
}

pub(super) fn find_custom_rule_spans(
    text: &str,
    rules: &[CustomRedactionRule],
    out: &mut Vec<Span>,
) {
    for rule in rules {
        let Some(re) = get_or_compile(rule) else {
            continue;
        };
        let kind = normalize_kind_label(&rule.label).unwrap_or_else(|| "CUSTOM".to_owned());
        for m in re.find_iter(text) {
            if m.start() < m.end() {
                out.push(Span {
                    start: m.start(),
                    end: m.end(),
                    kind: kind.clone(),
                    finder: Finder::CustomRule,
                    is_secret: true,
                });
            }
        }
    }
}

pub(super) fn find_custom_word_spans(
    text: &str,
    words: &[String],
    ignore_case: bool,
    whole_word: bool,
    out: &mut Vec<Span>,
) {
    let clean: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|w| w.chars().count() >= 2)
        .collect();
    if clean.is_empty() {
        return;
    }
    let Ok(ac) = AhoCorasickBuilder::new()
        .ascii_case_insensitive(ignore_case)
        .match_kind(MatchKind::LeftmostLongest)
        .build(&clean)
    else {
        return;
    };

    for m in ac.find_iter(text) {
        if whole_word && !is_word_boundary(text, m.start(), m.end()) {
            continue;
        }
        out.push(Span {
            start: m.start(),
            end: m.end(),
            kind: "TERM".to_owned(),
            finder: Finder::Word,
            is_secret: false,
        });
    }
}
