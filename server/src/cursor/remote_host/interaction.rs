//! Keep the Cursor question variant paired with its matching answer.
use super::adapter::{
    CursorInteractionOption, CursorInteractionQuestion, CursorPendingInteraction, CursorVerdict,
};
use crate::{
    cursor::protocol::proto::agent::v1::{
        self as pb, agent_host_approval_operation::Details,
        agent_host_pending_interaction::Question, interaction_query, interaction_response,
        respond_to_agent_host_interaction_request::Answer,
    },
    Error, Result,
};

pub(super) fn pending_interaction(
    input: pb::AgentHostPendingInteraction,
) -> CursorPendingInteraction {
    let mut item = CursorPendingInteraction {
        interaction_id: input.interaction_id,
        turn_id: input.turn_id,
        query_id: 0,
        kind: "desktop".into(),
        title: "Cursor".into(),
        detail: String::new(),
        questions: Vec::new(),
    };
    let (kind, title, detail) = match input.question {
        Some(Question::InteractionQuery(query)) => {
            return map_pending_interaction(item.interaction_id, item.turn_id, &query)
        }
        Some(Question::ExecApproval(exec)) => match exec.operation.and_then(|op| op.details) {
            Some(Details::Shell(v)) if !v.command.trim().is_empty() => {
                let mut parts = vec![v.command, v.working_directory];
                if let Some(reason) = v.reason {
                    parts.push(reason);
                }
                let kind = if v.is_sandbox_enabled == Some(false) {
                    "exec_shell_unsandboxed"
                } else {
                    "exec_shell"
                };
                (kind, "Shell", parts.join("\n"))
            }
            Some(Details::Write(v)) if !v.path.is_empty() && !v.diff_string.trim().is_empty() => (
                "exec_write",
                "Write file",
                format!("{}\n{}\n{}", v.path, v.reason, v.diff_string),
            ),
            Some(Details::Read(v)) if !v.path.is_empty() => (
                "exec_read",
                "Read file",
                format!("{}\n{}", v.path, v.reason.unwrap_or_default()),
            ),
            Some(Details::Delete(v)) if !v.path.is_empty() => {
                ("exec_delete", "Delete file", v.path)
            }
            Some(Details::Mcp(v)) => ("desktop", "MCP", format!("{} · {}", v.name, v.tool_name)),
            _ => return item,
        },
        Some(Question::McpElicitation(v)) => (
            "desktop",
            "MCP",
            format!("{} · {}", v.server_name, v.tool_name),
        ),
        None => return item,
    };
    item.title = title.into();
    item.kind = kind.into();
    item.detail = detail;
    item
}

pub(super) fn response(
    pending: &CursorPendingInteraction,
    verdict: &CursorVerdict,
) -> Result<Answer> {
    let invalid = || Error::Config("Review this request in Cursor".into());
    if pending.kind.starts_with("exec_") {
        let reason = match verdict {
            CursorVerdict::Approve => None,
            CursorVerdict::Reject { reason } => (!reason.is_empty()).then(|| reason.clone()),
            CursorVerdict::Answers { .. } => return Err(invalid()),
        };
        return Ok(Answer::ExecApproval(pb::AgentHostApprovalResult {
            approved: matches!(verdict, CursorVerdict::Approve),
            reason,
            answered_by_the_person: Some(true),
        }));
    }
    if matches!(verdict, CursorVerdict::Answers { .. }) != (pending.kind == "ask_question") {
        return Err(invalid());
    }
    let reply = build_interaction_response(pending, verdict);
    if reply.result.is_none() {
        return Err(invalid());
    }
    Ok(Answer::InteractionResponse(reply))
}

fn map_pending_interaction(
    interaction_id: String,
    turn_id: String,
    query: &pb::InteractionQuery,
) -> CursorPendingInteraction {
    let query_id = query.id;
    let mut kind = "desktop".to_owned();
    let mut title = "Approval required".to_owned();
    let mut detail = String::new();
    let mut questions = Vec::new();

    if let Some(inner) = query.query.as_ref() {
        match inner {
            interaction_query::Query::AskQuestionInteractionQuery(q) => {
                kind = "ask_question".into();
                if let Some(args) = &q.args {
                    if !args.title.is_empty() {
                        title = args.title.clone();
                    }
                    questions = args
                        .questions
                        .iter()
                        .map(|item| CursorInteractionQuestion {
                            id: item.id.clone(),
                            prompt: item.prompt.clone(),
                            allow_multiple: item.allow_multiple,
                            options: item
                                .options
                                .iter()
                                .map(|opt| CursorInteractionOption {
                                    id: opt.id.clone(),
                                    label: opt.label.clone(),
                                })
                                .collect(),
                        })
                        .collect();
                }
            }
            interaction_query::Query::SwitchModeRequestQuery(q) => {
                if let Some(a) = &q.args {
                    detail = format!(
                        "{}\n{}",
                        a.target_mode_id,
                        a.explanation.as_deref().unwrap_or_default()
                    );
                }
                kind = "switch_mode".into();
                title = "Switch mode".into();
            }
            interaction_query::Query::CreatePlanRequestQuery(plan) => {
                kind = "create_plan".into();
                title = plan
                    .args
                    .as_ref()
                    .map(|a| a.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Approve plan".into());
                detail = plan
                    .args
                    .as_ref()
                    .map(|a| a.overview.clone())
                    .unwrap_or_default();
            }
            interaction_query::Query::WebSearchRequestQuery(q) => {
                if let Some(a) = &q.args {
                    detail = a.search_term.clone();
                }
                kind = "web_search".into();
                title = "Allow web search".into();
            }
            interaction_query::Query::WebFetchRequestQuery(q) => {
                if let Some(a) = &q.args {
                    detail = a.url.clone();
                }
                kind = "web_fetch".into();
                title = "Allow web fetch".into();
            }
            _ => {}
        }
    }

    if (kind == "ask_question" && questions.is_empty())
        || (matches!(kind.as_str(), "web_fetch" | "web_search" | "switch_mode")
            && detail.trim().is_empty())
    {
        kind = "desktop".into();
    }
    CursorPendingInteraction {
        interaction_id,
        turn_id,
        query_id,
        kind,
        title,
        detail,
        questions,
    }
}

fn build_interaction_response(
    pending: &CursorPendingInteraction,
    verdict: &CursorVerdict,
) -> pb::InteractionResponse {
    let result = match pending.kind.as_str() {
        "ask_question" => {
            let ask_result = match verdict {
                CursorVerdict::Answers { answers } => pb::AskQuestionResult {
                    result: Some(pb::ask_question_result::Result::Success(
                        pb::AskQuestionSuccess {
                            answers: answers
                                .iter()
                                .map(|a| pb::ask_question_success::Answer {
                                    question_id: a.question_id.clone(),
                                    selected_option_ids: a.selected_option_ids.clone(),
                                    freeform_text: a.freeform_text.clone(),
                                })
                                .collect(),
                        },
                    )),
                },
                CursorVerdict::Approve => pb::AskQuestionResult {
                    result: Some(pb::ask_question_result::Result::Success(
                        pb::AskQuestionSuccess {
                            answers: Vec::new(),
                        },
                    )),
                },
                CursorVerdict::Reject { reason } => pb::AskQuestionResult {
                    result: Some(pb::ask_question_result::Result::Rejected(
                        pb::AskQuestionRejected {
                            reason: reason.clone(),
                        },
                    )),
                },
            };
            Some(
                interaction_response::Result::AskQuestionInteractionResponse(
                    pb::AskQuestionInteractionResponse {
                        result: Some(ask_result),
                    },
                ),
            )
        }
        "switch_mode" => {
            let inner = match verdict {
                CursorVerdict::Approve | CursorVerdict::Answers { .. } => {
                    pb::switch_mode_request_response::Result::Approved(
                        pb::switch_mode_request_response::Approved {},
                    )
                }
                CursorVerdict::Reject { reason } => {
                    pb::switch_mode_request_response::Result::Rejected(
                        pb::switch_mode_request_response::Rejected {
                            reason: reason.clone(),
                        },
                    )
                }
            };
            Some(interaction_response::Result::SwitchModeRequestResponse(
                pb::SwitchModeRequestResponse {
                    result: Some(inner),
                },
            ))
        }
        "create_plan" => {
            let inner = match verdict {
                CursorVerdict::Approve | CursorVerdict::Answers { .. } => {
                    pb::create_plan_result::Result::Success(pb::CreatePlanSuccess {})
                }
                CursorVerdict::Reject { reason } => {
                    pb::create_plan_result::Result::Error(pb::CreatePlanError {
                        error: reason.clone(),
                    })
                }
            };
            Some(interaction_response::Result::CreatePlanRequestResponse(
                pb::CreatePlanRequestResponse {
                    result: Some(pb::CreatePlanResult {
                        plan_uri: String::new(),
                        result: Some(inner),
                    }),
                },
            ))
        }
        "web_search" => {
            let inner = match verdict {
                CursorVerdict::Approve | CursorVerdict::Answers { .. } => {
                    pb::web_search_request_response::Result::Approved(
                        pb::web_search_request_response::Approved {},
                    )
                }
                CursorVerdict::Reject { reason } => {
                    pb::web_search_request_response::Result::Rejected(
                        pb::web_search_request_response::Rejected {
                            reason: reason.clone(),
                        },
                    )
                }
            };
            Some(interaction_response::Result::WebSearchRequestResponse(
                pb::WebSearchRequestResponse {
                    result: Some(inner),
                },
            ))
        }
        "web_fetch" => {
            let inner = match verdict {
                CursorVerdict::Approve | CursorVerdict::Answers { .. } => {
                    pb::web_fetch_request_response::Result::Approved(
                        pb::web_fetch_request_response::Approved {},
                    )
                }
                CursorVerdict::Reject { reason } => {
                    pb::web_fetch_request_response::Result::Rejected(
                        pb::web_fetch_request_response::Rejected {
                            reason: reason.clone(),
                        },
                    )
                }
            };
            Some(interaction_response::Result::WebFetchRequestResponse(
                pb::WebFetchRequestResponse {
                    result: Some(inner),
                },
            ))
        }
        _ => None,
    };

    pb::InteractionResponse {
        id: pending.query_id,
        result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    #[test]
    fn exec_approval_answers_only_the_current_request() {
        // Field 4 of a pending interaction is an exec approval, operation.shell is also field 4.
        let bytes = b"\x22\x09\x12\x07\x22\x05\x0a\x03pwd";
        let pending =
            pending_interaction(pb::AgentHostPendingInteraction::decode(bytes.as_slice()).unwrap());
        assert_eq!(pending.kind, "exec_shell");
        assert_eq!(pending.detail.trim(), "pwd");
        for verdict in [
            CursorVerdict::Approve,
            CursorVerdict::Reject {
                reason: "wait".into(),
            },
        ] {
            let request = pb::RespondToAgentHostInteractionRequest {
                answer: Some(response(&pending, &verdict).unwrap()),
                ..Default::default()
            };
            let encoded = request.encode_to_vec();
            assert_eq!(encoded[0], 0x22);
            let Some(Answer::ExecApproval(a)) = request.answer else {
                panic!()
            };
            assert_eq!(a.approved, matches!(verdict, CursorVerdict::Approve));
            assert_eq!(
                a.reason.as_deref(),
                if a.approved { None } else { Some("wait") }
            );
        }
    }
    #[test]
    fn unknown_or_form_based_questions_are_desktop_only() {
        for question in [
            None,
            Some(Question::McpElicitation(Default::default())),
            Some(Question::ExecApproval(Default::default())),
        ] {
            let item = pending_interaction(pb::AgentHostPendingInteraction {
                question,
                ..Default::default()
            });
            assert_eq!(item.kind, "desktop");
            assert!(response(&item, &CursorVerdict::Approve).is_err());
        }
    }
}
