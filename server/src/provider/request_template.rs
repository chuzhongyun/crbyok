//! Renders per-invocation placeholders in user-configured provider request values.
use chrono::Utc;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::header_presets::{cached_host_environment, installation_id, HostHeaderEnvironment};

const DEFAULT_MODEL_PLACEHOLDER: &str = "gpt-5.2-codex";
const DEFAULT_CONNECT_TIMEOUT_MS: &str = "30000";

pub(crate) struct TemplateContext<'a> {
    pub session_id: String,
    pub thread_id: String,
    pub context_window_id: String,
    pub request_id: String,
    pub turn_id: String,
    pub installation_id: String,
    pub amzn_trace_id: String,
    pub cursor_checksum: String,
    pub timestamp_ms: String,
    pub connect_timeout_ms: String,
    pub model: String,
    pub host: &'a HostHeaderEnvironment,
}

impl<'a> TemplateContext<'a> {
    pub(crate) fn for_request(conversation_id: &str, model_id: Option<&str>) -> Self {
        Self::with_host(conversation_id, model_id, cached_host_environment())
    }

    pub(crate) fn with_host(
        conversation_id: &str,
        model_id: Option<&str>,
        host: &'a HostHeaderEnvironment,
    ) -> Self {
        let session_id = if conversation_id.trim().is_empty() {
            Uuid::new_v4().to_string()
        } else {
            conversation_id.to_owned()
        };
        let thread_id = if Uuid::parse_str(&session_id).is_ok() {
            session_id.clone()
        } else {
            deterministic_uuid(&session_id, "thread")
        };
        let context_window_id = deterministic_uuid(&session_id, "context_window");
        let request_id = Uuid::new_v4().to_string();
        let turn_id = Uuid::new_v4().to_string();
        let now = Utc::now();
        let amzn_trace_id = format!(
            "Root=1-{:08x}-{}",
            now.timestamp().max(0) as u64,
            &Uuid::new_v4().simple().to_string()[..24]
        );
        let cursor_checksum = generate_cursor_checksum(&request_id);
        let model = sanitize_json_scalar(
            model_id
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(DEFAULT_MODEL_PLACEHOLDER),
        );

        Self {
            session_id,
            thread_id,
            context_window_id,
            request_id,
            turn_id,
            installation_id: installation_id().to_owned(),
            amzn_trace_id,
            cursor_checksum,
            timestamp_ms: now.timestamp_millis().to_string(),
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS.to_owned(),
            model,
            host,
        }
    }

    fn render_str(&self, input: &str) -> String {
        if !input.contains("{{") {
            return input.to_owned();
        }
        let mut out = input.to_owned();
        let replacements: [(&str, &str); 23] = [
            ("{{SessionId}}", &self.session_id),
            ("{{session_id}}", &self.session_id),
            ("{{thread_id}}", &self.thread_id),
            ("{{context_window_id}}", &self.context_window_id),
            ("{{request_id}}", &self.request_id),
            ("{{turn_id}}", &self.turn_id),
            ("{{installation_id}}", &self.installation_id),
            ("{{amzn_trace_id}}", &self.amzn_trace_id),
            ("{{cursor_checksum}}", &self.cursor_checksum),
            ("{{timestamp_ms}}", &self.timestamp_ms),
            ("{{turn_started_at_unix_ms}}", &self.timestamp_ms),
            ("{{connect_timeout_ms}}", &self.connect_timeout_ms),
            ("{{model}}", &self.model),
            ("{{os}}", self.host.os),
            ("{{arch}}", &self.host.arch),
            ("{{stainless_os}}", self.host.stainless_os()),
            ("{{stainless_arch}}", self.host.stainless_arch()),
            ("{{os_version}}", &self.host.os_version),
            ("{{timezone}}", &self.host.timezone),
            ("{{cursor_version}}", &self.host.cursor_version),
            ("{{claude_version}}", &self.host.claude_version),
            ("{{codex_version}}", &self.host.codex_version),
            ("{{node_version}}", &self.host.node_version),
        ];
        for (needle, value) in replacements {
            if out.contains(needle) {
                out = out.replace(needle, value);
            }
        }
        out
    }
}

fn deterministic_uuid(seed: &str, scope: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(scope.as_bytes());
    hasher.update(b":");
    hasher.update(seed.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // Set UUID v4 / RFC 4122 variant bits so downstream validators accept it.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes).to_string()
}

fn generate_cursor_checksum(seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hasher.update(Uuid::new_v4().as_bytes());
    hex::encode(hasher.finalize())
}

fn sanitize_json_scalar(value: &str) -> String {
    value.replace(['\\', '"', '\r', '\n'], "")
}

pub(super) fn render_json_strings(
    value: &serde_json::Value,
    conversation_id: &str,
) -> serde_json::Value {
    let ctx = TemplateContext::for_request(conversation_id, None);
    render_json_strings_with_context(value, &ctx)
}

pub(super) fn render_json_strings_with_context(
    value: &serde_json::Value,
    ctx: &TemplateContext<'_>,
) -> serde_json::Value {
    match value {
        serde_json::Value::String(value) => serde_json::Value::String(ctx.render_str(value)),
        serde_json::Value::Array(values) => serde_json::Value::Array(
            values
                .iter()
                .map(|value| render_json_strings_with_context(value, ctx))
                .collect(),
        ),
        serde_json::Value::Object(values) => serde_json::Value::Object(
            values
                .iter()
                .map(|(name, value)| (name.clone(), render_json_strings_with_context(value, ctx)))
                .collect(),
        ),
        value => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::header_presets::build_presets;

    fn test_host() -> HostHeaderEnvironment {
        HostHeaderEnvironment {
            os: "macos",
            arch: "x86_64".into(),
            os_version: "15.7.9".into(),
            timezone: "Asia/Singapore".into(),
            cursor_version: "2.5.1".into(),
            claude_version: "2.1.330".into(),
            codex_version: "0.166.0-alpha.5.1".into(),
            node_version: "v22.23.4".into(),
        }
    }

    #[test]
    fn renders_session_id_in_nested_json_string_values() {
        let template = serde_json::json!({
            "session": "{{SessionId}}",
            "nested": {
                "label": "conversation={{SessionId}}/{{SessionId}}",
                "values": ["{{SessionId}}", 42, true, null]
            }
        });

        assert_eq!(
            render_json_strings(&template, "cursor-conversation-id"),
            serde_json::json!({
                "session": "cursor-conversation-id",
                "nested": {
                    "label": "conversation=cursor-conversation-id/cursor-conversation-id",
                    "values": ["cursor-conversation-id", 42, true, null]
                }
            })
        );
    }

    #[test]
    fn leaves_json_property_names_and_unrelated_strings_unchanged() {
        let template = serde_json::json!({
            "{{SessionId}}": "literal",
            "other": "{{sessionId}}"
        });

        assert_eq!(
            render_json_strings(&template, "cursor-conversation-id"),
            template
        );
    }

    #[test]
    fn renders_codex_preset_into_valid_json_metadata_with_dynamic_per_request_ids() {
        let host = test_host();
        let presets = build_presets(&host);
        let codex = presets.iter().find(|p| p.id == "codex").unwrap();
        let raw_headers: serde_json::Map<String, serde_json::Value> = codex
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
            .collect();
        let template = serde_json::Value::Object(raw_headers);

        let ctx1 = TemplateContext::with_host("conv-123", Some("gpt-5.3-codex"), &host);
        let ctx2 = TemplateContext::with_host("conv-123", Some("gpt-5.3-codex"), &host);
        let rendered1 = render_json_strings_with_context(&template, &ctx1);
        let rendered2 = render_json_strings_with_context(&template, &ctx2);

        // Session-scoped IDs remain stable across turns in the same conversation.
        assert_eq!(rendered1["session-id"], "conv-123");
        assert_eq!(rendered1["thread-id"], rendered2["thread-id"]);
        assert_eq!(rendered1["x-codex-window-id"], "conv-123:0");
        // Per-request IDs rotate every call.
        assert_ne!(
            rendered1["x-client-request-id"],
            rendered2["x-client-request-id"]
        );

        let meta_str = rendered1["x-codex-turn-metadata"].as_str().unwrap();
        assert!(
            !meta_str.contains("{{"),
            "unresolved placeholder in {meta_str}"
        );
        let meta: serde_json::Value = serde_json::from_str(meta_str).unwrap();
        assert_eq!(meta["session_id"], "conv-123");
        assert_eq!(meta["model"], "gpt-5.3-codex");
        assert!(meta["turn_started_at_unix_ms"].as_i64().unwrap() > 0);
        assert!(Uuid::parse_str(meta["installation_id"].as_str().unwrap()).is_ok());
        assert!(Uuid::parse_str(meta["turn_id"].as_str().unwrap()).is_ok());
    }

    #[test]
    fn renders_host_and_trace_placeholders() {
        let host = test_host();
        let template = serde_json::json!({
            "x-cursor-client-os": "{{os}}",
            "x-cursor-client-arch": "{{arch}}",
            "x-cursor-client-version": "{{cursor_version}}",
            "x-cursor-timezone": "{{timezone}}",
            "x-amzn-trace-id": "{{amzn_trace_id}}",
            "x-cursor-checksum": "{{cursor_checksum}}",
            "Connect-Timeout-Ms": "{{connect_timeout_ms}}"
        });
        let ctx = TemplateContext::with_host("conv-1", None, &host);
        let rendered = render_json_strings_with_context(&template, &ctx);
        assert_eq!(rendered["x-cursor-client-os"], "macos");
        assert_eq!(rendered["x-cursor-client-arch"], "x86_64");
        assert_eq!(rendered["x-cursor-client-version"], "2.5.1");
        assert_eq!(rendered["x-cursor-timezone"], "Asia/Singapore");
        assert!(rendered["x-amzn-trace-id"]
            .as_str()
            .unwrap()
            .starts_with("Root=1-"));
        assert_eq!(rendered["x-cursor-checksum"].as_str().unwrap().len(), 64);
        assert_eq!(rendered["Connect-Timeout-Ms"], "30000");
    }
}
