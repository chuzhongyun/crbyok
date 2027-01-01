//! Compiles an AgentRunRequest into a PreparedRun.
use std::collections::BTreeMap;

use prost::Message as _;
use uuid::Uuid;

use crate::{
    cursor::prompting::{Mode, PromptCompiler},
    cursor::{
        checkpoint::messages,
        checkpoint::CheckpointBuilder,
        protocol::proto::agent::v1 as pb,
        services::blob_sync::BlobSynchronizer,
        services::context_sync::RequestContextSynchronizer,
        tools::runtime::{ExecContext, SubagentModel},
    },
    model::{
        CanonicalMessage, ContentPart, ConversationId, MessageContent, Origin, PreparedRun,
        PromptSpec, Role, RunAction, RunId, RunKind,
    },
    storage::{BlobId, Store},
    Error, Result,
};

use super::{break_messages, context, insert_messages, model};

struct ActionProjection {
    mode: i32,
    turn_user: Option<pb::UserMessage>,
    action_context: String,
    event_id: Option<String>,
    input_id: Option<String>,
    starts_turn: bool,
    compacting: bool,
    background_completion: bool,
}

pub struct CursorRunContext {
    pub agent_session_id: Option<String>,
    pub request_id: String,
    pub mode: i32,
    pub turn_user: Option<pb::UserMessage>,
    pub exec: ExecContext,
    pub dynamic_tools: BTreeMap<String, pb::McpToolDefinition>,
    pub checkpoint_prompt: PromptSpec,
    pub compacting: bool,
    pub background_completion: bool,
}

pub(crate) struct PrepareDependencies<'a> {
    pub compiler: &'a PromptCompiler,
    pub store: &'a Store,
    pub plugins: Option<&'a crate::plugin::PluginRegistry>,
    pub checkpoint: &'a CheckpointBuilder,
    pub blob_sync: &'a BlobSynchronizer,
    pub context_sync: &'a RequestContextSynchronizer,
    pub local_rules_dir: Option<&'a std::path::Path>,
    pub parent_model: Option<&'a crate::model::ModelSpec>,
}

pub(crate) async fn prepare(
    request_id: &str,
    request: &pb::AgentRunRequest,
    dependencies: PrepareDependencies<'_>,
) -> Result<(PreparedRun, CursorRunContext)> {
    let PrepareDependencies {
        compiler,
        plugins,
        store,
        checkpoint,
        blob_sync,
        context_sync,
        local_rules_dir,
        parent_model,
    } = dependencies;
    checkpoint
        .import_prefetched(&request.pre_fetched_blobs)
        .await?;
    let conversation_id = ConversationId::new(
        request
            .conversation_id
            .clone()
            .unwrap_or_else(|| request_id.into()),
    );
    let run_id = execution_run_id(request_id);
    let mut base_messages = if request.conversation_state.is_some() {
        Some(
            checkpoint
                .hydrate_messages(request.conversation_state.as_ref())
                .await?,
        )
    } else {
        None
    };
    if let Some(trace) = blob_sync.trace() {
        let hydrated_messages = base_messages.as_deref().unwrap_or_default();
        let hydrated_images = hydrated_messages
            .iter()
            .map(|message| match &message.content {
                MessageContent::Parts { parts } => parts
                    .iter()
                    .filter(|part| matches!(part, ContentPart::Image { .. }))
                    .count(),
                _ => 0,
            })
            .sum::<usize>();
        let history = request
            .action
            .as_ref()
            .and_then(|action| action.action.as_ref())
            .and_then(|action| match action {
                pb::conversation_action::Action::UserMessageAction(action) => {
                    action.conversation_history.as_ref()
                }
                _ => None,
            });
        let summary = serde_json::json!({
            "checkpoint_root_count": request.conversation_state.as_ref().map_or(0, |state| state.root_prompt_messages_json.len()),
            "checkpoint_turn_count": request.conversation_state.as_ref().map_or(0, |state| state.turns.len()),
            "conversation_history_message_count": history.map_or(0, |history| history.messages.len()),
            "hydrated_message_count": hydrated_messages.len(),
            "hydrated_image_count": hydrated_images,
            "selected_source": "root_prompt_messages_json",
        });
        let encoded = serde_json::to_vec(&summary)?;
        trace.artifact("history_projection", "byok_server", &encoded, summary);
    }
    let mut request_context = context::hydrate(request, context_sync).await?;
    if let Some(rules_dir) = local_rules_dir {
        context::merge_local_rules(&mut request_context, rules_dir);
    }
    let request_context = request_context;
    let ActionProjection {
        mode: mode_number,
        mut turn_user,
        action_context,
        mut event_id,
        input_id,
        starts_turn,
        compacting,
        background_completion,
    } = action(request)?;
    let checkpoint_mode = if request.subagent_type_name.is_some() {
        Mode::Subagent
    } else {
        mode_from_proto(mode_number)?
    };
    let mut model = model::requested_model(request)?;
    if let Some(parent_model) = parent_model {
        model::inherit_parent_params(&mut model, request, parent_model);
    }
    if model.model_id.starts_with(crate::provider::routing::PREFIX) {
        let (groups, capabilities, _) =
            crate::provider::routing::cursor_groups(store, plugins).await?;
        let group = groups
            .into_iter()
            .find(|m| m.id == model.model_id)
            .ok_or_else(|| crate::Error::Config("Cursor routing group unavailable".into()))?;
        model.display_name = Some(group.display_name.clone());
        model.compact_at = capabilities.get(&model.model_id).and_then(|c| c.compact_at);
        model.context_window_tokens = group
            .context_window_tokens
            .map(|n| model.context_window_tokens.map_or(n, |v| v.min(n)));
        model.max_output_tokens = model.max_output_tokens.or(group.max_output_tokens());
    } else if let Some(configured_model) = store.model(&model.model_id).await? {
        configured_model.configure(&mut model);
    }
    let images = if matches!(checkpoint_mode, Mode::Agent | Mode::Multitask)
        && !compacting
        && request.exclude_workspace_context != Some(true)
        && request.client_supports_inline_images != Some(false)
    {
        // Cursor can omit the entire environment on a user turn. Use the
        // live workspace only for file validation, never as new prompt history.
        let image_env = async {
            if request_context.env.is_some()
                || !matches!(
                    request
                        .action
                        .as_ref()
                        .and_then(|action| action.action.as_ref()),
                    Some(pb::conversation_action::Action::UserMessageAction(_))
                )
            {
                return request_context.env.clone();
            }
            match context_sync
                .load_with_timeout(conversation_id.as_str(), std::time::Duration::from_secs(5))
                .await
            {
                Ok(current) => current.env,
                Err(error) => {
                    tracing::warn!(request_id, kind = %error.kind(), "Cursor workspace unavailable for image generation");
                    None
                }
            }
        };
        crate::cursor::tools::image::prepare(store, plugins, image_env, run_id.to_string()).await?
    } else {
        None
    };
    model.supports_image_generation = images.is_some();
    let dynamic = context::dynamic_mcp(request, &request_context)?;
    let subagent_model_overrides = model::overrides(request)?;
    let subagents_disabled = subagent_model_overrides
        .first()
        .is_some_and(|(_, selection)| {
            matches!(selection, crate::model::SubagentModelOverride::Disabled)
        });
    let mut checkpoint_prompt = compiler.prompt_spec(
        checkpoint_mode,
        &model,
        &dynamic
            .values()
            .map(|(_, definition)| definition.clone())
            .collect::<Vec<_>>(),
        request.suppress_subagent_progress_update_tool == Some(true),
    )?;
    if subagents_disabled {
        checkpoint_prompt.tools.retain(|tool| tool.name != "Task");
    }
    let mut agents = Vec::new();
    if let (Some(plugins), Some(task)) = (
        plugins.filter(|_| {
            request.subagent_type_name.is_none() && parent_model.is_none() && !subagents_disabled
        }),
        checkpoint_prompt
            .tools
            .iter_mut()
            .find(|tool| tool.name == "Task"),
    ) {
        for kind in crate::plugin::agent::Kind::ALL {
            if let Some(delegate) = plugins.agent_delegate(kind).await {
                if crate::cursor::tools::agents::advertise(task, kind) {
                    agents.push(delegate);
                }
            }
        }
    }
    if context::mcp_catalog_is_compact(&request_context)
        && !checkpoint_prompt
            .tools
            .iter()
            .any(|tool| tool.name == "GetMcpTools")
    {
        if let Some(get_mcp_tools) = compiler.builtin_tool("GetMcpTools") {
            checkpoint_prompt.tools.push(get_mcp_tools);
        }
    }
    if request.subagent_type_name.is_none()
        && (crate::cursor::goal::active(request).is_some()
            || turn_user
                .as_ref()
                .and_then(crate::cursor::goal::objective)
                .is_some())
    {
        checkpoint_prompt
            .tools
            .push(crate::cursor::goal::update_tool());
    }
    let prompt = if compacting {
        compiler.prompt_spec(Mode::Compaction, &model, &[], false)?
    } else {
        checkpoint_prompt.clone()
    };
    let proposed_base_checkpoint_id = match base_messages.as_mut() {
        Some(messages) if !messages.is_empty() => {
            validate_prompt_root(messages)?;
            messages.retain(|message| {
                !(message.role == Role::System && message.origin == Origin::Prompt)
            });
            store.import_checkpoint(&conversation_id, messages).await?
        }
        Some(_) | None => store.ensure_conversation(&conversation_id).await?,
    };
    let base_checkpoint_id = match input_id.as_deref() {
        Some(input_id) => {
            store
                .anchor_input(&conversation_id, input_id, proposed_base_checkpoint_id)
                .await?
        }
        None => proposed_base_checkpoint_id,
    };
    // Recompute the event identity against its original context. Looking it up
    // against the post-turn roots can wrongly suppress the context just added.
    let anchor = if input_id.is_some()
        && proposed_base_checkpoint_id != base_checkpoint_id
        && base_messages.as_ref().is_some_and(|m| !m.is_empty())
    {
        Some(store.load_checkpoint_messages(base_checkpoint_id).await?)
    } else {
        None
    };
    let mut projected_user_context = if input_id.is_some()
        && !compacting
        && !background_completion
        && !crate::cursor::goal::is_continuation(request)
    {
        break_messages::compile_request_context(
            "identity",
            &request_context,
            anchor
                .as_deref()
                .or(base_messages.as_deref())
                .unwrap_or_default(),
        )?
    } else {
        None
    };
    if event_id.is_none() {
        if let (Some(input_id), Some(user)) = (input_id.as_deref(), turn_user.as_ref()) {
            event_id = Some(
                break_messages::user_event_id(
                    input_id,
                    checkpoint_mode,
                    user,
                    &request_context,
                    &action_context,
                    projected_user_context
                        .as_ref()
                        .map(|message| &message.content),
                    compiler,
                    blob_sync,
                )
                .await?,
            );
        }
    }
    let existing_runtime = match event_id.as_deref() {
        Some(event_id) => {
            store
                .message(&conversation_id, &format!("runtime:{event_id}"))
                .await?
        }
        _ => None,
    };
    let request_context_message = match event_id.as_deref() {
        Some(event_id) if !compacting && !background_completion => {
            let message_id = format!("request-context:{event_id}");
            match store.message(&conversation_id, &message_id).await? {
                Some(message) => Some(message),
                None if input_id.is_some() => projected_user_context.take().map(|mut message| {
                    message.message_id = message_id;
                    message
                }),
                None => break_messages::compile_request_context(
                    event_id,
                    &request_context,
                    base_messages.as_deref().unwrap_or_default(),
                )?,
            }
        }
        _ => None,
    };
    let mut initial_messages = if compacting {
        Vec::new()
    } else {
        match (turn_user.clone(), event_id) {
            (Some(mut user), Some(event_id)) if background_completion => {
                let (message, text) = match existing_runtime {
                    Some(message) => {
                        let text = runtime_message_text(&message)?;
                        (message, text)
                    }
                    None => {
                        break_messages::compile_background(
                            event_id,
                            &user,
                            &request_context,
                            &action_context,
                            blob_sync,
                        )
                        .await?
                    }
                };
                user.text = text;
                turn_user = Some(user);
                vec![message]
            }
            (Some(user), Some(event_id)) => {
                let runtime = match existing_runtime {
                    Some(message) => message,
                    None => {
                        break_messages::compile(
                            event_id,
                            checkpoint_mode,
                            &user,
                            &request_context,
                            &action_context,
                            compiler,
                            blob_sync,
                        )
                        .await?
                    }
                };
                request_context_message
                    .into_iter()
                    .chain(std::iter::once(runtime))
                    .collect()
            }
            (None, None) => Vec::new(),
            _ => {
                return Err(Error::Protocol(
                    "Cursor action has an incomplete runtime event".into(),
                ))
            }
        }
    };
    // An input anchor is the state *before* the user message. Cursor can
    // resend that action together with roots committed later in the same turn.
    let base_checkpoint_id =
        if let (Some(imported), Some(anchor)) = (base_messages.as_deref(), anchor) {
            let tail = imported.strip_prefix(anchor.as_slice()).ok_or_else(|| {
                Error::Protocol("Cursor input history conflicts with its original branch".into())
            })?;
            if initial_messages.is_empty()
                || !tail.starts_with(&initial_messages)
                || tail[initial_messages.len()..]
                    .iter()
                    .any(|m| m.role == Role::User && m.origin == Origin::Runtime)
            {
                return Err(Error::Protocol(
                    "Cursor input does not match the committed turn".into(),
                ));
            }
            if request
                .conversation_state
                .as_ref()
                .is_some_and(|s| !s.pending_tool_calls.is_empty())
            {
                return Err(Error::Protocol(
                    "Cursor user action cannot replay unresolved tools".into(),
                ));
            }
            tracing::info!(
                anchor_messages = anchor.len(),
                imported_messages = imported.len(),
                "resuming verified Cursor input"
            );
            initial_messages.clear();
            proposed_base_checkpoint_id
        } else {
            base_checkpoint_id
        };
    let (base_checkpoint_id, reused) = store
        .match_checkpoint_prefix(&conversation_id, base_checkpoint_id, &initial_messages)
        .await?;
    initial_messages.drain(..reused);
    let action = if compacting {
        RunAction::Compact
    } else if starts_turn {
        RunAction::Start
    } else {
        let pending_tool_round = match request
            .conversation_state
            .as_ref()
            .map(|state| state.pending_tool_calls.as_slice())
            .unwrap_or_default()
        {
            [] => None,
            [pending] => {
                let mut round = messages::decode_pending(pending)?;
                for call in &mut round.calls {
                    if call.name.eq_ignore_ascii_case("GenerateImage") {
                        call.argument_error=Some("Prior image generation or save status unknown. Do not retry automatically.".into());
                    }
                }
                Some(round)
            }
            pending => {
                return Err(Error::Protocol(format!(
                    "Cursor resume contains {} pending assistant messages",
                    pending.len()
                )))
            }
        };
        RunAction::Resume { pending_tool_round }
    };
    let mut exec = exec_context(
        request,
        &request_context,
        &conversation_id,
        &model.model_id,
        subagents_disabled,
        &subagent_model_overrides,
    );
    exec.images = images;
    exec.agents = agents;
    Ok((
        PreparedRun {
            run_id,
            cursor_request_id: Some(request_id.into()),
            cursor_http_version: None,
            conversation_id,
            kind: RunKind::Root,
            model,
            prompt,
            initial_messages,
            action,
            base_checkpoint_id,
        },
        CursorRunContext {
            agent_session_id: request.agent_session_id.clone(),
            request_id: request_id.into(),
            mode: mode_number,
            turn_user,
            exec,
            dynamic_tools: dynamic
                .into_iter()
                .map(|(name, (wire, _))| (name, wire))
                .collect(),
            checkpoint_prompt,
            compacting,
            background_completion,
        },
    ))
}

fn runtime_message_text(message: &CanonicalMessage) -> Result<String> {
    let MessageContent::Parts { parts } = &message.content else {
        return Err(Error::Protocol(
            "stored runtime message does not contain parts".into(),
        ));
    };
    let Some(ContentPart::Text { text }) = parts.first() else {
        return Err(Error::Protocol(
            "stored runtime message does not start with text".into(),
        ));
    };
    Ok(text.clone())
}

fn validate_prompt_root(messages: &[CanonicalMessage]) -> Result<()> {
    let prompts = messages
        .iter()
        .filter(|message| message.role == Role::System && message.origin == Origin::Prompt)
        .collect::<Vec<_>>();
    let [prompt] = prompts.as_slice() else {
        return Err(Error::Protocol(format!(
            "Cursor history contains {} system prompt roots",
            prompts.len()
        )));
    };
    let MessageContent::Parts { parts } = &prompt.content else {
        return Err(Error::Protocol(
            "Cursor system prompt root is not textual content".into(),
        ));
    };
    let [ContentPart::Text { .. }] = parts.as_slice() else {
        return Err(Error::Protocol(
            "Cursor system prompt root is not one text part".into(),
        ));
    };
    Ok(())
}

fn execution_run_id(request_id: &str) -> RunId {
    let execution_id = Uuid::new_v4().simple().to_string();
    RunId::new(format!("{request_id}:{}", &execution_id[..8]))
}

/// A missing client id uses the complete message blob, including its conversation
/// state and attachment references, so a retry reuses its identity while a later
/// turn with the same text keeps a distinct identity.
pub(crate) fn synthesize_message_id(user: &mut pb::UserMessage) {
    if user.message_id.is_empty() {
        user.message_id = format!(
            "local:{}",
            BlobId::digest(&user.encode_to_vec()).to_base64()
        );
    }
}

fn action(request: &pb::AgentRunRequest) -> Result<ActionProjection> {
    let conversation_mode = request
        .conversation_state
        .as_ref()
        .and_then(|state| state.mode)
        .filter(|&mode| mode != pb::AgentMode::Unspecified as i32)
        .or_else(|| {
            request
                .conversation_id
                .as_deref()
                .and_then(crate::cursor::remote_host::session_mode_override)
                .filter(|&mode| mode != pb::AgentMode::Unspecified as i32)
        });
    let mode = conversation_mode.unwrap_or(pb::AgentMode::Agent as i32);
    let Some(action) = request
        .action
        .as_ref()
        .and_then(|action| action.action.as_ref())
    else {
        return Ok(ActionProjection {
            mode,
            turn_user: None,
            action_context: String::new(),
            event_id: None,
            input_id: None,
            starts_turn: false,
            compacting: false,
            background_completion: false,
        });
    };
    match action {
        pb::conversation_action::Action::UserMessageAction(action) => {
            let user = action.user_message.as_ref().ok_or_else(|| {
                Error::Protocol("Cursor user message action has no UserMessage".into())
            })?;
            let mode = if user.mode == pb::AgentMode::Unspecified as i32 {
                mode
            } else {
                user.mode
            };
            let mut user = user.clone();
            if user
                .selected_context
                .as_ref()
                .is_none_or(|ctx| ctx.selected_images.is_empty())
            {
                if let Some(images) =
                    crate::cursor::remote_host::remote_user_images(&user.message_id)
                {
                    user.selected_context
                        .get_or_insert_with(pb::SelectedContext::default)
                        .selected_images = images;
                }
            }
            synthesize_message_id(&mut user);
            if user.text.trim() == "/summarize" {
                return Ok(ActionProjection {
                    mode,
                    turn_user: Some(user.clone()),
                    action_context: String::new(),
                    event_id: None,
                    input_id: None,
                    starts_turn: false,
                    compacting: true,
                    background_completion: false,
                });
            }
            let mut context = action
                .prepend_user_messages
                .iter()
                .map(|message| message.text.trim())
                .filter(|text| !text.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>();
            context.extend(
                user.subagent_system_reminder
                    .iter()
                    .filter(|text| !text.is_empty())
                    .cloned(),
            );
            let input_id = format!("cursor:user:{}", user.message_id);
            Ok(ActionProjection {
                mode,
                turn_user: Some(user.clone()),
                action_context: context.join("\n\n"),
                event_id: None,
                input_id: Some(input_id),
                starts_turn: true,
                compacting: false,
                background_completion: false,
            })
        }
        pb::conversation_action::Action::BackgroundTaskCompletionAction(action) => {
            let projection = insert_messages::project(action, mode)?;
            let event_id = projection.turn_user.message_id.clone();
            Ok(ActionProjection {
                mode,
                action_context: projection.context,
                event_id: Some(event_id),
                input_id: None,
                turn_user: Some(projection.turn_user),
                starts_turn: true,
                compacting: false,
                background_completion: true,
            })
        }
        pb::conversation_action::Action::GoalContinuationAction(_) => {
            let user = crate::cursor::goal::continuation(request, mode)?;
            Ok(ActionProjection {
                mode,
                input_id: Some(format!("cursor:{}", user.message_id)),
                turn_user: Some(user),
                action_context: String::new(),
                event_id: None,
                starts_turn: true,
                compacting: false,
                background_completion: false,
            })
        }
        pb::conversation_action::Action::ExecutePlanAction(action) => execute_plan(action),
        pb::conversation_action::Action::SummarizeAction(_) => Ok(ActionProjection {
            mode,
            turn_user: None,
            action_context: String::new(),
            event_id: None,
            input_id: None,
            starts_turn: false,
            compacting: true,
            background_completion: false,
        }),
        _ => Ok(ActionProjection {
            mode,
            turn_user: None,
            action_context: String::new(),
            event_id: None,
            input_id: None,
            starts_turn: false,
            compacting: false,
            background_completion: false,
        }),
    }
}

fn execute_plan(action: &pb::ExecutePlanAction) -> Result<ActionProjection> {
    let plan = action
        .plan_file_content
        .as_deref()
        .or_else(|| action.plan.as_ref().map(|plan| plan.plan.as_str()))
        .filter(|plan| !plan.trim().is_empty())
        .ok_or_else(|| Error::Protocol("ExecutePlan is missing plan content".into()))?;
    let source = action
        .plan_file_uri
        .as_deref()
        .or(action.plan_file_path.as_deref())
        .filter(|source| !source.is_empty());
    let action_context = match source {
        Some(source) => {
            format!("<approved_plan>\n<plan_file>{source}</plan_file>\n{plan}\n</approved_plan>")
        }
        None => format!("<approved_plan>\n{plan}\n</approved_plan>"),
    };
    let identity = BlobId::digest(
        format!(
            "{}\0{}\0{}\0{}\0{}",
            action.execution_mode,
            action.plan_id.as_deref().unwrap_or_default(),
            action.kickoff_message_id.as_deref().unwrap_or_default(),
            source.unwrap_or_default(),
            plan,
        )
        .as_bytes(),
    )
    .to_base64();
    let event_id = format!("execute-plan:{identity}");
    Ok(ActionProjection {
        mode: action.execution_mode,
        turn_user: Some(pb::UserMessage {
            text: "Execute the approved plan.".into(),
            message_id: event_id.clone(),
            mode: action.execution_mode,
            ..Default::default()
        }),
        action_context,
        event_id: Some(event_id),
        input_id: None,
        starts_turn: true,
        compacting: false,
        background_completion: false,
    })
}

pub(super) fn mode_from_proto(mode: i32) -> Result<Mode> {
    let mode = pb::AgentMode::try_from(mode)
        .map_err(|_| Error::Protocol(format!("unknown Cursor agent mode: {mode}")))?;
    match mode {
        pb::AgentMode::Agent => Ok(Mode::Agent),
        pb::AgentMode::Ask => Ok(Mode::Ask),
        pb::AgentMode::Plan => Ok(Mode::Plan),
        pb::AgentMode::Debug => Ok(Mode::Debug),
        pb::AgentMode::Multitask => Ok(Mode::Multitask),
        mode => Err(Error::Protocol(format!(
            "unsupported Cursor agent mode: {}",
            mode.as_str_name()
        ))),
    }
}

fn exec_context(
    request: &pb::AgentRunRequest,
    request_context: &pb::RequestContext,
    conversation_id: &ConversationId,
    model_id: &str,
    subagents_disabled: bool,
    overrides: &[(
        crate::model::SubagentKind,
        crate::model::SubagentModelOverride,
    )],
) -> ExecContext {
    let subagent_model = overrides.first().map(|(_, value)| match value {
        crate::model::SubagentModelOverride::Explicit(model) => {
            SubagentModel::Model(model.model_id.clone())
        }
        crate::model::SubagentModelOverride::Inherit => SubagentModel::Model(model_id.into()),
        crate::model::SubagentModelOverride::Disabled => SubagentModel::Disabled,
    });
    ExecContext {
        images: None,
        agents: vec![],
        conversation_id: conversation_id.to_string(),
        root_conversation_id: request
            .conversation_group_id
            .clone()
            .unwrap_or_else(|| conversation_id.to_string()),
        default_subagent_model: model_id.into(),
        subagent_model,
        allow_subagents: request.subagent_type_name.is_none() && !subagents_disabled,
        subagents_disabled,
        terminals_folder: request_context
            .env
            .as_ref()
            .map(|env| env.terminals_folder.clone())
            .unwrap_or_default(),
        admin_command_denylist: request_context.admin_command_denylist.clone(),
        mcp_routes: context::meta_mcp_routes(request_context),
    }
}
#[cfg(test)]
mod synthesized_id_tests {
    use super::*;

    fn user_message(text: &str) -> pb::UserMessage {
        pb::UserMessage {
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn an_empty_message_id_is_filled_with_a_deterministic_local_id() {
        let mut user = user_message("hello");
        synthesize_message_id(&mut user);
        assert!(user.message_id.starts_with("local:"));

        let mut replay = user_message("hello");
        synthesize_message_id(&mut replay);
        assert_eq!(user.message_id, replay.message_id, "replays must not fork");
    }

    #[test]
    fn different_content_gets_different_ids() {
        let mut first = user_message("hello");
        synthesize_message_id(&mut first);
        let mut second = user_message("world");
        synthesize_message_id(&mut second);
        assert_ne!(first.message_id, second.message_id);
    }

    #[test]
    fn attachment_boundaries_and_conversation_state_are_part_of_the_identity() {
        let mut first = user_message("a");
        first.rich_text = Some("bc".into());
        first.conversation_state_blob_id = vec![1];
        let mut second = user_message("ab");
        second.rich_text = Some("c".into());
        second.conversation_state_blob_id = vec![1];
        let mut later_turn = first.clone();
        later_turn.conversation_state_blob_id = vec![2];
        synthesize_message_id(&mut first);
        synthesize_message_id(&mut second);
        synthesize_message_id(&mut later_turn);
        assert_ne!(first.message_id, second.message_id);
        assert_ne!(first.message_id, later_turn.message_id);
    }

    #[test]
    fn referenced_message_content_is_part_of_the_identity() {
        let mut first = user_message("");
        first.text_blob_id = Some(vec![1]);
        let mut second = user_message("");
        second.text_blob_id = Some(vec![2]);
        synthesize_message_id(&mut first);
        synthesize_message_id(&mut second);
        assert_ne!(first.message_id, second.message_id);
    }

    #[test]
    fn an_existing_message_id_is_left_alone() {
        let mut user = pb::UserMessage {
            text: "hello".into(),
            message_id: "client-provided".into(),
            ..Default::default()
        };
        synthesize_message_id(&mut user);
        assert_eq!(user.message_id, "client-provided");
    }

    #[test]
    fn goal_continuation_is_a_distinct_replayable_turn() {
        let mut req = pb::AgentRunRequest {
            conversation_id: Some("thread".into()),
            conversation_state: Some(pb::ConversationStateStructure {
                goal_state: Some(pb::GoalState {
                    goal_id: Uuid::new_v4().to_string(),
                    conversation_id: "thread".into(),
                    objective: "verify the fix".into(),
                    status: pb::GoalStatus::Active as i32,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            action: Some(pb::ConversationAction {
                action: Some(pb::conversation_action::Action::GoalContinuationAction(
                    Default::default(),
                )),
                ..Default::default()
            }),
            ..Default::default()
        };
        let first = action(&req).unwrap();
        assert!(first.starts_turn);
        assert!(first.turn_user.unwrap().text.contains("verify the fix"));
        assert_eq!(first.input_id, action(&req).unwrap().input_id);
        req.conversation_state
            .as_mut()
            .unwrap()
            .goal_state
            .as_mut()
            .unwrap()
            .continuation_count += 1;
        assert_ne!(first.input_id, action(&req).unwrap().input_id);
    }

    #[test]
    fn remote_sideband_images_attach_deterministically_by_message_id() {
        let msg_id = "remote-img-test-msg-1";
        crate::cursor::remote_host::register_remote_user_images(
            msg_id,
            vec![pb::SelectedImage {
                uuid: "u-1".into(),
                mime_type: "image/jpeg".into(),
                data_or_blob_id: Some(pb::selected_image::DataOrBlobId::Data(vec![
                    0xff, 0xd8, 0xff, 0xe0,
                ])),
                ..Default::default()
            }],
        );
        let req = pb::AgentRunRequest {
            action: Some(pb::ConversationAction {
                action: Some(pb::conversation_action::Action::UserMessageAction(
                    pb::UserMessageAction {
                        user_message: Some(pb::UserMessage {
                            text: "what is this".into(),
                            message_id: msg_id.into(),
                            mode: pb::AgentMode::Agent as i32,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            }),
            ..Default::default()
        };
        let proj = action(&req).unwrap();
        let imgs = proj
            .turn_user
            .as_ref()
            .and_then(|u| u.selected_context.as_ref())
            .map(|c| c.selected_images.as_slice())
            .unwrap_or(&[]);
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0].mime_type, "image/jpeg");
        crate::cursor::remote_host::remove_remote_user_images(msg_id);
    }
}
