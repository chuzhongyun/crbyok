//! Hydrates pre-remote-control Cursor conversation history by fetching and decoding
//! `ConversationStateStructure` turn/step blobs via `AgentHostService/GetSessionBlobs`.
use std::collections::{BTreeMap, HashMap};

use base64::{engine::general_purpose::STANDARD, Engine};
use prost::Message;
use remote_protocol::{LinkContextUsage, LinkImagePreview, LinkSessionItem};

use crate::{cursor::protocol::proto::agent::v1 as pb, Result};

use super::adapter::{agent_mode_str, CursorRemoteAdapter};

const MAX_TOOL_OUTPUT_CHARS: usize = 8_000;
const MAX_DIFF_CHARS: usize = 24_000;

#[derive(Clone, Debug, Default)]
pub struct ToolSummary {
    pub name: String,
    pub status: String,
    pub output: String,
    pub title: Option<String>,
    pub file_path: Option<String>,
    pub added_lines: Option<u32>,
    pub removed_lines: Option<u32>,
    pub diff: Option<String>,
    pub duration_ms: Option<u32>,
    /// Present when an `EditToolCall` succeeded: `Some(None)` = no before-image,
    /// `Some(Some(bytes))` = original file bytes before this edit.
    pub edit_initial_bytes: Option<Option<Vec<u8>>>,
}

#[derive(Clone, Debug)]
pub struct HydratedFileState {
    /// False when the original blob is missing or an edit omitted its before-image.
    pub known: bool,
    /// Original file bytes before the agent modified this file (`None` if created by the agent).
    pub initial_bytes: Option<Vec<u8>>,
    /// Blob ID of `content` reported by Cursor (`file_states_v2`).
    pub content_blob_id: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct HydratedItem {
    pub item: LinkSessionItem,
    /// Cursor `request_id` for the originating turn (used to enrich assistant turn metrics).
    pub request_id: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct HydratedSession {
    pub items: Vec<HydratedItem>,
    pub context_usage: Option<LinkContextUsage>,
    pub mode: Option<String>,
    pub file_states: BTreeMap<String, HydratedFileState>,
}

/// Fetches all referenced blobs for `state` in batched `GetSessionBlobs` calls and decodes
/// the full conversation timeline into `LinkSessionItem`s.
pub async fn hydrate_conversation_state(
    adapter: &CursorRemoteAdapter,
    session_id: &str,
    state: &pb::ConversationStateStructure,
) -> Result<HydratedSession> {
    let context_usage = extract_context_usage(state);
    let mode = state.mode.and_then(agent_mode_str);

    // Round 1: fetch turn structure blobs + `file_states_v2` initial_content snapshots together.
    let mut round1_ids: Vec<Vec<u8>> = state.turns.clone();
    for fs in state.file_states_v2.values() {
        if let Some(init_id) = fs.initial_content.as_ref().filter(|b| !b.is_empty()) {
            round1_ids.push(init_id.clone());
        }
    }
    if round1_ids.is_empty() && state.file_states_v2.is_empty() {
        return Ok(HydratedSession {
            items: Vec::new(),
            context_usage,
            mode,
            file_states: BTreeMap::new(),
        });
    }

    let mut blobs = if round1_ids.is_empty() {
        HashMap::new()
    } else {
        adapter.get_session_blobs(session_id, round1_ids).await?
    };

    // Collect Round 2 blob IDs (user messages, steps, shell commands/outputs).
    let mut round2_ids: Vec<Vec<u8>> = Vec::new();
    for turn_id in &state.turns {
        let Some(raw) = blobs.get(turn_id) else {
            continue;
        };
        let Ok(turn) = pb::ConversationTurnStructure::decode(raw.as_slice()) else {
            continue;
        };
        match turn.turn {
            Some(pb::conversation_turn_structure::Turn::AgentConversationTurn(agent)) => {
                if !agent.user_message.is_empty() {
                    round2_ids.push(agent.user_message);
                }
                for step_id in agent.steps {
                    if !step_id.is_empty() {
                        round2_ids.push(step_id);
                    }
                }
            }
            Some(pb::conversation_turn_structure::Turn::ShellConversationTurn(shell)) => {
                if !shell.shell_command.is_empty() {
                    round2_ids.push(shell.shell_command);
                }
                if !shell.shell_output.is_empty() {
                    round2_ids.push(shell.shell_output);
                }
            }
            None => {}
        }
    }

    if !round2_ids.is_empty() {
        let step_blobs = adapter.get_session_blobs(session_id, round2_ids).await?;
        blobs.extend(step_blobs);
    }

    // Round 3 (optional): fetch externalized user message `text_blob_id` and small image blobs.
    let mut round3_ids: Vec<Vec<u8>> = Vec::new();
    for turn_id in &state.turns {
        let Some(raw) = blobs.get(turn_id) else {
            continue;
        };
        let Ok(turn) = pb::ConversationTurnStructure::decode(raw.as_slice()) else {
            continue;
        };
        if let Some(pb::conversation_turn_structure::Turn::AgentConversationTurn(agent)) = turn.turn
        {
            if let Some(user_raw) = blobs.get(&agent.user_message) {
                if let Ok(user) = pb::UserMessage::decode(user_raw.as_slice()) {
                    if user.text.trim().is_empty() {
                        if let Some(tid) = user.text_blob_id.filter(|b| !b.is_empty()) {
                            if !blobs.contains_key(&tid) {
                                round3_ids.push(tid);
                            }
                        }
                    }
                    if let Some(ctx) = user.selected_context.as_ref() {
                        for img in ctx.selected_images.iter().take(4) {
                            if let Some(pb::selected_image::DataOrBlobId::BlobId(bid)) =
                                img.data_or_blob_id.as_ref()
                            {
                                if !bid.is_empty() && !blobs.contains_key(bid) {
                                    round3_ids.push(bid.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if !round3_ids.is_empty() {
        if let Ok(extra) = adapter.get_session_blobs(session_id, round3_ids).await {
            blobs.extend(extra);
        }
    }

    Ok(decode_conversation_blobs(state, &blobs))
}

/// Pure decoder operating on pre-fetched blobs (shared by runtime hydration and unit tests).
pub fn decode_conversation_blobs(
    state: &pb::ConversationStateStructure,
    blobs: &HashMap<Vec<u8>, Vec<u8>>,
) -> HydratedSession {
    let context_usage = extract_context_usage(state);
    let mut items: Vec<HydratedItem> = Vec::new();
    let mut edit_fallback_states: BTreeMap<String, Option<Vec<u8>>> = BTreeMap::new();

    for (turn_idx, turn_blob_id) in state.turns.iter().enumerate() {
        let Some(raw_turn) = blobs.get(turn_blob_id) else {
            continue;
        };
        let Ok(turn) = pb::ConversationTurnStructure::decode(raw_turn.as_slice()) else {
            continue;
        };
        match turn.turn {
            Some(pb::conversation_turn_structure::Turn::AgentConversationTurn(agent)) => {
                let request_id = agent
                    .request_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);

                if let Some(user_raw) = blobs.get(&agent.user_message) {
                    if let Ok(user) = pb::UserMessage::decode(user_raw.as_slice()) {
                        let images = extract_user_images(&user, blobs);
                        if let Some(text) = format_user_message(&user, blobs, !images.is_empty()) {
                            let id = if user.message_id.trim().is_empty() {
                                format!("h-u-{turn_idx}")
                            } else {
                                format!("h-u-{}", user.message_id)
                            };
                            items.push(HydratedItem {
                                item: LinkSessionItem::User { id, text, images },
                                request_id: request_id.clone(),
                            });
                        }
                    }
                }

                for (step_idx, step_blob_id) in agent.steps.iter().enumerate() {
                    let Some(step_raw) = blobs.get(step_blob_id) else {
                        continue;
                    };
                    let Ok(step) = pb::ConversationStep::decode(step_raw.as_slice()) else {
                        continue;
                    };
                    match step.message {
                        Some(pb::conversation_step::Message::ThinkingMessage(thinking)) => {
                            let text = thinking.text.trim().to_owned();
                            if text.is_empty() {
                                continue;
                            }
                            let duration_ms =
                                (thinking.duration_ms > 0).then_some(thinking.duration_ms);
                            items.push(HydratedItem {
                                item: LinkSessionItem::Thinking {
                                    id: format!("h-th-{turn_idx}-{step_idx}"),
                                    text,
                                    duration_ms,
                                },
                                request_id: request_id.clone(),
                            });
                        }
                        Some(pb::conversation_step::Message::AssistantMessage(assistant)) => {
                            if assistant.text.trim().is_empty() {
                                continue;
                            }
                            // Merge consecutive assistant chunks within the same turn if no tool/thinking intervened.
                            if let Some(HydratedItem {
                                item: LinkSessionItem::Assistant { text: prev, .. },
                                request_id: prev_req,
                            }) = items.last_mut()
                            {
                                if *prev_req == request_id {
                                    prev.push_str(&assistant.text);
                                    continue;
                                }
                            }
                            items.push(HydratedItem {
                                item: LinkSessionItem::Assistant {
                                    id: format!("h-a-{turn_idx}-{step_idx}"),
                                    text: assistant.text,
                                    metrics: None,
                                },
                                request_id: request_id.clone(),
                            });
                        }
                        Some(pb::conversation_step::Message::ToolCall(tool_call)) => {
                            let summary = summarize_tool_call(&tool_call);
                            if let (Some(path), Some(initial)) = (
                                summary.file_path.as_ref().filter(|p| !p.is_empty()),
                                summary.edit_initial_bytes,
                            ) {
                                edit_fallback_states.entry(path.clone()).or_insert(initial);
                            }
                            let call_id = tool_call
                                .tool_call_id
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| format!("h-tc-{turn_idx}-{step_idx}"));
                            items.push(HydratedItem {
                                item: LinkSessionItem::Tool {
                                    id: format!("h-tool-{turn_idx}-{step_idx}"),
                                    call_id,
                                    name: summary.name,
                                    status: summary.status,
                                    output: summary.output,
                                    title: summary.title,
                                    file_path: summary.file_path,
                                    added_lines: summary.added_lines,
                                    removed_lines: summary.removed_lines,
                                    diff: summary.diff,
                                    duration_ms: summary.duration_ms,
                                },
                                request_id: request_id.clone(),
                            });
                        }
                        None => {}
                    }
                }
            }
            Some(pb::conversation_turn_structure::Turn::ShellConversationTurn(shell)) => {
                let cmd = blobs
                    .get(&shell.shell_command)
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .unwrap_or("")
                    .trim();
                let out = blobs
                    .get(&shell.shell_output)
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .unwrap_or("")
                    .trim();
                if !cmd.is_empty() || !out.is_empty() {
                    let combined = if cmd.is_empty() {
                        shell_tail(out)
                    } else if out.is_empty() {
                        format!("$ {cmd}")
                    } else {
                        shell_tail(&format!("$ {cmd}\n{out}"))
                    };
                    items.push(HydratedItem {
                        item: LinkSessionItem::Tool {
                            id: format!("h-sh-{turn_idx}"),
                            call_id: format!("h-sh-{turn_idx}"),
                            name: "shell".into(),
                            status: "completed".into(),
                            output: combined,
                            title: (!cmd.is_empty())
                                .then(|| cmd.lines().next().unwrap_or(cmd).to_owned()),
                            file_path: None,
                            added_lines: None,
                            removed_lines: None,
                            diff: None,
                            duration_ms: None,
                        },
                        request_id: None,
                    });
                }
            }
            None => {}
        }
    }

    let mode = state.mode.and_then(agent_mode_str);
    let mut file_states = BTreeMap::new();
    for (path, fs) in &state.file_states_v2 {
        let initial_bytes = fs.initial_content.as_ref().and_then(|id| {
            let bytes = blobs.get(id)?;
            (crate::storage::BlobId::digest(bytes).as_bytes().as_slice() == id)
                .then(|| bytes.clone())
        });
        file_states.insert(
            path.clone(),
            HydratedFileState {
                known: initial_bytes.is_some()
                    || (fs.initial_content.is_none()
                        && fs.content.as_ref().is_some_and(|id| id.len() == 32)),
                initial_bytes,
                content_blob_id: fs.content.clone().filter(|b| !b.is_empty()),
            },
        );
    }
    for (path, initial_bytes) in edit_fallback_states {
        file_states.entry(path).or_insert(HydratedFileState {
            known: initial_bytes.is_some(),
            initial_bytes,
            content_blob_id: None,
        });
    }

    HydratedSession {
        items,
        context_usage,
        mode,
        file_states,
    }
}

fn extract_context_usage(state: &pb::ConversationStateStructure) -> Option<LinkContextUsage> {
    let details = state.token_details.as_ref()?;
    if details.used_tokens == 0 && details.max_tokens == 0 {
        return None;
    }
    Some(LinkContextUsage {
        used_tokens: details.used_tokens,
        max_tokens: details.max_tokens,
    })
}

const MAX_HISTORY_IMAGE_BYTES: usize = 4 * 1024 * 1024;

/// Extracts inline image bytes and any external `BlobId` references from a live `UserMessage`
/// (e.g. `UserMessageAppendedUpdate`) so mobile displays images immediately without waiting for
/// a full session re-hydration.
pub fn extract_live_user_images(
    user: &pb::UserMessage,
) -> (Vec<LinkImagePreview>, Vec<(Vec<u8>, String)>) {
    let Some(ctx) = user.selected_context.as_ref() else {
        return (Vec::new(), Vec::new());
    };
    let mut inline = Vec::new();
    let mut blob_ids = Vec::new();
    for img in ctx.selected_images.iter().take(4) {
        let mime_type = if img.mime_type.trim().is_empty() {
            "image/jpeg".to_owned()
        } else {
            img.mime_type.trim().to_owned()
        };
        match img.data_or_blob_id.as_ref() {
            Some(pb::selected_image::DataOrBlobId::Data(d))
                if !d.is_empty() && d.len() <= MAX_HISTORY_IMAGE_BYTES =>
            {
                inline.push(LinkImagePreview {
                    mime_type,
                    data_b64: STANDARD.encode(d),
                });
            }
            Some(pb::selected_image::DataOrBlobId::BlobIdWithData(bw))
                if !bw.data.is_empty() && bw.data.len() <= MAX_HISTORY_IMAGE_BYTES =>
            {
                inline.push(LinkImagePreview {
                    mime_type,
                    data_b64: STANDARD.encode(&bw.data),
                });
            }
            Some(pb::selected_image::DataOrBlobId::BlobId(id)) if !id.is_empty() => {
                blob_ids.push((id.clone(), mime_type));
            }
            Some(pb::selected_image::DataOrBlobId::BlobIdWithData(bw))
                if !bw.blob_id.is_empty() =>
            {
                blob_ids.push((bw.blob_id.clone(), mime_type));
            }
            _ => {}
        }
    }
    (inline, blob_ids)
}

fn extract_user_images(
    user: &pb::UserMessage,
    blobs: &HashMap<Vec<u8>, Vec<u8>>,
) -> Vec<LinkImagePreview> {
    let fallback_imgs;
    let slice: &[pb::SelectedImage] = match user.selected_context.as_ref() {
        Some(ctx) if !ctx.selected_images.is_empty() => &ctx.selected_images,
        _ => match super::remote_user_images(&user.message_id) {
            Some(imgs) => {
                fallback_imgs = imgs;
                &fallback_imgs
            }
            None => return Vec::new(),
        },
    };
    let mut out = Vec::new();
    for img in slice.iter().take(4) {
        let bytes = match img.data_or_blob_id.as_ref() {
            Some(pb::selected_image::DataOrBlobId::Data(d)) => Some(d.as_slice()),
            Some(pb::selected_image::DataOrBlobId::BlobIdWithData(bw)) if !bw.data.is_empty() => {
                Some(bw.data.as_slice())
            }
            Some(pb::selected_image::DataOrBlobId::BlobId(id)) => blobs.get(id).map(Vec::as_slice),
            _ => None,
        };
        let Some(raw) = bytes else { continue };
        if raw.is_empty() || raw.len() > MAX_HISTORY_IMAGE_BYTES {
            continue;
        }
        let mime_type = if img.mime_type.trim().is_empty() {
            "image/png".to_owned()
        } else {
            img.mime_type.trim().to_owned()
        };
        out.push(LinkImagePreview {
            mime_type,
            data_b64: STANDARD.encode(raw),
        });
    }
    out
}

fn format_user_message(
    user: &pb::UserMessage,
    blobs: &HashMap<Vec<u8>, Vec<u8>>,
    has_decoded_images: bool,
) -> Option<String> {
    let mut text = user.text.trim().to_owned();
    if text.is_empty() {
        if let Some(tid) = user.text_blob_id.as_ref() {
            if let Some(raw) = blobs.get(tid) {
                if let Ok(s) = std::str::from_utf8(raw) {
                    text = s.trim().to_owned();
                }
            }
        }
    }
    let image_count = user
        .selected_context
        .as_ref()
        .map(|ctx| ctx.selected_images.len())
        .unwrap_or(0);
    if text.is_empty() && image_count == 0 {
        return None;
    }
    if user.is_simulated_msg.unwrap_or(false) && text.is_empty() {
        return None;
    }
    if image_count > 0 && !has_decoded_images {
        let tags: Vec<String> = (1..=image_count).map(|i| format!("[Image #{i}]")).collect();
        let prefix = tags.join(" ");
        if text.is_empty() {
            text = prefix;
        } else {
            text = format!("{prefix}\n{text}");
        }
    }
    Some(text)
}

pub(crate) fn summarize_tool_call(call: &pb::ToolCall) -> ToolSummary {
    use pb::tool_call::Tool;
    let duration_ms = call
        .completed_at_ms
        .zip(call.started_at_ms)
        .and_then(|(end, start)| end.checked_sub(start))
        .and_then(|ms| u32::try_from(ms).ok())
        .filter(|&ms| ms > 0);

    let mut summary = match call.tool.as_ref() {
        Some(Tool::ShellToolCall(shell)) => {
            let cmd = shell
                .args
                .as_ref()
                .map(|a| a.command.trim())
                .filter(|c| !c.is_empty())
                .unwrap_or("");
            let desc = shell
                .description
                .as_deref()
                .or_else(|| shell.args.as_ref().and_then(|a| a.description.as_deref()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    (!cmd.is_empty()).then(|| cmd.lines().next().unwrap_or(cmd).to_owned())
                });
            let mut status = "completed".to_owned();
            let mut body = String::new();
            if !cmd.is_empty() {
                body.push_str("$ ");
                body.push_str(cmd);
            }
            if let Some(res) = shell.result.as_ref().and_then(|r| r.result.as_ref()) {
                match res {
                    pb::shell_result::Result::Success(ok) => {
                        let out = ok
                            .interleaved_output
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(if !ok.stdout.is_empty() {
                                ok.stdout.as_str()
                            } else {
                                ok.stderr.as_str()
                            });
                        if !out.trim().is_empty() {
                            if !body.is_empty() {
                                body.push('\n');
                            }
                            body.push_str(out.trim());
                        }
                    }
                    pb::shell_result::Result::Failure(fail) => {
                        status = "failed".into();
                        let out = fail
                            .interleaved_output
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(if !fail.stderr.is_empty() {
                                fail.stderr.as_str()
                            } else {
                                fail.stdout.as_str()
                            });
                        if !out.trim().is_empty() {
                            if !body.is_empty() {
                                body.push('\n');
                            }
                            body.push_str(out.trim());
                        }
                    }
                    pb::shell_result::Result::Timeout(_) => {
                        status = "failed".into();
                        if !body.is_empty() {
                            body.push('\n');
                        }
                        body.push_str("(command timed out)");
                    }
                    pb::shell_result::Result::Rejected(_)
                    | pb::shell_result::Result::PermissionDenied(_) => {
                        status = "rejected".into();
                    }
                    _ => {}
                }
            }
            ToolSummary {
                name: "shell".into(),
                status,
                output: shell_tail(&body),
                title: desc,
                ..Default::default()
            }
        }
        Some(Tool::ReadToolCall(read)) => {
            let path = read
                .args
                .as_ref()
                .map(|a| a.path.trim().to_owned())
                .filter(|s| !s.is_empty());
            ToolSummary {
                name: "read_file".into(),
                status: "completed".into(),
                output: path.clone().unwrap_or_default(),
                title: path.as_deref().map(path_basename),
                file_path: path,
                ..Default::default()
            }
        }
        Some(Tool::EditToolCall(edit)) => {
            let arg_path = edit
                .args
                .as_ref()
                .map(|a| a.path.trim().to_owned())
                .filter(|s| !s.is_empty());
            let mut status = "completed".to_owned();
            let mut path = arg_path;
            let mut added_lines = None;
            let mut removed_lines = None;
            let mut diff = None;
            let mut edit_initial_bytes = None;

            if let Some(res) = edit.result.as_ref().and_then(|r| r.result.as_ref()) {
                match res {
                    pb::edit_result::Result::Success(ok) => {
                        if !ok.path.trim().is_empty() {
                            path = Some(ok.path.trim().to_owned());
                        }
                        let path_for_diff = path.as_deref().unwrap_or("file");
                        let before = ok.before_full_file_content.as_deref().unwrap_or("");
                        let after = ok.after_full_file_content.as_str();
                        let (comp_added, comp_removed, comp_diff) =
                            build_unified_diff(path_for_diff, before, after);
                        let added = ok
                            .lines_added
                            .and_then(|v| u32::try_from(v).ok())
                            .unwrap_or(comp_added as u32);
                        let removed = ok
                            .lines_removed
                            .and_then(|v| u32::try_from(v).ok())
                            .unwrap_or(comp_removed as u32);
                        let raw_diff = ok
                            .diff_string
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty() && s.contains("@@"))
                            .map(|s| truncate_chars(s, MAX_DIFF_CHARS))
                            .unwrap_or(comp_diff);
                        added_lines = Some(added);
                        removed_lines = Some(removed);
                        diff = Some(raw_diff);
                        // A missing before-image alone does not prove file creation.
                        let initial = ok
                            .before_full_file_content
                            .as_ref()
                            .map(|s| s.as_bytes().to_vec());
                        edit_initial_bytes = Some(initial);
                    }
                    pb::edit_result::Result::Rejected(_)
                    | pb::edit_result::Result::ReadPermissionDenied(_)
                    | pb::edit_result::Result::WritePermissionDenied(_) => {
                        status = "rejected".into();
                    }
                    pb::edit_result::Result::Error(_)
                    | pb::edit_result::Result::FileNotFound(_) => {
                        status = "failed".into();
                    }
                }
            }
            ToolSummary {
                name: "edit_file".into(),
                status,
                output: path.clone().unwrap_or_default(),
                title: path.as_deref().map(path_basename),
                file_path: path,
                added_lines,
                removed_lines,
                diff,
                edit_initial_bytes,
                ..Default::default()
            }
        }
        Some(Tool::DeleteToolCall(del)) => {
            let path = del
                .args
                .as_ref()
                .map(|a| a.path.trim().to_owned())
                .filter(|s| !s.is_empty());
            ToolSummary {
                name: "delete_file".into(),
                status: "completed".into(),
                output: path.clone().unwrap_or_default(),
                title: path.as_deref().map(path_basename),
                file_path: path,
                ..Default::default()
            }
        }
        Some(Tool::GrepToolCall(grep)) => {
            let detail = grep
                .args
                .as_ref()
                .map(|a| match a.path.as_deref() {
                    Some(p) if !p.is_empty() => format!("{} in {p}", a.pattern),
                    _ => a.pattern.clone(),
                })
                .unwrap_or_default();
            ToolSummary {
                name: "grep".into(),
                status: "completed".into(),
                title: (!detail.is_empty()).then(|| detail.clone()),
                output: detail,
                ..Default::default()
            }
        }
        Some(Tool::GlobToolCall(glob)) => {
            let detail = glob
                .args
                .as_ref()
                .map(|a| a.glob_pattern.clone())
                .unwrap_or_default();
            ToolSummary {
                name: "glob".into(),
                status: "completed".into(),
                title: (!detail.is_empty()).then(|| detail.clone()),
                output: detail,
                ..Default::default()
            }
        }
        Some(Tool::LsToolCall(ls)) => {
            let path = ls
                .args
                .as_ref()
                .map(|a| a.path.trim().to_owned())
                .filter(|s| !s.is_empty());
            ToolSummary {
                name: "list_dir".into(),
                status: "completed".into(),
                output: path.clone().unwrap_or_default(),
                title: path.as_deref().map(path_basename),
                file_path: path,
                ..Default::default()
            }
        }
        Some(Tool::WebSearchToolCall(_)) => ToolSummary {
            name: "web_search".into(),
            status: "completed".into(),
            ..Default::default()
        },
        Some(Tool::WebFetchToolCall(_)) => ToolSummary {
            name: "web_fetch".into(),
            status: "completed".into(),
            ..Default::default()
        },
        Some(Tool::McpToolCall(mcp)) => {
            let name = mcp
                .args
                .as_ref()
                .map(|a| {
                    if !a.tool_name.is_empty() {
                        format!("mcp:{}", a.tool_name)
                    } else if !a.name.is_empty() {
                        format!("mcp:{}", a.name)
                    } else {
                        "mcp".into()
                    }
                })
                .unwrap_or_else(|| "mcp".into());
            ToolSummary {
                name,
                status: "completed".into(),
                ..Default::default()
            }
        }
        _ => ToolSummary {
            name: "tool".into(),
            status: "completed".into(),
            ..Default::default()
        },
    };
    summary.duration_ms = duration_ms;
    summary
}

fn path_basename(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_owned()
}

/// Produces a compact unified diff with `@@` hunk headers so mobile can render line-numbered diffs.
pub(crate) fn build_unified_diff(path: &str, before: &str, after: &str) -> (usize, usize, String) {
    use similar::{ChangeTag, TextDiff};
    let diff = TextDiff::configure()
        .timeout(std::time::Duration::from_millis(250))
        .diff_lines(before, after);
    let (mut added, mut removed) = (0, 0);
    for change in diff.iter_all_changes() {
        match change.tag() {
            ChangeTag::Insert => added += 1,
            ChangeTag::Delete => removed += 1,
            ChangeTag::Equal => {}
        }
    }
    let text = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string();
    (added, removed, truncate_chars(&text, MAX_DIFF_CHARS))
}

pub(crate) fn shell_tail(text: &str) -> String {
    if text.len() <= MAX_TOOL_OUTPUT_CHARS {
        return text.to_owned();
    }
    let first = text
        .lines()
        .next()
        .filter(|s| s.starts_with("$ "))
        .unwrap_or("");
    let tail = text.ceil_char_boundary(text.len() - MAX_TOOL_OUTPUT_CHARS + 1024);
    format!(
        "{}\n…\n{}",
        &first[..first.floor_char_boundary(990)],
        &text[tail..]
    )
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("\n…(truncated)");
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_shell_output_keeps_command_and_final_failure() {
        let tail = shell_tail(&format!("$ cargo test\n{}\n失败", "进度".repeat(4000)));
        assert!(tail.starts_with("$ cargo test\n"));
        assert!(tail.ends_with("失败"));
        assert!(tail.len() <= MAX_TOOL_OUTPUT_CHARS);
    }

    #[test]
    fn missing_original_blob_is_not_a_new_file() {
        let mut state = pb::ConversationStateStructure::default();
        state.file_states_v2.insert(
            "a".into(),
            pb::FileStateStructure {
                initial_content: Some(vec![1]),
                content: Some(vec![2]),
            },
        );
        let hydrated = decode_conversation_blobs(&state, &HashMap::new());
        assert!(!hydrated.file_states["a"].known);
    }

    #[test]
    fn distant_edits_are_separate_hunks() {
        let before = (1..=100).map(|i| format!("line{i}\n")).collect::<String>();
        let after = before.replace("line2\n", "A\n").replace("line99\n", "B\n");
        let (a, d, text) = build_unified_diff("a", &before, &after);
        assert_eq!((a, d), (2, 2));
        assert_eq!(text.matches("@@ -").count(), 2);
    }

    #[test]
    fn decodes_turns_steps_images_and_token_details_from_blobs() {
        let user_id = b"blob-user-1".to_vec();
        let think_id = b"blob-think-1".to_vec();
        let tool_id = b"blob-tool-1".to_vec();
        let asst_id = b"blob-asst-1".to_vec();
        let turn_id = b"blob-turn-1".to_vec();

        let user = pb::UserMessage {
            text: "检查磁盘占用".into(),
            message_id: "msg-1".into(),
            selected_context: Some(pb::SelectedContext {
                selected_images: vec![pb::SelectedImage::default()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let think_step = pb::ConversationStep {
            message: Some(pb::conversation_step::Message::ThinkingMessage(
                pb::ThinkingMessage {
                    text: "先用 du 检查目录".into(),
                    duration_ms: 1_850,
                },
            )),
        };
        let tool_step = pb::ConversationStep {
            message: Some(pb::conversation_step::Message::ToolCall(pb::ToolCall {
                tool_call_id: Some("call-1".into()),
                tool: Some(pb::tool_call::Tool::ShellToolCall(pb::ShellToolCall {
                    args: Some(pb::ShellArgs {
                        command: "du -sh ~/Library/Caches".into(),
                        ..Default::default()
                    }),
                    result: Some(pb::ShellResult {
                        result: Some(pb::shell_result::Result::Success(pb::ShellSuccess {
                            stdout: "4.2G /Users/macos/Library/Caches\n".into(),
                            ..Default::default()
                        })),
                        ..Default::default()
                    }),
                    description: None,
                })),
                ..Default::default()
            })),
        };
        let asst_step = pb::ConversationStep {
            message: Some(pb::conversation_step::Message::AssistantMessage(
                pb::AssistantMessage {
                    text: "Caches 目前占 **4.2G**。".into(),
                },
            )),
        };
        let turn = pb::ConversationTurnStructure {
            turn: Some(
                pb::conversation_turn_structure::Turn::AgentConversationTurn(
                    pb::AgentConversationTurnStructure {
                        user_message: user_id.clone(),
                        steps: vec![think_id.clone(), tool_id.clone(), asst_id.clone()],
                        request_id: Some("req-abc-123".into()),
                        ..Default::default()
                    },
                ),
            ),
        };

        let mut blobs = HashMap::new();
        blobs.insert(user_id, user.encode_to_vec());
        blobs.insert(think_id, think_step.encode_to_vec());
        blobs.insert(tool_id, tool_step.encode_to_vec());
        blobs.insert(asst_id, asst_step.encode_to_vec());
        blobs.insert(turn_id.clone(), turn.encode_to_vec());

        let state = pb::ConversationStateStructure {
            turns: vec![turn_id, b"missing-turn-ignored".to_vec()],
            token_details: Some(pb::ConversationTokenDetails {
                used_tokens: 17_200,
                max_tokens: 500_000,
                ..Default::default()
            }),
            ..Default::default()
        };

        let hydrated = decode_conversation_blobs(&state, &blobs);
        assert_eq!(
            hydrated.context_usage,
            Some(LinkContextUsage {
                used_tokens: 17_200,
                max_tokens: 500_000,
            })
        );
        assert_eq!(hydrated.items.len(), 4);
        assert_eq!(hydrated.items[0].request_id.as_deref(), Some("req-abc-123"));
        assert!(matches!(
            &hydrated.items[0].item,
            LinkSessionItem::User { text, .. } if text == "[Image #1]\n检查磁盘占用"
        ));
        assert!(matches!(
            &hydrated.items[1].item,
            LinkSessionItem::Thinking {
                duration_ms: Some(1_850),
                ..
            }
        ));
        assert!(matches!(
            &hydrated.items[2].item,
            LinkSessionItem::Tool { name, status, output, .. }
            if name == "shell" && status == "completed" && output.contains("4.2G")
        ));
        assert!(matches!(
            &hydrated.items[3].item,
            LinkSessionItem::Assistant { text, .. } if text.contains("4.2G")
        ));
    }

    #[test]
    fn extracts_edit_success_diff_counts_and_backfills_file_states_without_file_states_v2() {
        let user_id = b"u-edit".to_vec();
        let edit_id = b"s-edit".to_vec();
        let shell_id = b"s-shell".to_vec();
        let turn_id = b"t-edit".to_vec();

        let user = pb::UserMessage {
            text: "写一个 index.html".into(),
            message_id: "m-1".into(),
            ..Default::default()
        };
        let shell_step = pb::ConversationStep {
            message: Some(pb::conversation_step::Message::ToolCall(pb::ToolCall {
                tool_call_id: Some("sh-1".into()),
                started_at_ms: Some(1_000),
                completed_at_ms: Some(2_400),
                tool: Some(pb::tool_call::Tool::ShellToolCall(pb::ShellToolCall {
                    args: Some(pb::ShellArgs {
                        command: "ls -la".into(),
                        description: Some("List desktop files".into()),
                        ..Default::default()
                    }),
                    result: None,
                    description: None,
                })),
                ..Default::default()
            })),
        };
        let edit_step = pb::ConversationStep {
            message: Some(pb::conversation_step::Message::ToolCall(pb::ToolCall {
                tool_call_id: Some("ed-1".into()),
                started_at_ms: Some(2_500),
                completed_at_ms: Some(4_000),
                tool: Some(pb::tool_call::Tool::EditToolCall(pb::EditToolCall {
                    args: Some(pb::EditArgs {
                        path: "/tmp/demo/index.html".into(),
                        ..Default::default()
                    }),
                    result: Some(pb::EditResult {
                        result: Some(pb::edit_result::Result::Success(pb::EditSuccess {
                            path: "/tmp/demo/index.html".into(),
                            lines_added: Some(2),
                            lines_removed: Some(0),
                            diff_string: None,
                            before_full_file_content: None,
                            after_full_file_content: "<h1>Hi</h1>\n<p>Ok</p>\n".into(),
                            message: None,
                        })),
                    }),
                })),
                ..Default::default()
            })),
        };
        let turn = pb::ConversationTurnStructure {
            turn: Some(
                pb::conversation_turn_structure::Turn::AgentConversationTurn(
                    pb::AgentConversationTurnStructure {
                        user_message: user_id.clone(),
                        steps: vec![shell_id.clone(), edit_id.clone()],
                        ..Default::default()
                    },
                ),
            ),
        };
        let mut blobs = HashMap::new();
        blobs.insert(user_id, user.encode_to_vec());
        blobs.insert(shell_id, shell_step.encode_to_vec());
        blobs.insert(edit_id, edit_step.encode_to_vec());
        blobs.insert(turn_id.clone(), turn.encode_to_vec());

        // `file_states_v2` intentionally empty — EditSuccess must backfill `file_states`!
        let state = pb::ConversationStateStructure {
            turns: vec![turn_id],
            ..Default::default()
        };
        let hydrated = decode_conversation_blobs(&state, &blobs);
        assert!(hydrated.file_states.contains_key("/tmp/demo/index.html"));
        assert!(hydrated.file_states["/tmp/demo/index.html"]
            .initial_bytes
            .is_none());
        assert!(matches!(
            &hydrated.items[1].item,
            LinkSessionItem::Tool { name, title, duration_ms, .. }
            if name == "shell" && title.as_deref() == Some("List desktop files") && *duration_ms == Some(1_400)
        ));
        assert!(matches!(
            &hydrated.items[2].item,
            LinkSessionItem::Tool { name, file_path, added_lines, removed_lines, diff, .. }
            if name == "edit_file"
                && file_path.as_deref() == Some("/tmp/demo/index.html")
                && *added_lines == Some(2)
                && *removed_lines == Some(0)
                && diff.as_deref().is_some_and(|d| d.contains("+<h1>Hi</h1>"))
        ));
    }
}
