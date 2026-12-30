//! Privacy redaction engine for CR BYOK.
//!
//! Provides outbound projection redaction on `ModelInvocation` and streaming
//! restoration on `ModelEvent`, inspired by `yetone/magpie` (MIT License,
//! Copyright (c) 2026 yetone) and natively adapted to CR BYOK's typed provider layer.
mod invocation;
pub(crate) mod local_model;
mod rules;
mod shape;
mod stream;
mod vault;

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};

use crate::{
    model::ModelInvocation, network::NetworkClients, provider::ProviderStream, Error, Result,
};

pub(crate) use invocation::RedactionDecision;
pub use local_model::{LocalModelState, LocalModelStatus};
pub(crate) use stream::RestoreHandle;

const MAX_CUSTOM_WORDS: usize = 200;
const MAX_CUSTOM_WORD_LEN: usize = 256;
const MAX_ALLOWLIST: usize = 200;
const MAX_ALLOWLIST_LEN: usize = 256;
const MAX_CUSTOM_RULES: usize = 50;
const MAX_CUSTOM_RULE_PATTERN_LEN: usize = 256;
const MAX_PREVIEW_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedactionAction {
    #[default]
    Mask,
    Warn,
    Block,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomRedactionRule {
    pub label: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub regex: String,
}

fn default_true() -> bool {
    true
}

fn default_min_score() -> f64 {
    0.8
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RedactionSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub record_audit_log: bool,
    #[serde(default = "default_true")]
    pub mask_secrets: bool,
    #[serde(default)]
    pub mask_personal: bool,
    #[serde(default)]
    pub shape_secrets: bool,
    #[serde(default)]
    pub custom_words: Vec<String>,
    #[serde(default)]
    pub custom_words_ignore_case: bool,
    #[serde(default)]
    pub custom_words_whole_word: bool,
    #[serde(default)]
    pub custom_rules: Vec<CustomRedactionRule>,
    #[serde(default)]
    pub allowlist: Vec<String>,
    #[serde(default)]
    pub actions: BTreeMap<String, RedactionAction>,
    #[serde(default)]
    pub unmasked_providers: Vec<String>,
    #[serde(default)]
    pub sensitive_route_model_id: Option<String>,
    #[serde(default)]
    pub local_model_enabled: bool,
    #[serde(default = "default_min_score")]
    pub local_model_min_score: f64,
}

impl Default for RedactionSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            record_audit_log: true,
            mask_secrets: true,
            mask_personal: false,
            shape_secrets: false,
            custom_words: Vec::new(),
            custom_words_ignore_case: false,
            custom_words_whole_word: false,
            custom_rules: Vec::new(),
            allowlist: Vec::new(),
            actions: BTreeMap::new(),
            unmasked_providers: Vec::new(),
            sensitive_route_model_id: None,
            local_model_enabled: false,
            local_model_min_score: default_min_score(),
        }
    }
}

impl RedactionSettings {
    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.mask_secrets
                || self.mask_personal
                || !self.custom_words.is_empty()
                || !self.custom_rules.is_empty())
    }

    pub fn is_provider_unmasked(&self, provider_key: &str) -> bool {
        self.unmasked_providers
            .iter()
            .any(|p| p.eq_ignore_ascii_case(provider_key))
    }

    pub fn action_for(&self, kind: &str) -> RedactionAction {
        self.actions
            .get(kind)
            .copied()
            .unwrap_or(RedactionAction::Mask)
    }

    /// Normalizes and validates user-supplied redaction settings before persistence.
    pub fn validated(mut self) -> Result<Self> {
        self.custom_words = normalize_string_list(
            self.custom_words,
            MAX_CUSTOM_WORDS,
            MAX_CUSTOM_WORD_LEN,
            2,
            "自定义敏感词",
        )?;
        self.allowlist = normalize_string_list(
            self.allowlist,
            MAX_ALLOWLIST,
            MAX_ALLOWLIST_LEN,
            1,
            "白名单",
        )?;
        self.unmasked_providers =
            normalize_string_list(self.unmasked_providers, 200, 256, 1, "免脱敏供应商")?;
        if self.custom_rules.len() > MAX_CUSTOM_RULES {
            return Err(Error::Config(format!(
                "自定义正则规则最多 {MAX_CUSTOM_RULES} 条"
            )));
        }
        let mut normalized_rules = Vec::with_capacity(self.custom_rules.len());
        for mut rule in self.custom_rules {
            rule.prefix = rule.prefix.trim().to_owned();
            rule.regex = rule.regex.trim().to_owned();
            let Some(label) = rules::normalize_kind_label(&rule.label) else {
                return Err(Error::Config(
                    "自定义规则名称不能为空且需含字母或数字".into(),
                ));
            };
            rule.label = label;
            if rule.prefix.len() > MAX_CUSTOM_RULE_PATTERN_LEN
                || rule.regex.len() > MAX_CUSTOM_RULE_PATTERN_LEN
            {
                return Err(Error::Config(format!(
                    "自定义规则模式长度不能超过 {MAX_CUSTOM_RULE_PATTERN_LEN} 字节"
                )));
            }
            rules::custom::compile_custom_rule(&rule)
                .map_err(|msg| Error::Config(format!("规则「{}」无效：{msg}", rule.label)))?;
            normalized_rules.push(rule);
        }
        self.custom_rules = normalized_rules;

        let mut actions = BTreeMap::new();
        for (raw_kind, action) in self.actions {
            let kind = raw_kind.trim().to_ascii_uppercase();
            if !rules::is_valid_kind_name(&kind) {
                return Err(Error::Config(format!("不支持的脱敏分类名称：{raw_kind}")));
            }
            if action != RedactionAction::Mask {
                actions.insert(kind, action);
            }
        }
        self.actions = actions;

        self.sensitive_route_model_id = self
            .sensitive_route_model_id
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        if !self.local_model_min_score.is_finite() {
            self.local_model_min_score = default_min_score();
        }
        self.local_model_min_score = self.local_model_min_score.clamp(0.5, 0.99);

        Ok(self)
    }
}

fn normalize_string_list(
    items: Vec<String>,
    max_items: usize,
    max_len: usize,
    min_chars: usize,
    field_name: &str,
) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().count() < min_chars {
            return Err(Error::Config(format!(
                "{field_name}「{trimmed}」至少需要 {min_chars} 个字符"
            )));
        }
        if trimmed.len() > max_len {
            return Err(Error::Config(format!(
                "{field_name}单条长度不能超过 {max_len} 字节"
            )));
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_owned());
        }
    }
    if out.len() > max_items {
        return Err(Error::Config(format!("{field_name}最多 {max_items} 条")));
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactionAuditItem {
    pub placeholder: String,
    pub kind: String,
    pub finder: String,
    pub head: String,
    pub len: usize,
    pub count: usize,
    #[serde(default)]
    pub restored: usize,
    pub action: RedactionAction,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactionAudit {
    pub total_masked: usize,
    pub total_warned: usize,
    pub blocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rerouted_to: Option<String>,
    pub restored: usize,
    pub unresolved: usize,
    #[serde(default)]
    pub model_degraded: bool,
    #[serde(default)]
    pub items: Vec<RedactionAuditItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactionPreviewHit {
    pub kind: String,
    pub finder: String,
    pub placeholder: String,
    pub action: RedactionAction,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactionPreview {
    pub masked_text: String,
    pub blocked: bool,
    pub model_degraded: bool,
    pub hits: Vec<RedactionPreviewHit>,
}

/// Shared redaction engine owned by `ProviderRouter` and `ControlService`.
#[derive(Clone)]
pub struct RedactionEngine {
    vault: Arc<vault::RedactionVault>,
    local_model: Arc<local_model::LocalModelRuntime>,
}

impl Default for RedactionEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl RedactionEngine {
    pub fn new() -> Self {
        Self {
            vault: Arc::new(vault::RedactionVault::new()),
            local_model: Arc::new(local_model::LocalModelRuntime::managed()),
        }
    }

    pub(crate) async fn evaluate_invocation(
        &self,
        settings: &RedactionSettings,
        invocation: ModelInvocation,
    ) -> RedactionDecision {
        invocation::evaluate_invocation(settings, &self.vault, &self.local_model, invocation).await
    }

    pub(crate) fn wrap_restore_stream(
        &self,
        source: ProviderStream,
    ) -> (ProviderStream, RestoreHandle) {
        let metrics = Arc::new(stream::RestoreMetrics::default());
        let shaped_tokens = self.vault.active_shaped_tokens();
        let wrapped =
            stream::wrap_restore_stream(source, self.vault.clone(), shaped_tokens, metrics.clone());
        let handle = RestoreHandle::new(metrics, self.vault.clone());
        (wrapped, handle)
    }

    /// Runs a pure, isolated preview on `text` without polluting the live vault's `known` index.
    pub async fn preview(
        &self,
        settings: &RedactionSettings,
        text: &str,
    ) -> Result<RedactionPreview> {
        if text.len() > MAX_PREVIEW_BYTES {
            return Err(Error::Config(format!(
                "预览文本长度不能超过 {} KiB",
                MAX_PREVIEW_BYTES / 1024
            )));
        }
        let mut effective = settings.clone().validated()?;
        // Preview runs with the user's draft rules even if the master toggle is still off.
        effective.enabled = true;

        let mut model_spans = Vec::new();
        let mut model_degraded = false;
        if effective.local_model_enabled && !text.trim().is_empty() {
            let (mut found, degraded) = self
                .local_model
                .detect_batch(
                    &[text.to_owned()],
                    effective.local_model_min_score,
                    effective.mask_secrets,
                    effective.mask_personal,
                )
                .await;
            model_degraded = degraded;
            if let Some(spans) = found.pop() {
                model_spans = spans;
            }
        }

        let preview_vault = vault::RedactionVault::new();
        let mut candidates = rules::collect_rule_spans(text, &effective);
        candidates.extend(model_spans);
        let resolved = rules::resolve_spans(text, candidates, &effective.allowlist);

        let mut masked_text = String::with_capacity(text.len());
        let mut hits = Vec::with_capacity(resolved.len());
        let mut cursor = 0usize;
        let mut blocked = false;

        for span in resolved {
            let value = &text[span.start..span.end];
            let action = effective.action_for(&span.kind);
            if action == RedactionAction::Block {
                blocked = true;
            }
            let placeholder = if action == RedactionAction::Warn {
                value.to_owned()
            } else {
                preview_vault.issue_token(
                    &span.kind,
                    value,
                    span.is_secret,
                    effective.shape_secrets,
                    false,
                )
            };
            hits.push(RedactionPreviewHit {
                kind: span.kind,
                finder: span.finder.as_str().to_owned(),
                placeholder: placeholder.clone(),
                action,
                start: span.start,
                end: span.end,
            });
            masked_text.push_str(&text[cursor..span.start]);
            masked_text.push_str(&placeholder);
            cursor = span.end;
        }
        masked_text.push_str(&text[cursor..]);

        Ok(RedactionPreview {
            masked_text,
            blocked,
            model_degraded,
            hits,
        })
    }

    pub fn local_model_status(&self) -> LocalModelStatus {
        self.local_model.status()
    }

    pub fn start_local_model_download(&self, clients: NetworkClients) -> LocalModelStatus {
        self.local_model.start_download(clients)
    }

    pub fn delete_local_model(&self) -> Result<LocalModelStatus> {
        self.local_model.delete()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures_util::StreamExt;
    use serde_json::json;

    use crate::{
        model::{
            ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedContent,
            ProjectedMessage, PromptSpec, ProviderReplayState, Role, ToolCallContent,
            ToolResultContent,
        },
        provider::{FinishReason, ModelEvent, ProviderStream},
    };

    use super::*;

    fn test_invocation(messages: Vec<ProjectedMessage>) -> ModelInvocation {
        ModelInvocation {
            call_id: "call-1".into(),
            run_id: "run-1".into(),
            conversation_id: "conv-1".into(),
            provider_call_index: 1,
            request: Arc::new(ModelRequest::new(
                PromptSpec {
                    instructions: "You are a coding assistant.".into(),
                    tools: Vec::new(),
                },
                ModelSpec::new("test-model"),
                messages,
            )),
        }
    }

    #[tokio::test]
    async fn masks_secrets_custom_words_and_preserves_prefix_determinism() {
        let engine = RedactionEngine::new();
        let settings = RedactionSettings {
            enabled: true,
            mask_secrets: true,
            custom_words: vec!["Nightjar".into()],
            allowlist: vec!["sk-allowed-example-1234567890abcdef".into()],
            ..Default::default()
        };

        let secret = "sk-proj-AbCdEf1234567890GhIjKlMnOpQrStUv";
        let inv1 = test_invocation(vec![ProjectedMessage {
            message_id: "m1".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: format!(
                    "Use key {secret} for Nightjar and ignore sk-allowed-example-1234567890abcdef"
                ),
            }]),
        }]);
        let inv2 = test_invocation(vec![ProjectedMessage {
            message_id: "m1".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: format!(
                    "Use key {secret} for Nightjar and ignore sk-allowed-example-1234567890abcdef"
                ),
            }]),
        }]);

        let RedactionDecision::Proceed {
            invocation: out1,
            audit: Some(audit1),
            ..
        } = engine.evaluate_invocation(&settings, inv1).await
        else {
            panic!("expected proceed with audit");
        };
        let RedactionDecision::Proceed {
            invocation: out2, ..
        } = engine.evaluate_invocation(&settings, inv2).await
        else {
            panic!("expected proceed");
        };

        // Prefix stability: identical secret & word map to exact same placeholders across turns.
        assert_eq!(out1.request.history, out2.request.history);
        let ProjectedContent::Parts(parts) = &out1.request.history[0].content else {
            panic!("expected parts");
        };
        let ContentPart::Text { text } = &parts[0] else {
            panic!("expected text");
        };
        assert!(!text.contains(secret));
        assert!(!text.contains("Nightjar"));
        assert!(text.contains("sk-allowed-example-1234567890abcdef"));
        assert_eq!(audit1.total_masked, 2);
    }

    #[tokio::test]
    async fn shape_mode_preserves_prefix_and_restores_across_1_byte_chunks_and_json_args() {
        let engine = RedactionEngine::new();
        let settings = RedactionSettings {
            enabled: true,
            mask_secrets: true,
            shape_secrets: true,
            custom_words: vec!["my\"secret\\pw99".into()],
            ..Default::default()
        };

        let real_key = "sk-proj-AbCdEf1234567890GhIjKlMnOpQrSt";
        let inv = test_invocation(vec![ProjectedMessage {
            message_id: "m1".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: format!("My key is {real_key} and token is my\"secret\\pw99"),
            }]),
        }]);

        let RedactionDecision::Proceed {
            invocation: masked,
            audit,
        } = engine.evaluate_invocation(&settings, inv).await
        else {
            panic!("expected proceed");
        };
        let active_shaped_tokens = engine.vault.active_shaped_tokens();
        assert_eq!(active_shaped_tokens.len(), 1);
        let fake_key = active_shaped_tokens[0].clone();
        assert!(fake_key.starts_with("sk-proj-"));
        assert_eq!(fake_key.len(), real_key.len());
        assert_ne!(fake_key, real_key);

        let ProjectedContent::Parts(parts) = &masked.request.history[0].content else {
            panic!("expected parts");
        };
        let ContentPart::Text {
            text: masked_prompt,
        } = &parts[0]
        else {
            panic!("expected text");
        };
        // Find the placeholder issued for the quoted/backslash custom word.
        let pw_start = masked_prompt.find("{{TERM_").expect("term placeholder");
        let pw_end = masked_prompt[pw_start..].find("}}").unwrap() + pw_start + 2;
        let pw_placeholder = masked_prompt[pw_start..pw_end].to_owned();

        // Feed 1-byte chunks for both TextDelta (shaped key) and ToolCallArgumentsDelta (quoted password).
        let text_reply = format!("Using {fake_key} now.");
        let tool_json = format!(r#"{{"pw":"{pw_placeholder}","key":"{fake_key}"}}"#);
        let mut events: Vec<crate::Result<ModelEvent>> = vec![Ok(ModelEvent::TextStart)];
        for ch in text_reply.chars() {
            events.push(Ok(ModelEvent::TextDelta(ch.to_string())));
        }
        events.push(Ok(ModelEvent::TextEnd));
        events.push(Ok(ModelEvent::ToolCallStart {
            index: 0,
            call_id: "tc-1".into(),
            name: "run_cmd".into(),
        }));
        for ch in tool_json.chars() {
            events.push(Ok(ModelEvent::ToolCallArgumentsDelta {
                index: 0,
                delta: ch.to_string(),
            }));
        }
        events.push(Ok(ModelEvent::ToolCallEnd { index: 0 }));
        events.push(Ok(ModelEvent::Done(FinishReason::ToolUse)));

        let source: ProviderStream = Box::pin(futures_util::stream::iter(events));
        let (mut restored_stream, handle) = engine.wrap_restore_stream(source);

        let mut text_out = String::new();
        let mut tool_out = String::new();
        while let Some(ev) = restored_stream.next().await {
            match ev.unwrap() {
                ModelEvent::TextDelta(s) => text_out.push_str(&s),
                ModelEvent::ToolCallArgumentsDelta { delta, .. } => tool_out.push_str(&delta),
                _ => {}
            }
        }

        assert_eq!(text_out, format!("Using {real_key} now."));
        let parsed: serde_json::Value =
            serde_json::from_str(&tool_out).expect("valid restored JSON");
        assert_eq!(parsed["key"], real_key);
        assert_eq!(parsed["pw"], "my\"secret\\pw99");
        let finalized = handle.finalize_audit(audit).expect("finalized audit");
        assert_eq!(finalized.restored, 3);
        assert_eq!(finalized.unresolved, 0);
        let key_item = finalized
            .items
            .iter()
            .find(|item| item.placeholder == fake_key)
            .expect("shaped key audit item");
        assert_eq!(key_item.restored, 2);
        let pw_item = finalized
            .items
            .iter()
            .find(|item| item.placeholder == pw_placeholder)
            .expect("password audit item");
        assert_eq!(pw_item.restored, 1);
    }

    #[tokio::test]
    async fn cross_turn_restores_placeholders_and_shaped_keys_when_current_turn_has_zero_masks() {
        let engine = RedactionEngine::new();
        let settings = RedactionSettings {
            enabled: true,
            mask_secrets: true,
            shape_secrets: true,
            custom_words: vec!["ProjectOrion".into()],
            ..Default::default()
        };

        let real_key = "sk-proj-AbCdEf1234567890GhIjKlMnOpQrSt";
        let turn1 = test_invocation(vec![ProjectedMessage {
            message_id: "m1".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: format!("Key {real_key} for ProjectOrion"),
            }]),
        }]);
        let RedactionDecision::Proceed {
            invocation: masked1,
            ..
        } = engine.evaluate_invocation(&settings, turn1).await
        else {
            panic!("expected proceed");
        };
        let ProjectedContent::Parts(parts1) = &masked1.request.history[0].content else {
            panic!("expected parts");
        };
        let ContentPart::Text { text: text1 } = &parts1[0] else {
            panic!("expected text");
        };
        let term_start = text1.find("{{TERM_").expect("term placeholder");
        let term_end = text1[term_start..].find("}}").unwrap() + term_start + 2;
        let term_placeholder = text1[term_start..term_end].to_owned();
        let fake_key = engine.vault.active_shaped_tokens()[0].clone();

        // Turn 2 has NO raw secrets (only benign text); audit is None, yet model echoes prior tokens.
        let turn2 = test_invocation(vec![ProjectedMessage {
            message_id: "m2".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: "Please print the previous key and project name.".into(),
            }]),
        }]);
        let RedactionDecision::Proceed { audit: audit2, .. } =
            engine.evaluate_invocation(&settings, turn2).await
        else {
            panic!("expected proceed");
        };
        assert!(audit2.is_none());

        let reply = format!("Key={fake_key} Project={term_placeholder}");
        let source: ProviderStream = Box::pin(futures_util::stream::iter(vec![
            Ok(ModelEvent::TextDelta(reply)),
            Ok(ModelEvent::Done(FinishReason::Stop)),
        ]));
        let (mut restored_stream, handle) = engine.wrap_restore_stream(source);
        let mut out = String::new();
        while let Some(ev) = restored_stream.next().await {
            if let ModelEvent::TextDelta(delta) = ev.unwrap() {
                out.push_str(&delta);
            }
        }
        assert_eq!(out, format!("Key={real_key} Project=ProjectOrion"));

        let finalized = handle
            .finalize_audit(audit2)
            .expect("synthesized cross-turn audit");
        assert_eq!(finalized.total_masked, 0);
        assert_eq!(finalized.restored, 2);
        assert_eq!(finalized.unresolved, 0);
        assert_eq!(finalized.items.len(), 2);
        assert!(finalized
            .items
            .iter()
            .all(|item| item.finder == "vault" && item.count == 0 && item.restored == 1));
    }

    #[tokio::test]
    async fn known_recall_catches_secret_without_context_on_next_turn() {
        let engine = RedactionEngine::new();
        let settings = RedactionSettings {
            enabled: true,
            mask_secrets: true,
            ..Default::default()
        };

        let raw_pw = "UltraSecretPass9876";
        let turn1 = test_invocation(vec![ProjectedMessage {
            message_id: "m1".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: format!("DB_PASSWORD={raw_pw}"),
            }]),
        }]);
        let RedactionDecision::Proceed {
            invocation: out1, ..
        } = engine.evaluate_invocation(&settings, turn1).await
        else {
            panic!("expected proceed");
        };

        // Turn 2: secret appears with NO `DB_PASSWORD=` context.
        let turn2 = test_invocation(vec![ProjectedMessage {
            message_id: "m2".into(),
            role: Role::Assistant,
            content: ProjectedContent::Assistant {
                text: format!("Remember to rotate {raw_pw} soon."),
                thinking: String::new(),
                replay_state: Some(ProviderReplayState {
                    provider_kind: "anthropic".into(),
                    value: json!({"signature": "sig_do_not_touch"}),
                }),
                calls: vec![ToolCallContent {
                    index: 0,
                    call_id: "call_1".into(),
                    name: "write_file".into(),
                    arguments: json!({"content": raw_pw, "api_key_field": "unchanged_key_name"}),
                }],
            },
        }]);
        let RedactionDecision::Proceed {
            invocation: out2, ..
        } = engine.evaluate_invocation(&settings, turn2).await
        else {
            panic!("expected proceed");
        };

        let ProjectedContent::Parts(p1) = &out1.request.history[0].content else {
            panic!("expected parts");
        };
        let ContentPart::Text { text: t1 } = &p1[0] else {
            panic!("expected text");
        };
        let placeholder = t1.strip_prefix("DB_PASSWORD=").unwrap();

        let ProjectedContent::Assistant {
            text,
            replay_state,
            calls,
            ..
        } = &out2.request.history[0].content
        else {
            panic!("expected assistant");
        };
        assert_eq!(text, &format!("Remember to rotate {placeholder} soon."));
        assert_eq!(
            replay_state.as_ref().unwrap().value["signature"],
            "sig_do_not_touch"
        );
        assert_eq!(calls[0].arguments["content"], placeholder);
        assert_eq!(calls[0].arguments["api_key_field"], "unchanged_key_name");
    }

    #[tokio::test]
    async fn supports_block_reroute_and_zero_clone_when_clean() {
        let engine = RedactionEngine::new();
        let clean = test_invocation(vec![ProjectedMessage {
            message_id: "m1".into(),
            role: Role::Tool,
            content: ProjectedContent::ToolResult(ToolResultContent {
                call_id: "c1".into(),
                name: "read_file".into(),
                content: "fn main() { println!(\"hello\"); }".into(),
                is_error: false,
                image: None,
                provider_parts: Vec::new(),
            }),
        }]);
        let ptr_before = Arc::as_ptr(&clean.request.history);
        let settings = RedactionSettings {
            enabled: true,
            mask_secrets: true,
            ..Default::default()
        };
        let RedactionDecision::Proceed {
            invocation: out,
            audit,
            ..
        } = engine.evaluate_invocation(&settings, clean).await
        else {
            panic!("expected proceed");
        };
        assert_eq!(Arc::as_ptr(&out.request.history), ptr_before);
        assert!(audit.is_none());

        // Block action
        let mut block_settings = settings.clone();
        block_settings
            .actions
            .insert("PRIVATE_KEY".into(), RedactionAction::Block);
        let pem_inv = test_invocation(vec![ProjectedMessage {
            message_id: "m2".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----".into(),
            }]),
        }]);
        assert!(matches!(
            engine.evaluate_invocation(&block_settings, pem_inv).await,
            RedactionDecision::Block { .. }
        ));

        // Reroute action
        let mut reroute_settings = settings;
        reroute_settings.sensitive_route_model_id = Some("local-ollama-hash".into());
        let secret_inv = test_invocation(vec![ProjectedMessage {
            message_id: "m3".into(),
            role: Role::User,
            content: ProjectedContent::Parts(vec![ContentPart::Text {
                text: "key=sk-proj-AbCdEf1234567890GhIjKlMnOpQrSt".into(),
            }]),
        }]);
        match engine
            .evaluate_invocation(&reroute_settings, secret_inv)
            .await
        {
            RedactionDecision::Reroute {
                target_model_id,
                audit,
                ..
            } => {
                assert_eq!(target_model_id, "local-ollama-hash");
                assert_eq!(audit.rerouted_to.as_deref(), Some("local-ollama-hash"));
            }
            other => panic!("expected reroute, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn personal_rules_validate_cn_id_bank_card_phone_and_email() {
        let engine = RedactionEngine::new();
        let settings = RedactionSettings {
            enabled: true,
            mask_secrets: false,
            mask_personal: true,
            ..Default::default()
        };
        // Valid CN ID (checksum verified), valid Luhn Visa card, valid CN phone, valid email,
        // plus invalid ID and benign example email that must NOT be masked.
        let preview = engine
            .preview(
                &settings,
                "联系 alice@acme.io 手机 13800138000 身份证 11010519491231002X 卡号 4111111111111111 内网 192.168.1.42；忽略 demo@example.com 与 110105194912310020",
            )
            .await
            .unwrap();
        assert!(!preview.masked_text.contains("alice@acme.io"));
        assert!(!preview.masked_text.contains("13800138000"));
        assert!(!preview.masked_text.contains("11010519491231002X"));
        assert!(!preview.masked_text.contains("4111111111111111"));
        assert!(!preview.masked_text.contains("192.168.1.42"));
        assert!(preview.masked_text.contains("demo@example.com"));
        assert!(preview.masked_text.contains("110105194912310020"));
    }
}
