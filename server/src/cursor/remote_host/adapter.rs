//! Translates `agent.v1.AgentHostService` RPCs into canonical remote-control domain types.
use std::{collections::HashMap, pin::Pin};

use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    cursor::protocol::proto::agent::v1::{
        self as pb, agent_host_session_event, interaction_update,
    },
    Result,
};

use super::{
    history::{extract_live_user_images, summarize_tool_call, ToolSummary},
    interaction::{pending_interaction, response},
    rpc::RemoteHostRpc,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorSessionState {
    Idle,
    Running,
    AwaitingInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorSessionSummary {
    pub session_id: String,
    pub state: CursorSessionState,
    pub last_event_id: u64,
    pub workspace_paths: Vec<String>,
    pub title: Option<String>,
    pub updated_at_ms: Option<i64>,
    pub model_id: Option<String>,
    pub model_params: Option<remote_protocol::LinkModelParams>,
    pub last_outcome: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorSkillSummary {
    pub name: String,
    pub description: String,
    pub source: String,
    pub enabled: bool,
    pub folder_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorInteractionOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorInteractionQuestion {
    pub id: String,
    pub prompt: String,
    pub options: Vec<CursorInteractionOption>,
    pub allow_multiple: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorPendingInteraction {
    pub interaction_id: String,
    pub turn_id: String,
    pub query_id: u32,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub questions: Vec<CursorInteractionQuestion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorQuestionAnswer {
    pub question_id: String,
    #[serde(default)]
    pub selected_option_ids: Vec<String>,
    #[serde(default)]
    pub freeform_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CursorVerdict {
    Approve,
    Reject {
        #[serde(default)]
        reason: String,
    },
    Answers {
        answers: Vec<CursorQuestionAnswer>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CursorSessionItem {
    User {
        id: String,
        text: String,
    },
    Thinking {
        id: String,
        text: String,
    },
    Assistant {
        id: String,
        text: String,
    },
    Tool {
        id: String,
        call_id: String,
        name: String,
        status: String,
        output: String,
    },
    Notice {
        id: String,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorSessionDetail {
    pub session_id: String,
    pub state: CursorSessionState,
    pub active_turn_id: Option<String>,
    pub items: Vec<CursorSessionItem>,
    pub pending_interactions: Vec<CursorPendingInteraction>,
}

#[derive(Clone, Debug)]
pub enum CursorSessionEventUpdate {
    ConversationState(Box<pb::ConversationStateStructure>),
    UserMessage {
        text: String,
        images: Vec<remote_protocol::LinkImagePreview>,
        image_blob_ids: Vec<(Vec<u8>, String)>,
    },
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    ThinkingCompleted {
        duration_ms: Option<u32>,
    },
    ToolStarted {
        call_id: String,
        summary: ToolSummary,
    },
    ToolCompleted {
        call_id: String,
        summary: Option<ToolSummary>,
    },
    ToolEditDelta {
        call_id: String,
        delta: String,
    },
    ShellOutput {
        text: String,
    },
    TurnStarted {
        turn_id: String,
    },
    TurnAwaitingInput(CursorPendingInteraction),
    InteractionResolved {
        interaction_id: String,
    },
    TurnSettled {
        turn_id: String,
        outcome: i32,
        detail: Option<String>,
    },
}

#[derive(Clone)]
pub struct CursorRemoteAdapter {
    rpc: RemoteHostRpc,
}

pub type AttachedSessionStream =
    Pin<Box<dyn Stream<Item = Result<(u64, Option<CursorSessionEventUpdate>)>> + Send>>;

impl CursorRemoteAdapter {
    pub fn new(rpc: RemoteHostRpc) -> Self {
        Self { rpc }
    }

    pub fn rpc(&self) -> &RemoteHostRpc {
        &self.rpc
    }

    pub fn is_connected(&self) -> bool {
        self.rpc.is_connected()
    }

    pub async fn list_sessions(&self) -> Result<Vec<CursorSessionSummary>> {
        let response: pb::ListAgentHostSessionsResponse = self
            .rpc
            .unary(
                "ListSessions",
                &pb::ListAgentHostSessionsRequest {
                    include_children: None,
                    parent_session_id: None,
                    limit: Some(200),
                    all_workspaces: Some(true),
                    include_archived: Some(true),
                },
            )
            .await?;
        Ok(response.sessions.into_iter().map(map_session).collect())
    }

    pub async fn get_session_blobs(
        &self,
        session_id: &str,
        blob_ids: Vec<Vec<u8>>,
    ) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
        let mut fetched: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
        let mut pending: Vec<Vec<u8>> = Vec::new();
        for id in blob_ids {
            if !id.is_empty() && !pending.iter().any(|existing| existing == &id) {
                pending.push(id);
            }
        }
        const BATCH_SIZE: usize = 64;
        const MAX_ROUNDS: usize = 16;
        const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

        let mut rounds = 0usize;
        while !pending.is_empty() && rounds < MAX_ROUNDS {
            rounds += 1;
            let take = pending.len().min(BATCH_SIZE);
            let batch: Vec<Vec<u8>> = pending.drain(..take).collect();
            let req = pb::GetAgentHostSessionBlobsRequest {
                session_id: session_id.to_owned(),
                blob_ids: batch,
                max_response_bytes: Some(MAX_RESPONSE_BYTES),
            };
            let resp: pb::GetAgentHostSessionBlobsResponse =
                self.rpc.unary("GetSessionBlobs", &req).await?;
            let received_any = !resp.blobs.is_empty();
            for blob in resp.blobs {
                fetched.insert(blob.blob_id, blob.data);
            }
            for rem in resp.remaining_blob_ids {
                if !fetched.contains_key(&rem) && !pending.iter().any(|existing| existing == &rem) {
                    pending.push(rem);
                }
            }
            if !received_any && pending.len() >= take {
                break;
            }
        }
        Ok(fetched)
    }

    pub async fn list_skills(
        &self,
        workspace_paths: Vec<String>,
    ) -> Result<Vec<CursorSkillSummary>> {
        let req = pb::ListAgentHostSkillsRequest {
            session_id: String::new(),
            workspace_paths,
            refresh: false,
            client_instance_id: "crbyok-remote".into(),
        };
        let resp: pb::ListAgentHostSkillsResponse = self.rpc.unary("ListSkills", &req).await?;
        let mut out = Vec::new();
        for item in resp.skills {
            let source = match pb::AgentHostSkillSource::try_from(item.source).ok() {
                Some(pb::AgentHostSkillSource::User) => "user",
                Some(pb::AgentHostSkillSource::Workspace)
                | Some(pb::AgentHostSkillSource::NestedWorkspace) => "workspace",
                Some(pb::AgentHostSkillSource::Team) => "team",
                Some(pb::AgentHostSkillSource::BuiltIn) => "built_in",
                Some(pb::AgentHostSkillSource::Plugin) => "plugin",
                _ => "other",
            }
            .to_owned();
            if let Some(desc) = item.skill {
                let name = if desc.name.trim().is_empty() {
                    item.qualified_name
                } else {
                    desc.name
                };
                out.push(CursorSkillSummary {
                    name,
                    description: desc.description,
                    source,
                    enabled: desc.enabled,
                    folder_path: desc.folder_path,
                });
            }
        }
        Ok(out)
    }

    pub async fn list_workspaces(&self) -> Result<Vec<String>> {
        let response: pb::ListAgentHostWorkspacesResponse = self
            .rpc
            .unary("ListWorkspaces", &pb::ListAgentHostWorkspacesRequest {})
            .await?;
        let mut paths = Vec::new();
        for ws in response.workspaces {
            for path in ws.workspace_paths {
                let trimmed = path.trim();
                if !trimmed.is_empty() && !paths.iter().any(|p| p == trimmed) {
                    paths.push(trimmed.to_owned());
                }
            }
        }
        Ok(paths)
    }

    pub fn watch_sessions(
        &self,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<pb::WatchAgentHostSessionsEvent>> + Send>>> {
        self.rpc.server_stream(
            "WatchSessions",
            &pb::WatchAgentHostSessionsRequest {
                all_workspaces: Some(true),
                include_archived: Some(true),
            },
        )
    }

    pub async fn create_session(&self, workspace_paths: Vec<String>) -> Result<String> {
        let session_id = Uuid::new_v4().to_string();
        self.create_session_with_id(&session_id, workspace_paths)
            .await
    }

    pub async fn create_session_with_id(
        &self,
        session_id: &str,
        workspace_paths: Vec<String>,
    ) -> Result<String> {
        let req = pb::CreateAgentHostSessionRequest {
            session_id: session_id.to_owned(),
            initial_history: None,
            session_options: Some(pb::AgentHostSessionOptions {
                workspace_paths,
                worktree_main_path: None,
                is_glass_root: None,
                interaction_policy: None,
            }),
        };
        let _: pb::CreateAgentHostSessionResponse = self.rpc.unary("CreateSession", &req).await?;
        Ok(session_id.to_owned())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn send_message(
        &self,
        session_id: &str,
        text: &str,
        mode: Option<&str>,
        model_id: Option<String>,
        model_params: Option<&remote_protocol::LinkModelParams>,
        images: &[remote_protocol::LinkImageAttachment],
        operation_id: &str,
    ) -> Result<String> {
        let requested_model = model_id
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(|id| build_requested_model(id, model_params));

        let selected_images = build_selected_images(images);

        // Use SendAction whenever an explicit mode, images, or structured model parameters are supplied
        // so Cursor honors Agent / Plan / Ask / Debug, images, and Context / Effort / Fast identically to Desktop.
        if mode.is_some() || requested_model.is_some() || !selected_images.is_empty() {
            let parsed_mode = parse_agent_mode(mode);
            let message_id = operation_id.to_owned();
            let has_images = !selected_images.is_empty();
            if has_images {
                // Cursor's RemoteAgentHost sanitizer rejects `selected_context.selected_images`
                // on `SendAction` with `InvalidArgument` (code 3), but preserves `message_id`.
                // Register them sideband so CR BYOK's `compile::run` injects them into the Run
                // and persists them into Cursor's checkpoint blob.
                super::register_remote_user_images(&message_id, selected_images);
            }
            let wire_text = if text.trim().is_empty() && has_images {
                "[Image]".to_owned()
            } else {
                text.to_owned()
            };
            let req = pb::SendAgentHostActionRequest {
                session_id: session_id.to_owned(),
                action: Some(pb::ConversationAction {
                    action: Some(pb::conversation_action::Action::UserMessageAction(
                        pb::UserMessageAction {
                            user_message: Some(pb::UserMessage {
                                text: wire_text,
                                message_id: message_id.clone(),
                                selected_context: None,
                                mode: parsed_mode as i32,
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                }),
                model_id,
                model_details: None,
                turn_options: None,
                requested_model,
                base_history: None,
            };
            let res: Result<pb::SendAgentHostActionResponse> =
                self.rpc.unary("SendAction", &req).await;
            return match res {
                Ok(ok) if !ok.turn_id.is_empty() => Ok(ok.turn_id),
                Ok(_) => Err(crate::Error::Protocol("unknown: missing turn id".into())),
                Err(err) => {
                    if has_images {
                        super::remove_remote_user_images(&message_id);
                    }
                    Err(err)
                }
            };
        }

        let req = pb::SendAgentHostMessageRequest {
            session_id: session_id.to_owned(),
            text: text.to_owned(),
            model_id,
            model_details: None,
            turn_options: None,
            requested_model: None,
        };
        let res: pb::SendAgentHostMessageResponse = self.rpc.unary("SendMessage", &req).await?;
        Ok(res.turn_id)
    }

    pub async fn interrupt_turn(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: Option<String>,
    ) -> Result<()> {
        let req = pb::InterruptAgentHostTurnRequest {
            session_id: session_id.to_owned(),
            turn_id: turn_id.to_owned(),
            reason,
        };
        let response: pb::InterruptAgentHostTurnResponse =
            self.rpc.unary("InterruptTurn", &req).await?;
        if !response.interrupted {
            return Err(crate::Error::Config("turn already ended".into()));
        }
        Ok(())
    }

    pub async fn cancel_queued_turn(
        &self,
        session_id: &str,
        turn_id: &str,
        reason: Option<String>,
    ) -> Result<()> {
        let req = pb::CancelQueuedAgentHostTurnRequest {
            session_id: session_id.to_owned(),
            turn_id: turn_id.to_owned(),
            reason,
        };
        let response: pb::CancelQueuedAgentHostTurnResponse =
            self.rpc.unary("CancelQueuedTurn", &req).await?;
        if !response.cancelled {
            return Err(crate::Error::Config("queued turn expired".into()));
        }
        Ok(())
    }

    pub async fn respond_to_interaction(
        &self,
        session_id: &str,
        pending: &CursorPendingInteraction,
        verdict: &CursorVerdict,
    ) -> Result<bool> {
        let req = pb::RespondToAgentHostInteractionRequest {
            session_id: session_id.to_owned(),
            interaction_id: pending.interaction_id.clone(),
            answer: Some(response(pending, verdict)?),
        };
        let reply: pb::RespondToAgentHostInteractionResponse =
            self.rpc.unary("RespondToInteraction", &req).await?;
        use pb::AgentHostInteractionResponseStatus as Status;
        match reply.status() {
            Status::Accepted => Ok(true),
            Status::AlreadyResolved | Status::NotFound => Ok(false),
            Status::Unspecified => Err(crate::Error::Protocol(
                "unknown: interaction outcome".into(),
            )),
        }
    }

    /// The next WatchSessions event supplies the authoritative title and marks.
    pub async fn organize(
        &self,
        sid: &str,
        params: &serde_json::Value,
        current: &remote_protocol::LinkSessionSummary,
    ) -> Result<()> {
        let stale = || crate::Error::Config("session changed; refresh before editing".into());
        match params["change"].as_str() {
            Some("title") if params["previous"] == current.title => {
                let title = params["value"]
                    .as_str()
                    .map(str::trim)
                    .filter(|t| {
                        !t.is_empty()
                            && t.chars().count() <= 120
                            && !t.chars().any(char::is_control)
                    })
                    .ok_or_else(stale)?;
                let _: pb::SetAgentHostSessionTitleResponse = self
                    .rpc
                    .unary(
                        "SetSessionTitle",
                        &pb::SetAgentHostSessionTitleRequest {
                            session_id: sid.into(),
                            title: Some(title.into()),
                        },
                    )
                    .await?;
            }
            Some("pinned") if params["previous"] == current.pinned => {
                let pinned = params["value"].as_bool().ok_or_else(stale)?;
                let _: pb::SetAgentHostSessionPinnedResponse = self
                    .rpc
                    .unary(
                        "SetSessionPinned",
                        &pb::SetAgentHostSessionPinnedRequest {
                            session_id: sid.into(),
                            pinned,
                            pinned_at_ms: None,
                        },
                    )
                    .await?;
            }
            Some("archived") if params["previous"] == current.archived => {
                let archived = params["value"].as_bool().ok_or_else(stale)?;
                if archived
                    && (current.state != remote_protocol::LinkSessionState::Idle
                        || !current.tasks.is_empty()
                        || current.pending_approvals > 0)
                {
                    return Err(crate::Error::Config("session is still active".into()));
                }
                let _: pb::SetAgentHostSessionArchivedResponse = self
                    .rpc
                    .unary(
                        "SetSessionArchived",
                        &pb::SetAgentHostSessionArchivedRequest {
                            session_id: sid.into(),
                            archived,
                            archived_at_ms: None,
                        },
                    )
                    .await?;
            }
            _ => return Err(stale()),
        }
        Ok(())
    }

    pub fn watch_tasks(
        &self,
        sid: &str,
    ) -> Result<impl Stream<Item = Result<Vec<pb::AgentHostBackgroundWork>>> + Send + Unpin + 'static>
    {
        let stream = self
            .rpc
            .server_stream::<_, pb::WatchAgentHostSessionBackgroundWorkEvent>(
                "WatchSessionBackgroundWork",
                &pb::WatchAgentHostSessionBackgroundWorkRequest {
                    session_id: sid.into(),
                    ..Default::default()
                },
            )?;
        Ok(stream.map(|r| {
            use pb::watch_agent_host_session_background_work_event::Event;
            match r?.event {
                Some(Event::Snapshot(s)) => Ok(s.work),
                Some(Event::State(s)) => Ok(s.work),
                None => Err(crate::Error::Protocol(
                    "missing background work snapshot".into(),
                )),
            }
        }))
    }

    pub fn watch_interactions(
        &self,
        sid: &str,
    ) -> Result<impl Stream<Item = Result<Vec<CursorPendingInteraction>>> + Send + Unpin + 'static>
    {
        let stream = self
            .rpc
            .server_stream::<_, pb::WatchAgentHostSessionInteractionsEvent>(
                "WatchSessionInteractions",
                &pb::WatchAgentHostSessionInteractionsRequest {
                    session_id: sid.into(),
                },
            )?;
        Ok(stream.map(|result| {
            use pb::watch_agent_host_session_interactions_event::Event;
            let pending = match result?.event {
                Some(Event::Snapshot(s)) => s.interactions,
                Some(Event::State(s)) => s.interactions,
                None => return Err(crate::Error::Protocol("missing interaction state".into())),
            };
            Ok(pending.into_iter().map(pending_interaction).collect())
        }))
    }

    pub fn attach_session(
        &self,
        session_id: &str,
        last_event_id: Option<u64>,
    ) -> Result<AttachedSessionStream> {
        let raw = self.rpc.server_stream::<_, pb::AgentHostSessionEvent>(
            "AttachSession",
            &pb::AttachAgentHostSessionRequest {
                session_id: session_id.to_owned(),
                last_event_id,
            },
        )?;
        Ok(Box::pin(raw.map(|item| {
            item.map(|event| (event.event_id, map_session_event(event)))
        })))
    }
}

pub fn parse_agent_mode(raw: Option<&str>) -> pb::AgentMode {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("ask") => pb::AgentMode::Ask,
        Some("plan") => pb::AgentMode::Plan,
        Some("debug") => pb::AgentMode::Debug,
        _ => pb::AgentMode::Agent,
    }
}

pub fn agent_mode_str(mode: i32) -> Option<String> {
    match pb::AgentMode::try_from(mode).ok() {
        Some(pb::AgentMode::Agent) => Some("agent".into()),
        Some(pb::AgentMode::Ask) => Some("ask".into()),
        Some(pb::AgentMode::Plan) => Some("plan".into()),
        Some(pb::AgentMode::Debug) => Some("debug".into()),
        _ => None,
    }
}

pub fn build_selected_images(
    images: &[remote_protocol::LinkImageAttachment],
) -> Vec<pb::SelectedImage> {
    images
        .iter()
        .take(4)
        .filter_map(|img| {
            let raw = STANDARD.decode(img.data_b64.trim()).ok()?;
            if raw.is_empty() || raw.len() > 6 * 1024 * 1024 {
                return None;
            }
            let mime = if img.mime_type.trim().is_empty() {
                "image/jpeg".to_owned()
            } else {
                img.mime_type.trim().to_owned()
            };
            let dimension = match (img.width, img.height) {
                (Some(w), Some(h)) if w > 0 && h > 0 => Some(pb::selected_image::Dimension {
                    width: w as i32,
                    height: h as i32,
                }),
                _ => None,
            };
            Some(pb::SelectedImage {
                uuid: Uuid::new_v4().to_string(),
                path: String::new(),
                dimension,
                mime_type: mime,
                data_or_blob_id: Some(pb::selected_image::DataOrBlobId::Data(raw)),
            })
        })
        .collect()
}

pub fn build_requested_model(
    model_id: &str,
    params: Option<&remote_protocol::LinkModelParams>,
) -> pb::RequestedModel {
    let mut parameters = Vec::new();
    if let Some(p) = params {
        if let Some(ctx) = p
            .context
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parameters.push(pb::requested_model::ModelParameterValue {
                id: "context".into(),
                value: ctx.to_owned(),
            });
        }
        if let Some(effort) = p.effort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parameters.push(pb::requested_model::ModelParameterValue {
                id: "reasoning".into(),
                value: effort.to_owned(),
            });
        }
        if let Some(fast) = p.fast {
            parameters.push(pb::requested_model::ModelParameterValue {
                id: "fast".into(),
                value: fast.to_string(),
            });
        }
    }
    pb::RequestedModel {
        model_id: model_id.to_owned(),
        max_mode: false,
        parameters,
        ..Default::default()
    }
}

pub fn timestamp_to_ms(ts: Option<&prost_types::Timestamp>) -> Option<i64> {
    let ts = ts?;
    if ts.seconds == 0 && ts.nanos == 0 {
        return None;
    }
    Some(
        ts.seconds
            .saturating_mul(1_000)
            .saturating_add(i64::from(ts.nanos) / 1_000_000),
    )
}

pub fn map_turn_outcome(outcome: Option<i32>) -> Option<String> {
    match outcome.and_then(|v| pb::AgentHostTurnOutcome::try_from(v).ok()) {
        Some(pb::AgentHostTurnOutcome::Completed) => Some("completed".into()),
        Some(pb::AgentHostTurnOutcome::Interrupted) => Some("interrupted".into()),
        Some(pb::AgentHostTurnOutcome::Failed) => Some("failed".into()),
        _ => None,
    }
}

/// The session's requested model (field 15) describes the user's selection.
/// The resolved model ID alone (field 8) has no variant information.
pub(crate) fn session_model(
    session: &pb::AgentHostSession,
) -> (Option<String>, Option<remote_protocol::LinkModelParams>) {
    let requested = session
        .requested_model
        .as_ref()
        .filter(|m| !m.model_id.trim().is_empty());
    let id = requested
        .map(|m| m.model_id.as_str())
        .or(session.model_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut params = remote_protocol::LinkModelParams::default();
    if let Some(model) = requested {
        for parameter in &model.parameters {
            let value = parameter.value.trim();
            if value.is_empty() {
                continue;
            }
            match parameter.id.as_str() {
                "context" => params.context = Some(value.to_owned()),
                "reasoning" | "effort" => params.effort = Some(value.to_owned()),
                "fast" => params.fast = value.parse().ok(),
                _ => {}
            }
        }
    }
    (id, (params != Default::default()).then_some(params))
}

pub fn map_session(session: pb::AgentHostSession) -> CursorSessionSummary {
    let (model_id, model_params) = session_model(&session);
    let state = match pb::AgentHostSessionStatus::try_from(session.status).ok() {
        Some(pb::AgentHostSessionStatus::Running) => CursorSessionState::Running,
        Some(pb::AgentHostSessionStatus::AwaitingInput) => CursorSessionState::AwaitingInput,
        _ => CursorSessionState::Idle,
    };
    let workspace_paths = session
        .workspace
        .map(|w| {
            w.workspace_paths
                .into_iter()
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let title = session
        .title
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    let updated_at_ms = timestamp_to_ms(session.updated_at.as_ref())
        .or_else(|| timestamp_to_ms(session.created_at.as_ref()));
    let last_outcome = map_turn_outcome(session.last_turn_outcome);
    CursorSessionSummary {
        session_id: session.session_id,
        state,
        last_event_id: session.last_event_id,
        workspace_paths,
        title,
        updated_at_ms,
        model_id,
        model_params,
        last_outcome,
    }
}

fn map_session_event(event: pb::AgentHostSessionEvent) -> Option<CursorSessionEventUpdate> {
    match event.event? {
        agent_host_session_event::Event::ConversationState(state) => {
            Some(CursorSessionEventUpdate::ConversationState(Box::new(state)))
        }
        agent_host_session_event::Event::TurnStarted(started) => {
            Some(CursorSessionEventUpdate::TurnStarted {
                turn_id: started.turn_id,
            })
        }
        agent_host_session_event::Event::TurnSettled(settled) => {
            Some(CursorSessionEventUpdate::TurnSettled {
                turn_id: settled.turn_id,
                outcome: settled.outcome,
                detail: settled.detail,
            })
        }
        agent_host_session_event::Event::TurnAwaitingInput(awaiting) => {
            use pb::{
                agent_host_pending_interaction::Question,
                agent_host_turn_awaiting_input::Question as Live,
            };
            let interaction = pending_interaction(pb::AgentHostPendingInteraction {
                interaction_id: awaiting.interaction_id,
                turn_id: awaiting.turn_id,
                question: awaiting.question.map(|q| match q {
                    Live::InteractionQuery(v) => Question::InteractionQuery(v),
                    Live::ExecApproval(v) => Question::ExecApproval(v),
                    Live::McpElicitation(v) => Question::McpElicitation(v),
                }),
            });
            Some(CursorSessionEventUpdate::TurnAwaitingInput(interaction))
        }
        agent_host_session_event::Event::InteractionResolved(resolved) => {
            Some(CursorSessionEventUpdate::InteractionResolved {
                interaction_id: resolved.interaction_id,
            })
        }
        agent_host_session_event::Event::InteractionUpdate(update) => {
            map_interaction_update(update)
        }
        _ => None,
    }
}

fn map_interaction_update(update: pb::InteractionUpdate) -> Option<CursorSessionEventUpdate> {
    match update.message? {
        interaction_update::Message::TextDelta(delta) => {
            Some(CursorSessionEventUpdate::TextDelta { text: delta.text })
        }
        interaction_update::Message::ThinkingDelta(delta) => {
            Some(CursorSessionEventUpdate::ThinkingDelta { text: delta.text })
        }
        interaction_update::Message::ThinkingCompleted(done) => {
            let duration_ms =
                (done.thinking_duration_ms > 0).then_some(done.thinking_duration_ms as u32);
            Some(CursorSessionEventUpdate::ThinkingCompleted { duration_ms })
        }
        interaction_update::Message::UserMessageAppended(appended) => {
            let user = appended.user_message?;
            let (images, image_blob_ids) = extract_live_user_images(&user);
            Some(CursorSessionEventUpdate::UserMessage {
                text: user.text,
                images,
                image_blob_ids,
            })
        }
        interaction_update::Message::ToolCallStarted(started) => {
            let mut summary = started
                .tool_call
                .as_ref()
                .map(summarize_tool_call)
                .unwrap_or_else(|| ToolSummary {
                    name: "tool".into(),
                    ..Default::default()
                });
            summary.status = "running".into();
            Some(CursorSessionEventUpdate::ToolStarted {
                call_id: started.call_id,
                summary,
            })
        }
        interaction_update::Message::ToolCallCompleted(completed) => {
            let summary = completed.tool_call.as_ref().map(summarize_tool_call);
            Some(CursorSessionEventUpdate::ToolCompleted {
                call_id: completed.call_id,
                summary,
            })
        }
        interaction_update::Message::ToolCallDelta(delta) => {
            if let Some(pb::tool_call_delta::Delta::EditToolCallDelta(edit)) =
                delta.tool_call_delta.and_then(|d| d.delta)
            {
                if !edit.stream_content_delta.is_empty() {
                    return Some(CursorSessionEventUpdate::ToolEditDelta {
                        call_id: delta.call_id,
                        delta: edit.stream_content_delta,
                    });
                }
            }
            None
        }
        interaction_update::Message::ShellOutputDelta(shell) => {
            use pb::shell_output_delta_update::Event;
            let text = match shell.event? {
                Event::Stdout(s) => s.data,
                Event::Stderr(s) => s.data,
                _ => return None,
            };
            Some(CursorSessionEventUpdate::ShellOutput { text })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_approval_and_snapshot_share_the_same_question_shape() {
        use prost::Message;
        let input = pb::AgentHostTurnAwaitingInput::decode(
            b"\x2a\x09\x12\x07\x22\x05\x0a\x03pwd".as_slice(),
        )
        .unwrap();
        let event = pb::AgentHostSessionEvent {
            event: Some(agent_host_session_event::Event::TurnAwaitingInput(input)),
            ..Default::default()
        };
        let Some(CursorSessionEventUpdate::TurnAwaitingInput(p)) = map_session_event(event) else {
            panic!()
        };
        assert_eq!(p.kind, "exec_shell");
        assert_eq!(p.detail.trim(), "pwd");
    }

    #[test]
    fn parse_and_format_agent_modes() {
        assert_eq!(parse_agent_mode(None), pb::AgentMode::Agent);
        assert_eq!(parse_agent_mode(Some("agent")), pb::AgentMode::Agent);
        assert_eq!(parse_agent_mode(Some("PLAN")), pb::AgentMode::Plan);
        assert_eq!(parse_agent_mode(Some(" ask ")), pb::AgentMode::Ask);
        assert_eq!(parse_agent_mode(Some("debug")), pb::AgentMode::Debug);
        assert_eq!(
            agent_mode_str(pb::AgentMode::Plan as i32).as_deref(),
            Some("plan")
        );
        assert_eq!(
            agent_mode_str(pb::AgentMode::Debug as i32).as_deref(),
            Some("debug")
        );
        assert_eq!(agent_mode_str(pb::AgentMode::Unspecified as i32), None);
    }

    #[test]
    fn build_requested_model_encodes_context_effort_and_fast() {
        let params = remote_protocol::LinkModelParams {
            context: Some("500k".into()),
            effort: Some("max".into()),
            fast: Some(true),
        };
        let req = build_requested_model("claude-opus-4", Some(&params));
        assert_eq!(req.model_id, "claude-opus-4");
        let map: HashMap<String, String> = req
            .parameters
            .into_iter()
            .map(|p| (p.id, p.value))
            .collect();
        assert_eq!(map.get("context").map(String::as_str), Some("500k"));
        assert_eq!(map.get("reasoning").map(String::as_str), Some("max"));
        assert_eq!(map.get("fast").map(String::as_str), Some("true"));
    }

    #[test]
    fn build_selected_images_decodes_valid_and_caps_count() {
        let valid_b64 = STANDARD.encode(b"\x89PNG\r\n\x1a\nfake");
        let inputs = vec![
            remote_protocol::LinkImageAttachment {
                mime_type: "image/png".into(),
                data_b64: valid_b64.clone(),
                width: Some(800),
                height: Some(600),
            },
            remote_protocol::LinkImageAttachment {
                mime_type: "image/jpeg".into(),
                data_b64: "!!!not-base64!!!".into(),
                width: None,
                height: None,
            },
            remote_protocol::LinkImageAttachment {
                mime_type: String::new(),
                data_b64: valid_b64.clone(),
                width: None,
                height: None,
            },
        ];
        let out = build_selected_images(&inputs);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].mime_type, "image/png");
        assert_eq!(
            out[0].dimension.as_ref().map(|d| (d.width, d.height)),
            Some((800, 600))
        );
        assert_eq!(out[1].mime_type, "image/jpeg");
        assert!(out[1].dimension.is_none());
    }
}
