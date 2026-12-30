use super::{ModelConfig, ProxySettingsSecret, REDACTED};
use base64::{engine::general_purpose::STANDARD, Engine};
use regex::Regex;
use std::{collections::BTreeSet, sync::OnceLock};
pub(super) struct SecretRedactor {
    /// Longest first so a shared prefix cannot leave a suffix of another loaded secret behind.
    secrets: Vec<String>,
}

impl SecretRedactor {
    pub(super) fn from_configuration(
        models: &[ModelConfig],
        model_keys: &[String],
        external_key: &str,
        proxy: &ProxySettingsSecret,
    ) -> Self {
        let mut values = model_keys.to_vec();
        for model in models {
            // Include disabled headers as well: previous requests may already have logged them.
            if let Some(headers) = model.custom_headers.as_object() {
                for value in headers.values().filter_map(serde_json::Value::as_str) {
                    values.push(value.to_owned());
                    // Custom auth schemes can use any name, not only Bearer or Basic.
                    if let Some((_, token)) = value.split_once(char::is_whitespace) {
                        values.push(token.trim().to_owned());
                    }
                }
            }
            collect_url_secrets(&model.base_url, &mut values);
        }
        values.push(external_key.to_owned());
        values.push(proxy.password.clone());
        values.push(proxy.username.clone());
        if !proxy.password.is_empty() {
            values.push(format!("{}:{}", proxy.username, proxy.password));
        }
        collect_url_secrets(&proxy.address, &mut values);
        Self::new(values)
    }

    pub(super) fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut secrets = BTreeSet::new();
        for value in values.into_iter().filter(|value| !value.is_empty()) {
            secrets.insert(value.clone());
            // Credentials can be rendered as JSON strings, percent escapes or Basic auth.
            if let Ok(quoted) = serde_json::to_string(&value) {
                secrets.insert(quoted[1..quoted.len() - 1].to_owned());
            }
            let encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
            secrets.insert(encoded.clone());
            secrets.insert(lowercase_percent_escapes(&encoded));
            secrets.insert(STANDARD.encode(value.as_bytes()));
        }
        let mut secrets: Vec<_> = secrets.into_iter().collect();
        secrets.sort_by_key(|value| std::cmp::Reverse(value.len()));
        Self { secrets }
    }

    pub(super) fn redact(&self, value: &str) -> String {
        let mut value = value.to_owned();
        for secret in &self.secrets {
            value = value.replace(secret, REDACTED);
        }
        for (pattern, replacement) in redaction_patterns() {
            value = pattern.replace_all(&value, *replacement).into_owned();
        }
        value
    }
}

fn lowercase_percent_escapes(value: &str) -> String {
    // Preserve case in the secret itself while accepting either hexadecimal escape spelling.
    let mut output = value.as_bytes().to_vec();
    for index in 0..output.len().saturating_sub(2) {
        if output[index] == b'%' {
            output[index + 1].make_ascii_lowercase();
            output[index + 2].make_ascii_lowercase();
        }
    }
    String::from_utf8(output).expect("URL encoding is ASCII")
}

fn collect_url_secrets(value: &str, output: &mut Vec<String>) {
    let Ok(url) = url::Url::parse(value) else {
        return;
    };
    output.push(url.username().to_owned());
    if let Some(password) = url.password() {
        output.push(password.to_owned());
    }
    output.extend(url.query_pairs().map(|(_, value)| value.into_owned()));
}

fn redaction_patterns() -> &'static [(Regex, &'static str)] {
    static PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    PATTERNS.get_or_init(|| vec![
        (Regex::new(r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----").unwrap(), REDACTED),
        (Regex::new(r"(?i)((?:https?|socks5h?)://)[^/\s@]+@").unwrap(), "$1[REDACTED]@"),
        (Regex::new(r"(?i)\b(?:bearer|basic)\s+[a-z0-9._~+/=\-]+").unwrap(), REDACTED),
        // Custom provider headers and arbitrary API key names are not limited to x-api-key.
        (Regex::new(r#"(?i)(["']?[a-z0-9_.-]*(?:key|auth|token|password|passwd|secret|credential|cookie|session|signature)[a-z0-9_.-]*["']?\s*[:=]\s*)(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^,;\r\n}\]]+)"#).unwrap(), "$1[REDACTED]"),
        (Regex::new(r"\b(?:sk-[a-zA-Z0-9_-]{6,}|rk-[a-zA-Z0-9_-]{6,}|AIza[a-zA-Z0-9_-]{12,}|ghp_[a-zA-Z0-9]{12,}|github_pat_[a-zA-Z0-9_]{12,})").unwrap(), REDACTED),
    ])
}

pub(super) fn hide_home(note: &str, home: Option<&std::path::Path>) -> String {
    let Some(path) = home.and_then(|p| p.to_str()).filter(|s| s.len() > 1) else {
        return note.to_owned();
    };
    let normalized = path.replace('\\', "/");
    let variants = [
        normalized.replace('/', r"\/"),
        normalized.replace('/', r"\\"),
        normalized.replace('/', r"\"),
        normalized,
    ];
    let pattern = variants
        .iter()
        .map(|s| regex::escape(s))
        .collect::<Vec<_>>()
        .join("|");
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
        .map(|re| re.replace_all(note, "~").into_owned())
        .unwrap_or_default()
}
