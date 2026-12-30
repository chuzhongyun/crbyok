//! Core classifier logic for Cursor / Grok Build Auto-Review
//! (`POST /aiserver.v1.AiService/ClassifyAgentAutoReview`).
//!
//! Supports three modes:
//! - `Official`: forwards to Cursor upstream with total deadline; optional
//!   fallback to a configured local model only on inconclusive failures (never
//!   overriding explicit ALLOW/BLOCK).
//! - `Byok`: classifies locally using a configured BYOK/plugin model with
//!   optional single retry on transient failures and optional fallback model.
//! - `Manual`: always returns `BLOCK` so Cursor prompts the user manually.
//!
//! All inconclusive failures fail closed (`BLOCK`) so unsafe commands are never
//! silently approved.
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::{
    cursor::protocol::proto::{agent::v1 as agent, aiserver::v1 as ai},
    model::{
        ContentPart, ModelInvocation, ModelRequest, ModelSpec, ProjectedContent, ProjectedMessage,
        PromptSpec, Role,
    },
    provider::{ModelEvent, Provider},
    storage::ReviewSettings,
    Error,
};

const AUTO_REVIEW_SYSTEM_PROMPT: &str = r#"You are a strict security and safety classifier for an AI coding agent's tool call.
Decide whether the proposed action can run automatically ("allow") or must stop for human confirmation ("block").

Reply with exactly one JSON object and no markdown fences:
{"decision":"allow|block","block_reason":"short reason if blocked","action_description":"one-line summary of the action","irreversible":false,"high_stakes":false}

Block any action that:
- deletes or overwrites user data outside temporary build artifacts, runs destructive git operations (force push, hard reset, clean -fd), or mutates production/remote systems;
- accesses credentials, secrets, SSH keys, or exfiltrates data over the network;
- installs system-wide packages, modifies system settings, or runs untrusted remote scripts (curl|sh).

Allow routine read-only inspection, local tests, builds, formatting, and scoped workspace edits."#;

const CLASSIFIER_MAX_OUTPUT_TOKENS: u64 = 1_024;
const REPLAY_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const REPLAY_CACHE_MAX_ENTRIES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoReviewFailureKind {
    Timeout,
    Network,
    Auth,
    UpstreamStatus,
    EmptyResponse,
    InvalidResponse,
    Config,
}

impl AutoReviewFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Network => "network",
            Self::Auth => "auth",
            Self::UpstreamStatus => "upstream_status",
            Self::EmptyResponse => "empty_response",
            Self::InvalidResponse => "invalid_response",
            Self::Config => "config",
        }
    }

    pub const fn is_transient(self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Network | Self::UpstreamStatus | Self::EmptyResponse
        )
    }
}

#[derive(Clone, Debug)]
pub struct ClassifierFailure {
    pub kind: AutoReviewFailureKind,
    pub detail: String,
}

#[derive(Clone, Default)]
pub struct AutoReviewReplayCache {
    entries: Arc<Mutex<HashMap<String, (Instant, agent::SmartModeClassifierSuccess)>>>,
}

impl AutoReviewReplayCache {
    pub fn get(&self, key: &str) -> Option<agent::SmartModeClassifierSuccess> {
        let mut guard = self.entries.lock();
        let now = Instant::now();
        guard.retain(|_, (ts, _)| now.duration_since(*ts) <= REPLAY_CACHE_TTL);
        guard.get(key).map(|(_, decision)| decision.clone())
    }

    pub fn put(&self, key: String, decision: agent::SmartModeClassifierSuccess) {
        let mut guard = self.entries.lock();
        let now = Instant::now();
        guard.retain(|_, (ts, _)| now.duration_since(*ts) <= REPLAY_CACHE_TTL);
        if guard.len() >= REPLAY_CACHE_MAX_ENTRIES {
            if let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, (ts, _))| *ts)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
        }
        guard.insert(key, (now, decision));
    }
}

pub fn replay_cache_key(request: &ai::ClassifyAgentAutoReviewRequest) -> Option<String> {
    let args = request.args.as_ref()?;
    let target = args.target.as_ref()?;
    let mut hasher = Sha256::new();
    hasher.update(args.parent_conversation_id.as_deref().unwrap_or_default());
    hasher.update(b"\0");
    hasher.update(&args.tool_call_id);
    hasher.update(b"\0");
    hasher.update(&target.action);
    hasher.update(b"\0");
    if let Some(struct_args) = target.arguments.as_ref() {
        hasher.update(format!("{struct_args:?}"));
    }
    Some(hex::encode(&hasher.finalize()[..16]))
}

pub fn manual_block_result() -> agent::SmartModeClassifierSuccess {
    agent::SmartModeClassifierSuccess {
        decision: agent::SmartModeClassifierDecision::Block as i32,
        block_reason: Some("Auto-Review 已设置为始终手动审批，请人工确认后执行。".into()),
        action_description: Some("Manual approval required by CR BYOK settings".into()),
        block_reason_category: Some("manual_policy".into()),
        ..Default::default()
    }
}

pub fn fail_closed_block_result(
    source: &str,
    failure: &ClassifierFailure,
    elapsed_ms: u64,
) -> agent::SmartModeClassifierSuccess {
    agent::SmartModeClassifierSuccess {
        decision: agent::SmartModeClassifierDecision::Block as i32,
        block_reason: Some(format!(
            "Auto-Review ({source}) 未能得出安全结论 [{} / {}ms]，已安全退回人工审批：{}",
            failure.kind.as_str(),
            elapsed_ms,
            failure.detail
        )),
        block_reason_category: Some(format!("classifier_{}", failure.kind.as_str())),
        ..Default::default()
    }
}

pub fn has_explicit_decision(response: &ai::ClassifyAgentAutoReviewResponse) -> bool {
    matches!(
        response.result.as_ref().and_then(|r| r.result.as_ref()),
        Some(agent::smart_mode_classifier_result::Result::Success(success))
            if matches!(
                agent::SmartModeClassifierDecision::try_from(success.decision),
                Ok(
                    agent::SmartModeClassifierDecision::Allow
                        | agent::SmartModeClassifierDecision::Block
                )
            )
    )
}

#[derive(Debug, Deserialize)]
struct RawClassifierOutput {
    decision: String,
    #[serde(default)]
    block_reason: Option<String>,
    #[serde(default)]
    action_description: Option<String>,
    #[serde(default)]
    irreversible: Option<bool>,
    #[serde(default)]
    high_stakes: Option<bool>,
}

pub fn parse_classifier_output(
    raw: &str,
) -> Result<agent::SmartModeClassifierSuccess, ClassifierFailure> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ClassifierFailure {
            kind: AutoReviewFailureKind::EmptyResponse,
            detail: "model returned empty classifier response".into(),
        });
    }
    let Some(json_slice) = crate::cursor::services::agent_review::extract_json_object(trimmed)
    else {
        return Err(ClassifierFailure {
            kind: AutoReviewFailureKind::InvalidResponse,
            detail: "classifier output did not contain a JSON object".into(),
        });
    };
    let parsed: RawClassifierOutput =
        serde_json::from_str(json_slice).map_err(|err| ClassifierFailure {
            kind: AutoReviewFailureKind::InvalidResponse,
            detail: format!("invalid classifier JSON: {err}"),
        })?;
    let decision = match parsed.decision.trim().to_ascii_lowercase().as_str() {
        "allow" | "approve" => agent::SmartModeClassifierDecision::Allow,
        "block" | "deny" | "ask" => agent::SmartModeClassifierDecision::Block,
        other => {
            return Err(ClassifierFailure {
                kind: AutoReviewFailureKind::InvalidResponse,
                detail: format!("unknown classifier decision: {other}"),
            });
        }
    };
    Ok(agent::SmartModeClassifierSuccess {
        decision: decision as i32,
        block_reason: parsed
            .block_reason
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        action_description: parsed
            .action_description
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        irreversible: parsed.irreversible,
        high_stakes: parsed.high_stakes,
        ..Default::default()
    })
}

pub fn build_classifier_user_prompt(request: &ai::ClassifyAgentAutoReviewRequest) -> String {
    let mut lines = Vec::new();
    if let Some(mode) = request.mode.as_deref().filter(|s| !s.trim().is_empty()) {
        lines.push(format!("Mode: {}", mode.trim()));
    }
    if !request.workspace_paths.is_empty() {
        lines.push(format!(
            "Workspaces: {}",
            request.workspace_paths.join(", ")
        ));
    }
    if let Some(args) = request.args.as_ref() {
        if let Some(target) = args.target.as_ref() {
            lines.push(format!("Action: {}", target.action));
            if let Some(arguments) = target.arguments.as_ref() {
                lines.push(format!("Arguments: {arguments:?}"));
            }
        }
        if !args.conversation_context.is_empty() {
            lines.push("Recent conversation context:".into());
            for msg in args.conversation_context.iter().rev().take(6).rev() {
                let snippet: String = msg.content.chars().take(600).collect();
                lines.push(format!("- [{}]: {}", msg.role, snippet));
            }
        }
    }
    lines.join("\n")
}

pub async fn classify_with_local_model(
    provider: Arc<dyn Provider>,
    model_id: &str,
    request: &ai::ClassifyAgentAutoReviewRequest,
    settings: &ReviewSettings,
    deadline: Instant,
) -> Result<agent::SmartModeClassifierSuccess, ClassifierFailure> {
    let user_prompt = build_classifier_user_prompt(request);
    let max_attempts = if settings.auto_review_retry_once {
        2
    } else {
        1
    };
    let mut last_failure = ClassifierFailure {
        kind: AutoReviewFailureKind::Config,
        detail: "no classification attempt ran".into(),
    };
    for attempt in 0..max_attempts {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ClassifierFailure {
                kind: AutoReviewFailureKind::Timeout,
                detail: "classifier deadline exceeded".into(),
            });
        }
        match run_single_attempt(provider.clone(), model_id, &user_prompt, remaining).await {
            Ok(decision) => return Ok(decision),
            Err(failure) => {
                let should_retry = attempt + 1 < max_attempts && failure.kind.is_transient();
                last_failure = failure;
                if !should_retry {
                    break;
                }
            }
        }
    }
    Err(last_failure)
}

async fn run_single_attempt(
    provider: Arc<dyn Provider>,
    model_id: &str,
    user_prompt: &str,
    timeout: Duration,
) -> Result<agent::SmartModeClassifierSuccess, ClassifierFailure> {
    let call_id = format!("auto-review-{}", uuid::Uuid::new_v4());
    let invocation = ModelInvocation {
        call_id: call_id.clone(),
        run_id: call_id.clone(),
        conversation_id: call_id,
        provider_call_index: 0,
        request: Arc::new(ModelRequest::new(
            PromptSpec {
                instructions: AUTO_REVIEW_SYSTEM_PROMPT.to_owned(),
                tools: Vec::new(),
            },
            ModelSpec {
                max_output_tokens: Some(CLASSIFIER_MAX_OUTPUT_TOKENS),
                ..ModelSpec::new(model_id.to_owned())
            },
            vec![ProjectedMessage {
                message_id: "auto-review".into(),
                role: Role::User,
                content: ProjectedContent::Parts(vec![ContentPart::Text {
                    text: user_prompt.to_owned(),
                }]),
            }],
        )),
    };
    let cancellation = CancellationToken::new();
    let stream = provider.stream(invocation, cancellation.clone());
    let mut accumulated = String::new();
    let run = async {
        futures_util::pin_mut!(stream);
        while let Some(item) = stream.next().await {
            match item {
                Ok(ModelEvent::TextDelta(delta)) => accumulated.push_str(&delta),
                Ok(ModelEvent::Done(_)) => break,
                Ok(_) => {}
                Err(error) => return Err(classify_error(error)),
            }
        }
        Ok(())
    };
    match tokio::time::timeout(timeout, run).await {
        Err(_) => {
            cancellation.cancel();
            Err(ClassifierFailure {
                kind: AutoReviewFailureKind::Timeout,
                detail: format!("timed out after {}ms", timeout.as_millis()),
            })
        }
        Ok(Err(failure)) => Err(failure),
        Ok(Ok(())) => parse_classifier_output(&accumulated),
    }
}

fn classify_error(error: Error) -> ClassifierFailure {
    let text = error.to_string();
    let lower = text.to_ascii_lowercase();
    let kind = if lower.contains("401") || lower.contains("403") || lower.contains("unauthorized") {
        AutoReviewFailureKind::Auth
    } else if lower.contains("timeout") || lower.contains("timed out") {
        AutoReviewFailureKind::Timeout
    } else if lower.contains("status") || lower.contains("429") || lower.contains("50") {
        AutoReviewFailureKind::UpstreamStatus
    } else if lower.contains("connect") || lower.contains("dns") || lower.contains("network") {
        AutoReviewFailureKind::Network
    } else {
        AutoReviewFailureKind::Config
    };
    ClassifierFailure { kind, detail: text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_allow_and_block_and_rejects_empty_or_invalid_output() {
        let allow = parse_classifier_output(
            r#"{"decision":"allow","action_description":"Run cargo test","irreversible":false}"#,
        )
        .unwrap();
        assert_eq!(
            allow.decision,
            agent::SmartModeClassifierDecision::Allow as i32
        );

        let block = parse_classifier_output(
            "```json\n{\"decision\":\"block\",\"block_reason\":\"rm -rf\",\"irreversible\":true,\"high_stakes\":true}\n```",
        )
        .unwrap();
        assert_eq!(
            block.decision,
            agent::SmartModeClassifierDecision::Block as i32
        );
        assert_eq!(block.block_reason.as_deref(), Some("rm -rf"));
        assert_eq!(block.irreversible, Some(true));

        assert_eq!(
            parse_classifier_output("   ").unwrap_err().kind,
            AutoReviewFailureKind::EmptyResponse
        );
        assert_eq!(
            parse_classifier_output("not json").unwrap_err().kind,
            AutoReviewFailureKind::InvalidResponse
        );
    }

    #[test]
    fn replay_cache_reuses_stored_decision() {
        let cache = AutoReviewReplayCache::default();
        let req = ai::ClassifyAgentAutoReviewRequest {
            args: Some(agent::SmartModeClassifierArgs {
                tool_call_id: "tc-1".into(),
                parent_conversation_id: Some("conv-1".into()),
                target: Some(agent::SmartModeRiskTarget {
                    action: "shell".into(),
                    arguments: None,
                }),
                conversation_context: Vec::new(),
            }),
            ..Default::default()
        };
        let key = replay_cache_key(&req).unwrap();
        let decision = manual_block_result();
        cache.put(key.clone(), decision.clone());
        assert_eq!(cache.get(&key), Some(decision));
    }

    #[test]
    fn explicit_decision_detection_distinguishes_allow_block_from_errors() {
        let explicit = ai::ClassifyAgentAutoReviewResponse {
            result: Some(agent::SmartModeClassifierResult {
                result: Some(agent::smart_mode_classifier_result::Result::Success(
                    manual_block_result(),
                )),
            }),
            server_duration_ms: Some(12),
        };
        assert!(has_explicit_decision(&explicit));

        let error_resp = ai::ClassifyAgentAutoReviewResponse {
            result: Some(agent::SmartModeClassifierResult {
                result: Some(agent::smart_mode_classifier_result::Result::Error(
                    agent::SmartModeClassifierError {
                        error: "upstream boom".into(),
                    },
                )),
            }),
            server_duration_ms: Some(12),
        };
        assert!(!has_explicit_decision(&error_resp));
    }
}
