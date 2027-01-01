//! Cursor is the UI for this branch. The selected CLI runs the agent loop.
use super::generation::RunGeneration;
use crate::{
    cursor::{
        checkpoint::{history_key, CheckpointBuilder},
        compile,
        conversation::{ConversationDependencies, RunFinish, TransportFinish},
        protocol::{events, proto::agent::v1 as pb},
        services::blob_sync::BlobSynchronizer,
        transport::TransportHandle,
    },
    plugin::agent::{Kind, Trace},
    Error, Result,
};

const MAX_PROMPT_BYTES: usize = 256 * 1024;

pub(super) fn selection(request: &pb::AgentRunRequest) -> Option<(Kind, &str)> {
    Kind::selection(compile::selected_model_id(request)?)
}

fn variant<'a>(request: &'a pb::AgentRunRequest, model: &'a str) -> (&'a str, Option<&'a str>) {
    let (id, variant) = model
        .strip_suffix(']')
        .and_then(|id| id.split_once("[reasoning="))
        .map_or((model, None), |(id, effort)| (id, Some(effort)));
    let explicit = request
        .requested_model
        .as_ref()
        .and_then(|m| {
            m.parameters
                .iter()
                .find(|p| matches!(p.id.as_str(), "reasoning" | "effort"))
        })
        .map(|p| p.value.trim())
        .filter(|v| !v.is_empty());
    (id, explicit.or(variant))
}

pub(super) async fn run(
    handle: &TransportHandle,
    dependencies: &ConversationDependencies,
    blob_sync: BlobSynchronizer,
    generation: &RunGeneration,
    model: (Kind, &str),
) -> RunFinish {
    let task = turn(handle, dependencies, blob_sync, &generation.request, model);
    tokio::pin!(task);
    let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(5));
    heartbeat.tick().await;
    loop {
        tokio::select! {
            biased;
            _ = generation.superseded.cancelled() => return RunFinish::Transport(TransportFinish::Cancelled),
            _ = generation.acp_cancel.cancelled() => return RunFinish::Transport(TransportFinish::Cancelled),
            result = &mut task => return result.unwrap_or_else(|err| RunFinish::Transport(TransportFinish::Failed(err))),
            _ = heartbeat.tick() => {
                if handle.emit(&events::heartbeat()).is_err() {
                    return RunFinish::Transport(TransportFinish::Cancelled);
                }
            }
        }
    }
}

fn prompt(user: &pb::UserMessage) -> Result<String> {
    let mut parts = Vec::new();
    if let Some(selected) = &user.selected_context {
        if !selected.selected_images.is_empty()
            || !selected.selected_videos.is_empty()
            || !selected.selected_documents.is_empty()
        {
            return Err(Error::Protocol(
                "Agent 暂不支持多媒体附件，请发送文本或选择代码。".into(),
            ));
        }
        for file in &selected.files {
            parts.push(format!(
                "{}\n{}",
                file.relative_path.as_ref().unwrap_or(&file.path),
                file.content
            ));
        }
        for code in &selected.code_selections {
            parts.push(format!(
                "{}\n{}",
                code.relative_path.as_ref().unwrap_or(&code.path),
                code.content
            ));
        }
    }
    parts.push(user.text.clone());
    let text = parts.join("\n\n");
    if text.trim().is_empty() || text.len() > MAX_PROMPT_BYTES {
        return Err(Error::Protocol(
            "Agent 需要非空文本，单次最多 256 KiB。".into(),
        ));
    }
    Ok(text)
}

async fn turn(
    handle: &TransportHandle,
    dependencies: &ConversationDependencies,
    blob_sync: BlobSynchronizer,
    request: &pb::AgentRunRequest,
    model: (Kind, &str),
) -> Result<RunFinish> {
    let (kind, model) = model;
    if handle.parent().is_some() || request.subagent_type_name.is_some() || model.is_empty() {
        return Err(Error::Protocol("Agent 仅支持直接对话。".into()));
    }
    let Some(pb::conversation_action::Action::UserMessageAction(action)) =
        request.action.as_ref().and_then(|a| a.action.as_ref())
    else {
        return Err(Error::Protocol("Agent 仅支持用户消息。".into()));
    };
    let mut user = action
        .user_message
        .clone()
        .ok_or_else(|| Error::Protocol("Missing agent user message".into()))?;
    if user.is_simulated_msg == Some(true) {
        return Err(Error::Protocol("Agent 需要直接发送用户消息。".into()));
    }
    compile::synthesize_message_id(&mut user);
    let conversation = handle.conversation_id().unwrap_or(handle.request_id());
    let disabled = || {
        Error::Protocol("请在 CR BYOK 的对应 Agent 插件中登录、连接并开启 Cursor 模型列表。".into())
    };
    let cursor = dependencies
        .plugins
        .as_ref()
        .ok_or_else(disabled)?
        .cursor_agent(kind)
        .await
        .ok_or_else(disabled)?;
    if request
        .conversation_state
        .as_ref()
        .is_some_and(|state| !state.pending_tool_calls.is_empty())
    {
        return Err(Error::Protocol(
            "请先结束当前工具调用，再切换到 Agent。".into(),
        ));
    }
    let mut checkpoint = CheckpointBuilder::new(
        dependencies.store.clone(),
        blob_sync,
        None,
        request.conversation_state.clone(),
    );
    checkpoint
        .import_prefetched(&request.pre_fetched_blobs)
        .await?;
    checkpoint.resolve_user_text(&mut user).await?;
    let prompt = prompt(&user)?;
    let mut session = cursor.checkout(conversation, checkpoint.history_key())?;
    let prompt = if session.is_fresh() {
        checkpoint.handoff_prompt(prompt, MAX_PROMPT_BYTES).await?
    } else {
        prompt
    };
    let mut text = String::new();
    handle.diagnostics.stage(handle.request_id(), "run_started");
    let (model, effort) = variant(request, model);
    let trace = Trace::new(
        &dependencies.store,
        "cursor",
        conversation,
        Some(
            request
                .run_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| handle.request_id()),
        ),
    );
    session
        .prompt(trace, model, effort, prompt, |chunk| {
            text.push_str(chunk);
            handle.emit(&events::server_interaction(
                pb::interaction_update::Message::TextDelta(pb::TextDeltaUpdate {
                    text: chunk.to_owned(),
                    is_server_notice: false,
                }),
            ))
        })
        .await?;
    if text.is_empty() {
        return Err(Error::Protocol("Agent 未返回文本。".into()));
    }
    let state = checkpoint.agent_turn(user, &text).await?;
    checkpoint.publish(handle, &state).await?;
    handle.emit(&events::turn_ended(None))?;
    session.commit(history_key(&state));
    Ok(RunFinish::TurnCompleted {
        background_pending: false,
        conversation_state: Box::new(state),
        final_text: text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_app_server_uses_agent_history_path() {
        let request = pb::AgentRunRequest {
            requested_model: Some(pb::RequestedModel {
                model_id: "app-server:codex:gpt-test[reasoning=high]".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            selection(&request),
            Some((Kind::Codex, "gpt-test[reasoning=high]"))
        );
    }

    #[test]
    fn acp_accepts_variant_ids_and_explicit_reasoning() {
        let mut request = pb::AgentRunRequest::default();
        assert_eq!(
            variant(&request, "neon[reasoning=xhigh]"),
            ("neon", Some("xhigh"))
        );
        request.requested_model = Some(pb::RequestedModel {
            model_id: "acp:antigravity:neon".into(),
            parameters: vec![pb::requested_model::ModelParameterValue {
                id: "reasoning".into(),
                value: "low".into(),
            }],
            ..Default::default()
        });
        assert_eq!(
            variant(&request, selection(&request).unwrap().1),
            ("neon", Some("low"))
        );
    }

    #[test]
    fn send_only_explicit_text_files_and_selected_code() {
        let user = pb::UserMessage {
            text: "review".into(),
            selected_context: Some(pb::SelectedContext {
                extra_context: vec!["private context".into()],
                files: vec![pb::SelectedFile {
                    path: "/private/path/a".into(),
                    relative_path: Some("a".into()),
                    content: "file body".into(),
                }],
                code_selections: vec![pb::SelectedCodeSelection {
                    path: "b".into(),
                    content: "selection".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            prompt(&user).unwrap(),
            "a\nfile body\n\nb\nselection\n\nreview"
        );
        let mut image = user;
        image
            .selected_context
            .as_mut()
            .unwrap()
            .selected_images
            .push(Default::default());
        assert!(prompt(&image).is_err());
    }
}
