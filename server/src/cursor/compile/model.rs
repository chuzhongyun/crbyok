//! Resolves Cursor model selections to configured provider models.
use crate::{
    cursor::protocol::proto::agent::v1 as pb,
    model::{
        parse_token_count, ModelLatency, ModelSpec, ReasoningSpec, SubagentKind,
        SubagentModelOverride,
    },
    Error, Result,
};

pub(crate) fn selected_model_id(request: &pb::AgentRunRequest) -> Option<&str> {
    request
        .requested_model
        .as_ref()
        .map(|m| m.model_id.as_str())
        .filter(|id| !id.is_empty())
        .or_else(|| {
            request
                .model_details
                .as_ref()
                .map(|m| m.model_id.as_str())
                .filter(|id| !id.is_empty())
        })
}

pub fn requested_model(request: &pb::AgentRunRequest) -> Result<ModelSpec> {
    let details = request.model_details.as_ref();
    let model = if let Some(requested) = request.requested_model.as_ref() {
        from_requested(requested, details)?
    } else if let Some(model_id) = details
        .map(|model| model.model_id.as_str())
        .filter(|model| !model.is_empty())
    {
        ModelSpec {
            model_id: model_id.into(),
            display_name: details
                .map(|model| model.display_name.clone())
                .filter(|name| !name.is_empty()),
            reasoning: ReasoningSpec {
                enabled: details.is_some_and(|model| model.thinking_details.is_some()),
                effort: None,
                budget_tokens: None,
            },
            latency: ModelLatency::Standard,
            latency_explicit: false,
            max_output_tokens: None,
            compact_at: None,
            context_window_tokens: None,
            supports_image_generation: false,
            extra_params: serde_json::json!({}),
        }
    } else {
        return Err(Error::Protocol("Cursor Run does not select a model".into()));
    };
    Ok(model)
}

/// Inherits parent reasoning effort/thinking, Fast latency, and context window
/// onto a child subagent request whenever the child did not explicitly specify
/// those parameters itself.
pub fn inherit_parent_params(
    model: &mut ModelSpec,
    request: &pb::AgentRunRequest,
    parent: &ModelSpec,
) {
    let requested = request.requested_model.as_ref();
    let has_param = |names: &[&str]| {
        requested.is_some_and(|req| {
            req.parameters
                .iter()
                .any(|param| names.contains(&param.id.as_str()) && !param.value.trim().is_empty())
        })
    };
    let explicit_max_mode = requested.is_some_and(|req| req.max_mode);
    let explicit_effort = has_param(&["effort", "reasoning"]);
    let explicit_thinking = has_param(&["thinking"]);
    let explicit_fast = has_param(&["fast"]);
    let explicit_context = has_param(&["context"]);

    if !explicit_effort && model.reasoning.effort.is_none() {
        model.reasoning.effort = parent.reasoning.effort.clone();
    }
    if model.reasoning.budget_tokens.is_none() {
        model.reasoning.budget_tokens = parent.reasoning.budget_tokens;
    }
    if !explicit_thinking && !explicit_max_mode && !model.reasoning.enabled {
        model.reasoning.enabled = parent.reasoning.enabled;
    }
    if !explicit_fast && !model.latency_explicit && model.latency == ModelLatency::Standard {
        model.latency = parent.latency.clone();
    }
    if !explicit_context && model.context_window_tokens.is_none() {
        model.context_window_tokens = parent.context_window_tokens;
    }
    model.reasoning.enabled |=
        model.reasoning.effort.is_some() || model.reasoning.budget_tokens.is_some();
}

pub fn overrides(
    request: &pb::AgentRunRequest,
) -> Result<Vec<(SubagentKind, SubagentModelOverride)>> {
    request
        .subagent_model_overrides
        .iter()
        .map(|value| {
            use pb::subagent_model_override::Selection;
            let kind = subagent_kind(&value.subagent_type);
            let selection = match value.selection.as_ref() {
                Some(Selection::Model(model)) => {
                    if model.model_id == "default" {
                        SubagentModelOverride::Inherit
                    } else {
                        SubagentModelOverride::Explicit(from_requested(model, None)?)
                    }
                }
                Some(Selection::Inherit(true)) => SubagentModelOverride::Inherit,
                Some(Selection::Disabled(true)) => SubagentModelOverride::Disabled,
                None | Some(Selection::Inherit(false) | Selection::Disabled(false)) => {
                    return Err(Error::Protocol(format!(
                        "Cursor subagent model override {} has no active selection",
                        value.subagent_type
                    )))
                }
            };
            Ok((kind, selection))
        })
        .collect()
}

pub fn subagent_kind(value: &str) -> SubagentKind {
    if value == "generalPurpose" {
        SubagentKind::GeneralPurpose
    } else {
        SubagentKind::Named(value.into())
    }
}

fn from_requested(
    model: &pb::RequestedModel,
    details: Option<&pb::ModelDetails>,
) -> Result<ModelSpec> {
    let mut spec = ModelSpec {
        model_id: model.model_id.clone(),
        display_name: details
            .map(|model| model.display_name.clone())
            .filter(|name| !name.is_empty()),
        reasoning: ReasoningSpec {
            enabled: model.max_mode
                || details.is_some_and(|model| model.thinking_details.is_some()),
            effort: None,
            budget_tokens: None,
        },
        latency: ModelLatency::Standard,
        latency_explicit: false,
        max_output_tokens: None,
        compact_at: None,
        context_window_tokens: None,
        supports_image_generation: false,
        extra_params: serde_json::json!({}),
    };
    for parameter in &model.parameters {
        match parameter.id.as_str() {
            "effort" | "reasoning" => {
                let effort = parameter.value.trim();
                if effort == "none" && spec.model_id.starts_with(crate::provider::routing::PREFIX) {
                    spec.reasoning.enabled = false;
                    spec.reasoning.effort = Some(effort.into());
                } else {
                    spec.reasoning.effort =
                        (effort != "none" && !effort.is_empty()).then(|| effort.to_string());
                    spec.reasoning.enabled |= spec.reasoning.effort.is_some();
                }
            }
            "thinking" => spec.reasoning.enabled |= parse_bool(parameter)?,
            "fast" => {
                spec.latency_explicit = true;
                spec.latency = if parse_bool(parameter)? {
                    ModelLatency::Fast
                } else {
                    ModelLatency::Standard
                };
            }
            "context" => {
                spec.context_window_tokens =
                    Some(parse_token_count(&parameter.value).ok_or_else(|| {
                        Error::Protocol(format!(
                            "invalid Cursor context token count: {}",
                            parameter.value
                        ))
                    })?);
            }
            _ => {}
        }
    }
    Ok(spec)
}

fn parse_bool(parameter: &pb::requested_model::ModelParameterValue) -> Result<bool> {
    match parameter.value.as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Error::Protocol(format!(
            "invalid Cursor boolean model parameter {}={}",
            parameter.id, parameter.value
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_model_selection_reaches_the_run_budget_and_reasoning() {
        let params = remote_protocol::LinkModelParams {
            context: Some("1m".into()),
            effort: Some("max".into()),
            fast: Some(true),
        };
        let requested = crate::cursor::remote_host::build_requested_model("flash", Some(&params));
        let model = requested_model(&pb::AgentRunRequest {
            requested_model: Some(requested),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(model.context_window_tokens, Some(1_000_000));
        assert!(model.reasoning.enabled);
        assert_eq!(model.reasoning.effort.as_deref(), Some("max"));
        assert_eq!(model.latency, ModelLatency::Fast);
    }

    #[test]
    fn ignores_unknown_cursor_model_parameters() {
        let requested = pb::RequestedModel {
            model_id: "test-model".into(),
            parameters: vec![pb::requested_model::ModelParameterValue {
                id: "optimize_for".into(),
                value: "quality".into(),
            }],
            ..Default::default()
        };

        let model = from_requested(&requested, None).expect("unknown parameter should be ignored");

        assert_eq!(model.model_id, "test-model");
        assert_eq!(model.latency, ModelLatency::Standard);
        assert!(!model.reasoning.enabled);
    }

    #[test]
    fn subagent_inherits_parent_reasoning_fast_and_context_unless_explicitly_set() {
        let parent = ModelSpec {
            model_id: "claude-sonnet".into(),
            display_name: None,
            reasoning: ReasoningSpec {
                enabled: true,
                effort: Some("high".into()),
                budget_tokens: Some(16_000),
            },
            latency: ModelLatency::Fast,
            latency_explicit: true,
            max_output_tokens: None,
            compact_at: None,
            context_window_tokens: Some(1_000_000),
            supports_image_generation: false,
            extra_params: serde_json::json!({}),
        };

        let bare_child_req = pb::AgentRunRequest {
            requested_model: Some(pb::RequestedModel {
                model_id: "claude-sonnet".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut child = requested_model(&bare_child_req).unwrap();
        inherit_parent_params(&mut child, &bare_child_req, &parent);
        assert!(child.reasoning.enabled);
        assert_eq!(child.reasoning.effort.as_deref(), Some("high"));
        assert_eq!(child.reasoning.budget_tokens, Some(16_000));
        assert_eq!(child.latency, ModelLatency::Fast);
        assert_eq!(child.context_window_tokens, Some(1_000_000));

        // Explicit child overrides must not be clobbered by parent settings.
        let explicit_child_req = pb::AgentRunRequest {
            requested_model: Some(pb::RequestedModel {
                model_id: "claude-sonnet".into(),
                parameters: vec![
                    pb::requested_model::ModelParameterValue {
                        id: "effort".into(),
                        value: "low".into(),
                    },
                    pb::requested_model::ModelParameterValue {
                        id: "fast".into(),
                        value: "false".into(),
                    },
                    pb::requested_model::ModelParameterValue {
                        id: "context".into(),
                        value: "200k".into(),
                    },
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut explicit_child = requested_model(&explicit_child_req).unwrap();
        inherit_parent_params(&mut explicit_child, &explicit_child_req, &parent);
        assert_eq!(explicit_child.reasoning.effort.as_deref(), Some("low"));
        assert_eq!(explicit_child.latency, ModelLatency::Standard);
        assert!(explicit_child.latency_explicit);
        assert_eq!(explicit_child.context_window_tokens, Some(200_000));
    }

    #[test]
    fn explicit_fast_false_blocks_model_preset_fast_override() {
        let req = pb::AgentRunRequest {
            requested_model: Some(pb::RequestedModel {
                model_id: "claude-sonnet".into(),
                parameters: vec![pb::requested_model::ModelParameterValue {
                    id: "fast".into(),
                    value: "false".into(),
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut explicit = requested_model(&req).unwrap();
        assert!(explicit.latency_explicit);

        let bare_req = pb::AgentRunRequest {
            requested_model: Some(pb::RequestedModel {
                model_id: "claude-sonnet".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut bare = requested_model(&bare_req).unwrap();
        assert!(!bare.latency_explicit);

        let config = crate::model::ModelConfig {
            id: "local".into(),
            provider_id: "prov".into(),
            sort_order: 0,
            display_name: "Sonnet".into(),
            group_name: None,
            provider_icon: String::new(),
            visible_clients: control_api::HarnessClient::all(),
            model_type: crate::model::ModelType::Anthropic,
            base_url: "https://example.invalid".into(),
            use_full_url: false,
            has_secret: true,
            tooltip_data: String::new(),
            model_id: "claude-sonnet".into(),
            reasoning_effort: None,
            openai_endpoint: String::new(),
            openai_extra_params_enabled: false,
            openai_extra_params: serde_json::json!({}),
            custom_headers_enabled: false,
            custom_headers: serde_json::json!({}),
            anthropic_extra_params_enabled: false,
            anthropic_extra_params: serde_json::json!({}),
            context_window_tokens: Some(1_000_000),
            max_completion_tokens: None,
            anthropic_max_tokens: None,
            anthropic_thinking_effort: Some("high".into()),
            thinking_budget_tokens: None,
            preset_context: Some("500k".into()),
            preset_effort: Some("medium".into()),
            preset_fast: Some(true),
            created_at_ms: 0,
            updated_at_ms: 0,
        };

        config.configure(&mut explicit);
        assert_eq!(explicit.latency, ModelLatency::Standard);
        assert_eq!(explicit.context_window_tokens, Some(500_000));
        assert_eq!(explicit.reasoning.effort.as_deref(), Some("medium"));

        config.configure(&mut bare);
        assert_eq!(bare.latency, ModelLatency::Fast);
        assert_eq!(bare.context_window_tokens, Some(500_000));
        assert_eq!(bare.reasoning.effort.as_deref(), Some("medium"));
    }
}
