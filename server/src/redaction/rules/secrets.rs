//! Built-in high-confidence detectors for API keys, private keys, JWTs,
//! URI credentials, and contextual secret assignments.
use std::sync::OnceLock;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use regex::Regex;

use super::{is_word_boundary, Finder, Span};

struct SecretPattern {
    kind: &'static str,
    regex: Regex,
    /// Capture group index containing the value to mask (0 = full match).
    group: usize,
}

fn secret_patterns() -> &'static [SecretPattern] {
    static PATTERNS: OnceLock<Vec<SecretPattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let defs: &[(&str, &str, usize)] = &[
            // PEM private key blocks (multi-line)
            (
                "PRIVATE_KEY",
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\r\n]+.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
                0,
            ),
            // Well-known vendor API keys & tokens
            (
                "API_KEY",
                r"\b(?:sk-ant-api03-|sk-ant-oat01-|sk-ant-admin01-|sk-proj-|sk-svcacct-|sk-or-v1-|sk-live-|sk-test-|rk_live_|rk_test_|pk_live_|pk_test_|sk_live_|sk_test_)[A-Za-z0-9_\-]{16,}\b",
                0,
            ),
            (
                "API_KEY",
                r"\bsk-[A-Za-z0-9_\-]{20,}\b",
                0,
            ),
            (
                "API_KEY",
                r"\b(?:AIza[0-9A-Za-z_\-]{35}|gsk_[A-Za-z0-9]{20,}|pplx-[A-Za-z0-9]{24,}|xai-[A-Za-z0-9_\-]{20,}|hf_[A-Za-z0-9]{20,}|r8_[A-Za-z0-9]{20,})\b",
                0,
            ),
            (
                "TOKEN",
                r"\b(?:ghp_[A-Za-z0-9]{30,}|gho_[A-Za-z0-9]{30,}|ghu_[A-Za-z0-9]{30,}|ghs_[A-Za-z0-9]{30,}|ghr_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|glpat-[A-Za-z0-9_\-]{20,}|npm_[A-Za-z0-9]{30,}|xox[baprs]-[0-9A-Za-z\-]{18,}|pypi-[A-Za-z0-9_\-]{32,}|sbp_[A-Za-z0-9]{30,}|dop_v1_[a-f0-9]{64})\b",
                0,
            ),
            (
                "API_KEY",
                r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
                0,
            ),
            // Authorization: Bearer <token>
            (
                "TOKEN",
                r#"(?i)\bBearer[ \t]+([A-Za-z0-9._~+/=-]{20,})\b"#,
                1,
            ),
            // URI embedded credentials: scheme://user:password@host (mask password only)
            (
                "PASSWORD",
                r#"[a-zA-Z][a-zA-Z0-9+.\-]{1,15}://[^/\s:@"'`]{1,64}:([^/\s@"'`]{4,128})@[^\s"'`]+"#,
                1,
            ),
            // Contextual env / config / JSON assignments (mask value only, preserve key)
            (
                "SECRET",
                r#"(?i)(?:\b(?:api[_-]?key|secret[_-]?key|access[_-]?token|auth[_-]?token|refresh[_-]?token|client[_-]?secret|private[_-]?key|signing[_-]?secret|webhook[_-]?secret|bot[_-]?token|db[_-]?password|database[_-]?password|redis[_-]?password|passwd|password)\b["']?\s*[:=]\s*["']?)([A-Za-z0-9!@#$%^&*._~+/=\-]{8,256})"#,
                1,
            ),
        ];
        defs.iter()
            .map(|(kind, pattern, group)| SecretPattern {
                kind,
                regex: Regex::new(pattern).expect("built-in secret regex must compile"),
                group: *group,
            })
            .collect()
    })
}

fn jwt_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b(eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,})\b")
            .expect("jwt regex must compile")
    })
}

pub(super) fn find_spans(text: &str, out: &mut Vec<Span>) {
    for pattern in secret_patterns() {
        for caps in pattern.regex.captures_iter(text) {
            let Some(m) = caps.get(pattern.group) else {
                continue;
            };
            let value = m.as_str();
            if pattern.kind == "SECRET" && is_benign_placeholder(value) {
                continue;
            }
            if pattern.kind == "PASSWORD" && is_benign_placeholder(value) {
                continue;
            }
            if pattern.group == 0
                && pattern.kind != "PRIVATE_KEY"
                && !is_word_boundary(text, m.start(), m.end())
            {
                continue;
            }
            out.push(Span {
                start: m.start(),
                end: m.end(),
                kind: pattern.kind.to_owned(),
                finder: Finder::Rule,
                is_secret: true,
            });
        }
    }

    for m in jwt_regex().find_iter(text) {
        if is_valid_jwt_header(m.as_str()) {
            out.push(Span {
                start: m.start(),
                end: m.end(),
                kind: "TOKEN".to_owned(),
                finder: Finder::Rule,
                is_secret: true,
            });
        }
    }
}

fn is_valid_jwt_header(token: &str) -> bool {
    let Some((header_b64, _)) = token.split_once('.') else {
        return false;
    };
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(header_b64) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    val.as_object()
        .is_some_and(|obj| obj.contains_key("alg") || obj.contains_key("typ"))
}

fn is_benign_placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true"
            | "false"
            | "null"
            | "none"
            | "undefined"
            | "changeme"
            | "password"
            | "your_api_key"
            | "your-api-key"
            | "your_secret"
            | "your-secret"
            | "your_token"
            | "your-token"
            | "example"
            | "placeholder"
            | "redacted"
            | "********"
            | "xxxxxxxx"
            | "12345678"
    ) {
        return true;
    }
    if lower.starts_with("${")
        || lower.starts_with("$env")
        || lower.starts_with("process.env")
        || lower.starts_with("os.getenv")
        || lower.starts_with("env.")
        || lower.starts_with("<your")
        || lower.starts_with("replace_")
        || lower.starts_with("dummy_")
        || lower.starts_with("mock_")
        || lower.starts_with("test_")
    {
        return true;
    }
    // Reject all-repeated characters like "aaaaaaaa" or "--------".
    if let Some(first) = value.bytes().next() {
        if value.bytes().all(|b| b == first) {
            return true;
        }
    }
    false
}
