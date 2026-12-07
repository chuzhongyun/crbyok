//! Copy-on-write redaction projection over `run_core::ModelInvocation`.
//!
//! Scans only human/code text leaves (`prompt.instructions`, `ContentPart::Text`,
//! `Assistant` text/thinking/tool-call JSON string leaves, `ToolResult` content)
//! while leaving protocol fields (`call_id`, `name`, `ProviderReplayState`, `Image`)
//! completely untouched.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde_json::Value;

use crate::model::{
    ContentPart, ModelInvocation, ModelRequest, ProjectedContent, ProjectedMessage,
};

use super::{
    local_model::LocalModelRuntime,
    rules::{collect_rule_spans, resolve_spans, Finder, Span},
    shape::audit_head,
    vault::RedactionVault,
    RedactionAction, RedactionAudit, RedactionAuditItem, RedactionSettings,
};

#[derive(Debug)]
pub(crate) enum RedactionDecision {
    /// Proceed with `invocation` (either unchanged or masked), `audit` (if any hits or degradation),
    /// and `active_shaped_tokens` that `RestoreStream` must watch for in addition to `{{...}}`.
    Proceed {
        invocation: ModelInvocation,
        audit: Option<RedactionAudit>,
        active_shaped_tokens: Vec<String>,
    },
    /// Sensitive content matched and the user configured a trusted unmasked reroute model.
    Reroute {
        invocation: ModelInvocation,
        target_model_id: String,
        audit: RedactionAudit,
    },
    /// One or more matches carried `RedactionAction::Block`; request must NOT be sent upstream.
    Block {
        invocation: ModelInvocation,
        reason: String,
        audit: RedactionAudit,
    },
}

struct AuditAccumulator {
    items: BTreeMap<(String, String, String), RedactionAuditItem>,
    shaped_tokens: BTreeSet<String>,
    total_masked: usize,
    total_warned: usize,
    blocked: bool,
    blocked_kinds: BTreeSet<String>,
    any_change: bool,
}

impl AuditAccumulator {
    fn new() -> Self {
        Self {
            items: BTreeMap::new(),
            shaped_tokens: BTreeSet::new(),
            total_masked: 0,
            total_warned: 0,
            blocked: false,
            blocked_kinds: BTreeSet::new(),
            any_change: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        placeholder: String,
        kind: &str,
        finder: Finder,
        value: &str,
        is_secret: bool,
        action: RedactionAction,
        is_shaped: bool,
    ) {
        match action {
            RedactionAction::Mask => {
                self.total_masked += 1;
                self.any_change = true;
                if is_shaped {
                    self.shaped_tokens.insert(placeholder.clone());
                }
            }
            RedactionAction::Warn => {
                self.total_warned += 1;
            }
            RedactionAction::Block => {
                self.blocked = true;
                self.blocked_kinds.insert(kind.to_owned());
                self.total_masked += 1;
                self.any_change = true;
            }
        }
        let key = (
            placeholder.clone(),
            kind.to_owned(),
            finder.as_str().to_owned(),
        );
        self.items
            .entry(key)
            .and_modify(|item| item.count += 1)
            .or_insert_with(|| RedactionAuditItem {
                placeholder,
                kind: kind.to_owned(),
                finder: finder.as_str().to_owned(),
                head: audit_head(value, is_secret),
                len: value.chars().count(),
                count: 1,
                action,
            });
    }

    fn into_audit(self, rerouted_to: Option<String>, model_degraded: bool) -> RedactionAudit {
        RedactionAudit {
            total_masked: self.total_masked,
            total_warned: self.total_warned,
            blocked: self.blocked,
            rerouted_to,
            restored: 0,
            unresolved: 0,
            model_degraded,
            items: self.items.into_values().collect(),
        }
    }
}

/// Evaluates `invocation` under `settings` and produces a `RedactionDecision`.
///
/// When nothing matches, `invocation` is returned without cloning `request.history`.
pub(crate) async fn evaluate_invocation(
    settings: &RedactionSettings,
    vault: &RedactionVault,
    local_model: &LocalModelRuntime,
    invocation: ModelInvocation,
) -> RedactionDecision {
    if !settings.is_active() {
        return RedactionDecision::Proceed {
            invocation,
            audit: None,
            active_shaped_tokens: Vec::new(),
        };
    }

    // Collect all candidate text strings once if the local NER model is enabled so we can
    // batch-detect with cache lookup before touching `ModelRequest`.
    let mut model_spans_by_text: BTreeMap<String, Vec<Span>> = BTreeMap::new();
    let mut model_degraded = false;
    if settings.local_model_enabled {
        let mut unique_texts = BTreeSet::new();
        collect_invocation_texts(&invocation.request, &mut unique_texts);
        let texts: Vec<String> = unique_texts.into_iter().collect();
        let (found_lists, degraded) = local_model
            .detect_batch(
                &texts,
                settings.local_model_min_score,
                settings.mask_secrets,
                settings.mask_personal,
            )
            .await;
        model_degraded = degraded;
        for (text, spans) in texts.into_iter().zip(found_lists) {
            if !spans.is_empty() {
                model_spans_by_text.insert(text, spans);
            }
        }
    }

    let mut acc = AuditAccumulator::new();
    let mut mask_text = |text: &str| -> Option<String> {
        mask_single_text(
            text,
            settings,
            vault,
            model_spans_by_text.get(text).map(Vec::as_slice),
            true,
            &mut acc,
        )
    };

    let mut instructions_changed = mask_text(&invocation.request.prompt.instructions);

    let mut history_changed: Option<Vec<ProjectedMessage>> = None;
    for (idx, msg) in invocation.request.history.iter().enumerate() {
        if let Some(updated_msg) = mask_projected_message(msg, &mut mask_text) {
            let vec = history_changed.get_or_insert_with(|| invocation.request.history.to_vec());
            vec[idx] = updated_msg;
        }
    }

    if acc.blocked {
        let kinds: Vec<String> = acc.blocked_kinds.iter().cloned().collect();
        let reason = format!(
            "隐私脱敏已拦截本次请求（命中阻断分类：{}）",
            kinds.join(", ")
        );
        let audit = acc.into_audit(None, model_degraded);
        return RedactionDecision::Block {
            invocation,
            reason,
            audit,
        };
    }

    if acc.any_change {
        if let Some(target_model_id) = settings
            .sensitive_route_model_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let target = target_model_id.to_owned();
            let audit = acc.into_audit(Some(target.clone()), model_degraded);
            return RedactionDecision::Reroute {
                invocation,
                target_model_id: target,
                audit,
            };
        }
    }

    let shaped_tokens: Vec<String> = acc.shaped_tokens.iter().cloned().collect();
    let has_audit = !acc.items.is_empty() || model_degraded;
    let audit = has_audit.then(|| acc.into_audit(None, model_degraded));

    if instructions_changed.is_none() && history_changed.is_none() {
        return RedactionDecision::Proceed {
            invocation,
            audit,
            active_shaped_tokens: shaped_tokens,
        };
    }

    let mut next_prompt = invocation.request.prompt.clone();
    if let Some(next_instructions) = instructions_changed.take() {
        next_prompt.instructions = next_instructions;
    }
    let next_history: Arc<[ProjectedMessage]> = match history_changed {
        Some(vec) => vec.into(),
        None => invocation.request.history.clone(),
    };
    let next_invocation = ModelInvocation {
        call_id: invocation.call_id,
        run_id: invocation.run_id,
        conversation_id: invocation.conversation_id,
        provider_call_index: invocation.provider_call_index,
        request: Arc::new(ModelRequest {
            prompt: next_prompt,
            model: invocation.request.model.clone(),
            history: next_history,
        }),
    };

    RedactionDecision::Proceed {
        invocation: next_invocation,
        audit,
        active_shaped_tokens: shaped_tokens,
    }
}

/// Masks a single string and records audit hits. Returns `Some(masked)` only if text changed.
fn mask_single_text(
    text: &str,
    settings: &RedactionSettings,
    vault: &RedactionVault,
    extra_model_spans: Option<&[Span]>,
    record_known: bool,
    acc: &mut AuditAccumulator,
) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let mut candidates = collect_rule_spans(text, settings);
    vault.find_known_spans(text, &mut candidates);
    if let Some(model_spans) = extra_model_spans {
        candidates.extend(model_spans.iter().cloned());
    }
    let resolved = resolve_spans(text, candidates, &settings.allowlist);
    if resolved.is_empty() {
        return None;
    }

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut mutated = false;
    for span in resolved {
        let value = &text[span.start..span.end];
        let action = settings.action_for(&span.kind);
        let (token, is_shaped) = if action == RedactionAction::Warn {
            (String::new(), false)
        } else {
            vault.issue_token(
                &span.kind,
                value,
                span.is_secret,
                settings.shape_secrets,
                record_known,
            )
        };
        acc.record(
            token.clone(),
            &span.kind,
            span.finder,
            value,
            span.is_secret,
            action,
            is_shaped,
        );
        if action == RedactionAction::Warn {
            continue;
        }
        out.push_str(&text[cursor..span.start]);
        out.push_str(&token);
        cursor = span.end;
        mutated = true;
    }

    if !mutated {
        return None;
    }
    out.push_str(&text[cursor..]);
    Some(out)
}

fn mask_projected_message(
    msg: &ProjectedMessage,
    mask_text: &mut impl FnMut(&str) -> Option<String>,
) -> Option<ProjectedMessage> {
    match &msg.content {
        ProjectedContent::Parts(parts) => {
            let updated_parts = mask_content_parts(parts, mask_text)?;
            Some(ProjectedMessage {
                message_id: msg.message_id.clone(),
                role: msg.role.clone(),
                content: ProjectedContent::Parts(updated_parts),
            })
        }
        ProjectedContent::Assistant {
            text,
            thinking,
            replay_state,
            calls,
        } => {
            let next_text = mask_text(text);
            let next_thinking = mask_text(thinking);
            let mut next_calls = None;
            for (idx, call) in calls.iter().enumerate() {
                if let Some(next_args) = mask_json_strings(&call.arguments, mask_text) {
                    let cloned = next_calls.get_or_insert_with(|| calls.clone());
                    cloned[idx].arguments = next_args;
                }
            }
            if next_text.is_none() && next_thinking.is_none() && next_calls.is_none() {
                return None;
            }
            Some(ProjectedMessage {
                message_id: msg.message_id.clone(),
                role: msg.role.clone(),
                content: ProjectedContent::Assistant {
                    text: next_text.unwrap_or_else(|| text.clone()),
                    thinking: next_thinking.unwrap_or_else(|| thinking.clone()),
                    replay_state: replay_state.clone(),
                    calls: next_calls.unwrap_or_else(|| calls.clone()),
                },
            })
        }
        ProjectedContent::ToolResult(result) => {
            let next_content = mask_text(&result.content);
            let next_parts = mask_content_parts(&result.provider_parts, mask_text);
            if next_content.is_none() && next_parts.is_none() {
                return None;
            }
            let mut cloned = result.clone();
            if let Some(c) = next_content {
                cloned.content = c;
            }
            if let Some(p) = next_parts {
                cloned.provider_parts = p;
            }
            Some(ProjectedMessage {
                message_id: msg.message_id.clone(),
                role: msg.role.clone(),
                content: ProjectedContent::ToolResult(cloned),
            })
        }
    }
}

fn mask_content_parts(
    parts: &[ContentPart],
    mask_text: &mut impl FnMut(&str) -> Option<String>,
) -> Option<Vec<ContentPart>> {
    let mut updated: Option<Vec<ContentPart>> = None;
    for (idx, part) in parts.iter().enumerate() {
        if let ContentPart::Text { text } = part {
            if let Some(masked) = mask_text(text) {
                let vec = updated.get_or_insert_with(|| parts.to_vec());
                vec[idx] = ContentPart::Text { text: masked };
            }
        }
    }
    updated
}

/// Recursively masks only `Value::String` leaves inside tool-call JSON arguments.
/// Object keys and non-string JSON primitives remain untouched.
fn mask_json_strings(
    value: &Value,
    mask_text: &mut impl FnMut(&str) -> Option<String>,
) -> Option<Value> {
    match value {
        Value::String(s) => mask_text(s).map(Value::String),
        Value::Array(items) => {
            let mut updated: Option<Vec<Value>> = None;
            for (idx, item) in items.iter().enumerate() {
                if let Some(next) = mask_json_strings(item, mask_text) {
                    let vec = updated.get_or_insert_with(|| items.clone());
                    vec[idx] = next;
                }
            }
            updated.map(Value::Array)
        }
        Value::Object(map) => {
            let mut updated: Option<serde_json::Map<String, Value>> = None;
            for (k, v) in map {
                if let Some(next) = mask_json_strings(v, mask_text) {
                    let obj = updated.get_or_insert_with(|| map.clone());
                    obj.insert(k.clone(), next);
                }
            }
            updated.map(Value::Object)
        }
        _ => None,
    }
}

fn collect_invocation_texts(request: &ModelRequest, out: &mut BTreeSet<String>) {
    if !request.prompt.instructions.is_empty() {
        out.insert(request.prompt.instructions.clone());
    }
    for msg in request.history.iter() {
        match &msg.content {
            ProjectedContent::Parts(parts) => collect_part_texts(parts, out),
            ProjectedContent::Assistant {
                text,
                thinking,
                calls,
                ..
            } => {
                if !text.is_empty() {
                    out.insert(text.clone());
                }
                if !thinking.is_empty() {
                    out.insert(thinking.clone());
                }
                for call in calls {
                    collect_json_strings(&call.arguments, out);
                }
            }
            ProjectedContent::ToolResult(result) => {
                if !result.content.is_empty() {
                    out.insert(result.content.clone());
                }
                collect_part_texts(&result.provider_parts, out);
            }
        }
    }
}

fn collect_part_texts(parts: &[ContentPart], out: &mut BTreeSet<String>) {
    for part in parts {
        if let ContentPart::Text { text } = part {
            if !text.is_empty() {
                out.insert(text.clone());
            }
        }
    }
}

fn collect_json_strings(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(s) if !s.is_empty() => {
            out.insert(s.clone());
        }
        Value::Array(items) => {
            for item in items {
                collect_json_strings(item, out);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_json_strings(v, out);
            }
        }
        _ => {}
    }
}
